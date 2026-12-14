"""Signal-level dependencies for elaborated mixed-signal processes.

Slang owns statement traversal and branch state. Keys for real elements are
internal only: the digital cut exposes integral nets, never synthetic fields.
"""
from dataclasses import dataclass, field
import pyslang as sv

SKIP = sv.ast.VisitAction.Skip
PURE_CALLS = set("""
    $itor $rtoi $bitstoreal $realtobits $signed $unsigned $shortrealtobits
    $bitstoshortreal $ln $log10 $exp $sqrt $pow $floor $ceil $sin $cos $tan
    $asin $acos $atan $atan2 $hypot $sinh $cosh $tanh $asinh $acosh $atanh
    $realtime $time $stime $urandom_range
""".split())


def safe_system_call(x):
    return x.subroutineName in PURE_CALLS or (
        x.subroutineName == "$urandom" or (x.subroutineName == "$random" and not x.arguments))


def variable_delay(timing):
    """Keep parameter-only flop delays on the digital import path."""
    dynamic = False

    def check(x):
        nonlocal dynamic
        k = x.kind.name
        if k in ("Call", "HierarchicalValue", "MemberAccess") or (
                k == "NamedValue" and x.symbol.kind.name not in ("Parameter", "EnumValue")):
            dynamic = True

    timing.visit(check)
    return dynamic


class OpaqueModel(ValueError):
    """Internal behavior unknown. An independently checked outer cut is allowed."""


def real_parts(t, name):
    t = t.canonicalType
    if t.isFloating:
        return {name}
    if t.isUnpackedArray and t.arrayElementType.isFloating:
        if not t.isFixedSize or t.fixedRange.width > 4096:
            raise OpaqueModel(f"Review real array bounds on {name}")
        lo, hi = sorted((t.fixedRange.left, t.fixedRange.right))
        return {f"{name}[{i}]" for i in range(lo, hi + 1)}
    if t.isStruct and not t.isIntegral:
        fields = {f"{name}.{f.name}" for f in t if f.type.isFloating}
        if fields and any(not f.type.isFloating for f in t):
            raise OpaqueModel(f"mixed member types in {name}")
        return fields
    return set()


@dataclass
class Cut:
    reads: dict = field(default_factory=dict)
    writes: dict = field(default_factory=dict)
    state: bool = False
    reason: str = ""
    opaque: bool = False
    timing: set = field(default_factory=set)
    control: set = field(default_factory=set)
    objects: set = field(default_factory=set)


def inspect_process(symbol):
    """Follow calls as well as actuals: a task may only write module state."""
    mixed = needs_flow = needs_union = False
    calls = []
    seen = set()
    timed = 0

    def detect(x):
        nonlocal mixed, needs_flow, needs_union, timed
        k = x.kind.name
        if k == "NewClass" or (k == "NamedValue" and x.type.isClass):
            mixed = needs_flow = True
        if k == "Timed":
            timed += 1
            if (timed > 1 or x.timing.kind.name == "Delay" or
                    (symbol.kind.name == "ProceduralBlock" and symbol.procedureKind.name == "Initial")):
                mixed = True
        if (k in ("Wait", "ForeverLoop") or
                (k in ("Delay", "Delay3") and variable_delay(x)) or
                (k == "Call" and x.isSystemCall and x.subroutineName in (
                    "$random", "$urandom", "$urandom_range", "$realtime", "$time", "$stime"))):
            mixed = needs_flow = True
        if k == "RealLiteral" or (k in ("Call", "NamedValue", "MemberAccess", "ElementSelect")
                                  and x.type.isFloating):
            mixed = True
        if k in ("MemberAccess", "ElementSelect") and x.type.isFloating:
            needs_flow = True
        if k in ("Timed", "Wait", "Case", "ForeverLoop", "RepeatLoop", "WhileLoop"):
            needs_flow = True
        if k == "ForLoop" or (k == "Assignment" and x.left.kind.name in (
                "RangeSelect", "ElementSelect") and not x.left.type.isFloating):
            needs_union = True
        if k == "Call" and not x.isSystemCall:
            fn = x.subroutine
            if x.thisClass or fn.name == "new":
                mixed = needs_flow = True
                return
            if fn.subroutineKind.name == "Task":
                needs_flow = True
            else:
                needs_union = True
            if fn.hierarchicalPath not in seen:
                seen.add(fn.hierarchicalPath)
                calls.append(fn)

    symbol.visit(detect)
    for fn in calls:
        fn.body.visit(detect)
    return mixed, needs_flow or not needs_union, calls


class Process:
    def __init__(self, parts, members):
        self.parts = parts
        self.members = members
        self.cut = Cut()
        self.events = set()
        self.aliases = {}

    def key(self, symbol):
        if symbol in self.aliases:
            return self.key(self.aliases[symbol])
        if symbol.kind.name == "FormalArgument":
            return symbol.hierarchicalPath
        if self.members.get(symbol.name) != symbol:
            raise ValueError(f"Unresolved mixed scope {symbol.hierarchicalPath}")
        return symbol.name

    def elements(self, x, env):
        if x.value.kind.name != "NamedValue":
            raise ValueError(f"Review nested real selection {x.syntax}")
        base = self.key(x.value.symbol)
        keys = self.parts.get(base, set())
        if x.kind.name == "MemberAccess":
            key = f"{base}.{x.member.name}"
        elif x.selector.constant is not None:
            key = f"{base}[{int(x.selector.constant.value)}]"
        else:
            if not keys:
                raise ValueError(f"Unknown array bounds on {base}")
            return keys, self.read(x.selector, env), True
        if key not in keys:
            raise ValueError(f"Unknown real element {key}")
        return {key}, set(), False

    def read(self, expr, env):
        result = set()

        def collect(x):
            k = x.kind.name
            if k == "MemberAccess" and x.value.type.isClass:
                if x.value.kind.name != "NamedValue" or x.member.lifetime.name != "Automatic":
                    raise ValueError(f"Unknown class access {x.syntax}")
                key = self.key(x.value.symbol)
                self.cut.objects.add(key)
                result.update(env.get(key, {key}))
                return SKIP
            if k in ("MemberAccess", "ElementSelect") and x.type.isFloating:
                keys, selects, _ = self.elements(x, env)
                result.update(selects)
                for key in keys:
                    result.update(env.get(key, {key}))
                return SKIP
            if k == "NamedValue" and x.symbol.kind.name not in ("Parameter", "EnumValue"):
                key = self.key(x.symbol)
                if key in self.parts and key not in self.parts[key]:
                    raise ValueError(f"Review whole real aggregate {key}")
                result.update(env.get(key, {key}))
            if k in ("HierarchicalValue", "Assignment"):
                raise ValueError(f"Review mixed read {x.syntax}")
            if k == "Call" and not x.isSystemCall:
                if x.thisClass or x.subroutine.name == "new":
                    if x.thisClass:
                        if x.thisClass.kind.name != "NamedValue" or not x.subroutine.syntax:
                            raise ValueError(f"Unclear object invocation {x.syntax}")
                        self.cut.objects.add(self.key(x.thisClass.symbol))
                    return
                raise OpaqueModel(f"Review mixed function boundary {x.subroutineName}")

        expr.visit(collect)
        return result

    def targets(self, lhs, env):
        if lhs.kind.name == "NamedValue":
            return {self.key(lhs.symbol)}, set(), False
        if lhs.kind.name in ("MemberAccess", "ElementSelect") and lhs.type.isFloating:
            return self.elements(lhs, env)
        if (lhs.kind.name in ("ElementSelect", "RangeSelect") and lhs.type.isIntegral
                and lhs.value.kind.name == "NamedValue" and lhs.value.symbol.name in self.members):
            base = self.key(lhs.value.symbol)
            if lhs.kind.name == "ElementSelect" and lhs.selector.constant is not None:
                return {f"{base}[{int(lhs.selector.constant.value)}]"}, set(), False
            if (lhs.kind.name == "RangeSelect" and lhs.selectionKind.name == "Simple"
                    and lhs.left.constant is not None and lhs.right.constant is not None):
                left, right = int(lhs.left.constant.value), int(lhs.right.constant.value)
                return {f"{base}[{left}:{right}]"}, set(), False
        raise ValueError(f"Unclear mixed output boundary {lhs.syntax}")

    def assign(self, lhs, data, env, touched, nba=False):
        keys, selects, dynamic = self.targets(lhs, env)
        for key in keys:
            if key in self.members or lhs.kind.name != "NamedValue":
                base = key.split("[")[0] if lhs.type.isIntegral else key
                self.cut.writes[key] = (base, lhs.type.bitWidth)
            touched.add(key)
            value = data | selects
            slot = ("next", key) if nba else key
            if dynamic:
                value |= env.get(slot, {key})
            env[slot] = value

    def task(self, call, env, touched, stack):
        fn = call.subroutine
        if fn.hierarchicalPath in stack or len(stack) >= 32:
            raise ValueError(f"Review recursive task {fn.name}")
        if fn.defaultLifetime.name != "Automatic":
            raise OpaqueModel(f"Review static task {fn.name}")
        frame = dict(env)
        outputs = []
        for formal, actual in zip(fn.arguments, call.arguments, strict=True):
            direction = formal.direction.name
            if direction == "In":
                frame[self.key(formal)] = self.read(actual, env)
            elif direction == "Ref" and actual.kind.name == "NamedValue":
                self.aliases[formal] = actual.symbol
            elif direction in ("Out", "InOut") and actual.kind.name == "Assignment":
                outputs.append((self.key(formal), actual.left))
                if direction == "InOut":
                    frame[self.key(formal)] = self.read(actual.left, env)
            else:
                raise ValueError(f"Unclear task argument {fn.name}.{formal.name}")
        result, changed = self.run(fn, frame, stack + (fn.hierarchicalPath,))
        for formal in fn.arguments:
            self.aliases.pop(formal, None)
        for key in changed & self.cut.writes.keys():
            env[key] = result[key]
            touched.add(key)
        for key, lhs in outputs:
            if key not in changed or key in result[key]:
                raise ValueError(f"Unresolved task output {key}")
            self.assign(lhs, result[key], env, touched)

    def run(self, symbol, initial, stack=()):
        flow = sv.analysis.FlowAnalysis(symbol)
        controls, touched = set(), set()

        def write(x):
            if x.syntax is None:  # Slang represents task copy-out as an assignment.
                return
            if x.isCompound or (stack and x.isNonBlocking):
                raise ValueError(f"Review mixed assignment {x.syntax}")
            env = flow.currentState
            data = self.read(x.right, env)
            if x.timingControl:
                delay = self.read(x.timingControl, env)
                self.cut.timing.update(delay)
                data.update(delay)
            self.assign(x.left, data, env, touched, x.isNonBlocking)

        def invoke(x):
            if not x.isSystemCall and x.subroutine.subroutineKind.name == "Task":
                self.task(x, flow.currentState, touched, stack)

        def condition(stmt):
            for cond in stmt.conditions:
                controls.update(self.read(cond.expr, flow.currentState))
            self.cut.control.update(controls)

        def merge(a, b):
            a, b = a or {}, b or {}
            out = {}
            for key in a.keys() | b.keys():
                unchanged = {key[1] if isinstance(key, tuple) else key}
                out[key] = a.get(key, unchanged) | b.get(key, unchanged)
            return out

        flow.currentState = initial
        flow.createTopState = lambda: dict(initial)
        flow.onStateCopy = lambda state: dict(state or {})
        flow.onBranchMerge = merge
        flow.onAssignment = write
        flow.onCallExpression = invoke
        flow.onConditionalBegin = condition
        try:
            flow.run(symbol.body)
            if flow.bad or flow.currentState is None:
                raise ValueError("Unresolved mixed control flow")
            result = dict(flow.currentState)
            for key in touched:
                next_key = ("next", key)
                if next_key in result and key in result:
                    raise ValueError(f"Mixed blocking and nonblocking writes to {key}")
                value = result.pop(next_key, result.get(key))
                if value is None:
                    raise ValueError(f"Unresolved mixed write to {key}")
                result[key] = value | controls | self.events
            if controls and len(touched) > 1:
                self.cut.reason = "shared branch controls"
            return result, touched
        finally:
            flow.onAssignment = flow.onConditionalBegin = flow.onCallExpression = lambda _: None

    def envelope(self, symbol):
        """Use the explicit process cut only. Unknown writes cannot be ignored."""
        sources, targets = self.cut.timing | self.cut.control, set()

        def scan(x):
            k = x.kind.name
            if k == "Assignment":
                keys, selects, _ = self.targets(x.left, {})
                targets.update(keys)
                sources.update(selects | self.read(x.right, {}))
                for key in keys:
                    base = key.split("[")[0] if x.left.type.isIntegral else key
                    self.cut.writes[key] = (base, x.left.type.bitWidth)
                if x.isCompound:
                    sources.update(keys)
                return SKIP
            if k in ("NamedValue", "MemberAccess", "ElementSelect"):
                sources.update(self.read(x, {}))
                return SKIP
            if k == "Call" and x.isSystemCall and safe_system_call(x):
                return
            if k in ("HierarchicalValue", "Call", "ProceduralAssign", "ProceduralDeassign"):
                raise ValueError(f"Unclear mixed boundary at {x.syntax}")

        symbol.visit(scan)
        self.cut.reads = {k: sources for k in targets}
        return self.cut

    def analyze(self, symbol, calls):
        timed = 0
        def inspect(x):
            nonlocal timed
            k = x.kind.name
            if k == "NewClass" or (k == "NamedValue" and x.type.isClass):
                self.cut.reason = "local object state"
            if k == "Call" and not x.isSystemCall and x.thisClass and x.type.isVoid:
                raise ValueError(f"Unclear object side effects {x.syntax}")
            if k == "Call" and x.isSystemCall and not safe_system_call(x):
                raise OpaqueModel(f"unsupported system function {x.subroutineName}")
            if k in ("Delay", "Delay3"):
                self.cut.timing.update(self.read(x, {}))
            if k == "Wait":
                self.cut.control.update(self.read(x.cond, {}))
            if k == "Timed":
                timed += 1
                if timed > 1:
                    self.cut.reason = "multiple event controls"
                timing = x.timing
                events = timing.events if timing.kind.name == "EventList" else [timing]
                for event in events:
                    if event.kind.name == "SignalEvent":
                        self.events.update(self.read(event, {}))
                        self.cut.control.update(self.events)
                        if event.edge.name in ("PosEdge", "NegEdge"):
                            self.cut.state = True
                        else:
                            self.cut.reason = "explicit sensitivity list"
                    elif event.kind.name == "Delay":
                        self.cut.reason = "procedural delay"
                    elif event.kind.name != "ImplicitEvent":
                        self.cut.opaque = True
                        self.cut.reason = f"unsupported timing {event.kind.name}"
            if k in ("Wait", "ForeverLoop", "RepeatLoop", "WhileLoop", "ForLoop", "Case"):
                self.cut.opaque |= k in ("ForLoop", "WhileLoop", "RepeatLoop")
                self.cut.reason = f"{k} control flow"
            if k == "HierarchicalValue":
                raise ValueError(f"Unclear cross-instance boundary {x.syntax}")

        symbol.visit(inspect)
        for fn in calls:
            fn.body.visit(inspect)
        if self.cut.reason:
            if calls:
                raise OpaqueModel(f"Review task control flow: {self.cut.reason}")
            return self.envelope(symbol)
        if symbol.kind.name == "ContinuousAssign":
            a = symbol.assignment
            self.assign(a.left, self.read(a.right, {}) | self.cut.timing, self.cut.reads, set())
        else:
            env, touched = self.run(symbol, {})
            self.cut.reads = {k: env[k] for k in touched}
        return self.cut
