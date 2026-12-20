"""Make explicit, conservative RTL boundaries in the analysis copy."""
from collections import Counter, defaultdict
import re
import pyslang as sv


def identifier(name):
    if not re.fullmatch(r"[A-Za-z_]\w*", name, re.ASCII):
        raise ValueError(f"Unsupported boundary identifier {name!r}")
    return name


def port(direction, name, width):
    if not 1 <= width <= 65535:
        raise ValueError(f"Invalid boundary width {width} for {name}")
    return f"{direction} wire [{width - 1}:0] {identifier(name)}"


def stub(name, ports):
    return f"(* blackbox *) module {identifier(name)}({', '.join(ports)}); endmodule"


def loop_counter(driver, signal):
    """Recognize a control variable written only by for init / step."""
    proc = driver.containingSymbol
    if proc.kind.name != "ProceduralBlock":
        return False
    controls, writes = set(), set()
    def collect(x):
        if x.kind.name == "ForLoop":
            for part in [*x.initializers, *x.steps]:
                if part.kind.name == "Assignment" and part.left.kind.name == "NamedValue":
                    if part.left.symbol == signal:
                        controls.add(part.left.sourceRange.start)
        if x.kind.name == "Assignment":
            lhs = x.left
            while lhs.kind.name in ("ElementSelect", "RangeSelect", "MemberAccess"):
                lhs = lhs.value
            if lhs.kind.name == "NamedValue" and lhs.symbol == signal:
                writes.add(lhs.sourceRange.start)
    proc.visit(collect)
    return driver.sourceRange.start in controls and writes == controls


def simple_initial(proc):
    """Only straight-line assignments, without timing or indirect writes."""
    def simple(stmt):
        k = stmt.kind.name
        if k == "Block":
            return stmt.blockKind.name == "Sequential" and simple(stmt.body)
        if k == "List":
            return all(simple(s) for s in stmt.list)
        if k != "ExpressionStatement" or stmt.expr.kind.name != "Assignment":
            return False
        a = stmt.expr
        return a.left.kind.name == "NamedValue" and not a.timingControl
    return simple(proc.body)


class DriverConflict(ValueError):
    def __init__(self, signal, drivers, message):
        super().__init__(message)
        self.signal = signal
        self.drivers = drivers
        self.code = message
        self.location = signal.location
        self.locations = [d.containingSymbol.location for d in drivers]


def digital_initial(signal, drivers):
    """A single time-zero constant writer and one ordinary clocked process."""
    if signal.kind.name != "Variable" or not signal.type.isIntegral:
        return False
    writers = {d.containingSymbol for d in drivers}
    if len(writers) != 2 or any(d.bounds != (0, signal.type.bitWidth - 1) for d in drivers):
        return False
    initial = update = False
    for p in writers:
        if p.kind.name == "InstanceBody":
            decl = getattr(signal.syntax, "initializer", None)
            initial = bool(decl and decl.expr.kind.name in (
                "IntegerLiteralExpression", "IntegerVectorExpression", "UnbasedUnsizedLiteralExpression"))
        elif p.kind.name == "ProceduralBlock":
            if p.procedureKind.name == "Initial" and simple_initial(p):
                assignments = []
                def collect(n):
                    if n.kind.name == "Assignment":
                        assignments.append(n)
                p.visit(collect)
                initial = bool(assignments) and all(a.right.constant is not None for a in assignments)
            elif p.procedureKind.name in ("Always", "AlwaysFF") and p.body.kind.name == "Timed":
                timing = p.body.timing
                events = timing.events if timing.kind.name == "EventList" else [timing]
                update = all(e.kind.name == "SignalEvent" and e.edge.name in ("PosEdge", "NegEdge")
                             for e in events)
    return initial and update


def analog_update(proc, signal):
    # A real calculation in an unrelated assignment must not legitimize
    # competing digital writes in the same process.
    mixed = False

    def visit(x):
        nonlocal mixed
        k = x.kind.name
        if k == "Assignment" and (x.left.kind.name != "NamedValue" or x.left.symbol != signal):
            return sv.ast.VisitAction.Skip
        if k == "RealLiteral" or (k in ("NamedValue", "Call", "MemberAccess", "ElementSelect")
                                  and x.type.isFloating):
            mixed = True

    proc.visit(visit)
    return mixed


def analog_writers(signal, drivers):
    """Recognize whole variable updates, never net resolution or partial writes."""
    if signal.kind.name != "Variable" or any(
            d.bounds != (0, signal.type.bitWidth - 1) for d in drivers):
        return None
    initial = set()
    updates = set()
    for d in drivers:
        p = d.containingSymbol
        if p.kind.name == "InstanceBody" and signal.syntax and getattr(signal.syntax, "initializer", None):
            initial.add(p)
        elif p.kind.name != "ProceduralBlock":
            return None
        elif p.procedureKind.name == "Initial" and simple_initial(p):
            initial.add(p)
        elif p.procedureKind.name == "Always":
            updates.add(p)
        else:
            return None
    if len(initial) > 1 or not updates:
        return None
    if not signal.type.isFloating:
        # Digital targets qualify only for distinct, explicit analog events.
        events = set()
        for p in updates:
            if p.body.kind.name != "Timed" or not analog_update(p, signal):
                return None
            event = p.body.timing
            if len(updates) > 1:
                if event.kind.name != "SignalEvent" or event.edge.name not in ("PosEdge", "NegEdge"):
                    return None
                expr = event.expr
                bit = None
                if expr.kind.name == "ElementSelect" and expr.selector.constant is not None:
                    bit = int(expr.selector.constant.value)
                    expr = expr.value
                if expr.kind.name != "NamedValue":
                    return None
                events.add((expr.symbol, bit, event.edge.name))
        if len(updates) > 1 and len(events) != len(updates):
            return None
    return "initialization and update" if len(updates) == 1 else "multiple analog writers"


def coverage(manager, signal, merges=None, bidir=()):
    """Check native driver intervals before optimization can erase a conflict."""
    intervals = sorted(manager.getDrivers(signal), key=lambda d: d.bounds)
    # Ignore only confirmed bidirectional port contributions. Keep all
    # ordinary writers, including writers on other lanes of the same net.
    if bidir:
        intervals = [d for d in intervals if not (
            d.containingSymbol.kind.name in ("Instance", "InstanceBody")
            and not d.isUnidirectionalPort
            and any(a <= d.bounds[0] and d.bounds[1] < b for a,b in bidir))]
    if signal.kind.name == "Net" and signal.netType.name in ("supply0", "supply1"):
        if intervals:
            raise ValueError(f"Conflicting supply driver: {signal.hierarchicalPath}")
        return "full"
    if not intervals:
        return "none"
    if len(intervals) > 1 and all(loop_counter(d, signal) for d in intervals):
        # A reused index is not evidence of a driver for a missing cell.
        return "partial"
    end = -1
    contiguous = True
    for i, driver in enumerate(intervals):
        low, high = driver.bounds
        if low <= end:
            for prior in intervals[:i]:
                if prior.bounds[1] < low:
                    continue
                if (prior.containingSymbol == driver.containingSymbol and
                        driver.containingSymbol.kind.name == "ProceduralBlock"):
                    continue
                if digital_initial(signal, intervals):
                    return "full"
                if merges is not None and (reason := analog_writers(signal, intervals)):
                    merges[signal.name] = reason
                    return "full"
                raise DriverConflict(signal, intervals, f"Review overlapping drivers at {signal.hierarchicalPath} "
                                 f"(bit offsets {low}..{min(high, prior.bounds[1])})")
        contiguous &= low <= end + 1
        end = max(end, high)
    return "full" if contiguous and end + 1 == signal.type.bitWidth else "partial"


def active_members(body):
    """Descend into elaborated generate scopes, but not child module bodies."""
    for member in body:
        if member.kind.name in ("GenerateBlock", "GenerateBlockArray", "InstanceArray"):
            if not member.isUninstantiated:
                yield from active_members(member)
        else:
            yield member


def connections(cell):
    # Positional holes consume a slot but Slang omits them from portConnections.
    actuals = iter(cell.portConnections)
    slots = [v for v in cell.syntax.connections if v.kind.name != "Comma"]
    for i, item in enumerate(slots):
        named = item.kind.name == "NamedPortConnection"
        if item.kind.name == "WildcardPortConnection":
            yield None, None, named
            continue
        key = item.name.valueText if named else f"p{i}"
        if not named and not str(item).strip():
            yield key, None, named
            continue
        actual = next(actuals, None)
        expr = getattr(actual, "expr", None)
        yield key, expr if expr and expr.kind.name != "EmptyArgument" else None, named


def missing_stubs(root, warnings, manager, merges=None, holes=None, stopped=None):
    from wiring import signal_lanes
    types, styles, params = defaultdict(dict), {}, defaultdict(list)
    seen = set()
    if stopped is None:
        stopped = set()

    def stop(ty, reason):
        stopped.add(ty)
        warnings.add(f"Black box {ty}: {reason}. Internal Trace disabled")

    conflicts = []

    def inspect(instance):
        if instance.kind.name != "Instance" or instance.hierarchicalPath in seen:
            return
        seen.add(instance.hierarchicalPath)
        body = instance.canonicalBody or instance.body
        members = list(active_members(body))
        local = {} if merges is not None else None
        missing = [s for s in members if s.kind.name == "UninstantiatedDef"]
        bidir = defaultdict(list)
        for s in members:
            if s.kind.name == "Port" and s.direction.name == "InOut" and s.internalSymbol:
                bidir[s.internalSymbol.hierarchicalPath].append((0, s.type.bitstreamWidth))
            if s.kind.name == "Instance":
                for link in s.portConnections:
                    if link.port.kind.name == "Port" and link.port.direction.name == "InOut" and link.expression:
                        e = link.expression
                        if e.kind.name == "Assignment":
                            e = e.left
                        for name, lo, width in signal_lanes(e) or []:
                            bidir[name].append((lo, lo + width))
        signals = {s.hierarchicalPath: s for s in members if s.kind.name in ("Net", "Variable")}
        driven = {}
        for name, s in signals.items():
            try:
                driven[name] = coverage(manager, s, local, bidir.get(name))
            except DriverConflict as conflict:
                conflicts.append(conflict.with_traceback(None))
        if conflicts:
            return
        if local:
            merges[instance.hierarchicalPath] = local
            for key, reason in local.items():
                warnings.add(f"Analog {instance.hierarchicalPath}.{key}: {reason}, union of dependencies")
        if not missing:
            return
        loads = set()

        def read(e):
            if e.kind.name == "NamedValue":
                loads.add(e.symbol.hierarchicalPath)
        for sym in members:
            if sym.kind.name == "Port" and sym.direction.name == "Out" and sym.internalSymbol:
                loads.add(sym.internalSymbol.hierarchicalPath)
            if sym.kind.name == "Instance":
                for link in sym.portConnections:
                    if link.expression and link.port.kind.name == "Port" and link.port.direction.name == "In":
                        link.expression.visit(read)
            if sym.kind.name == "ContinuousAssign":
                sym.assignment.right.visit(read)
        scope = manager.getAnalyzedScope(body)
        if scope:
            for proc in scope.procedures:
                loads.update(r.symbol.hierarchicalPath for r in proc.readSet)
        pins = []
        counts = Counter()
        for cell in missing:
            ty = cell.definitionName
            warnings.add(f"Missing definition: {ty} (black box, inferred pins)")
            types[ty]
            if cell.paramExpressions:
                stop(ty, "unknown parameter interface")
                for i, param in enumerate(cell.syntax.parent.parameters.parameters):
                    if param.kind.name != "Comma":
                        name = param.name.valueText if hasattr(param, "name") else f"SIW_P{i//2}"
                        if name not in params[ty]:
                            params[ty].append(name)
            for key, expr, named in connections(cell):
                if key is None:
                    stop(ty, "wildcard pins cannot be enumerated")
                    continue
                if styles.setdefault(ty, named) != named:
                    stop(ty, "mixed positional and named connections")
                entry = types[ty].setdefault(key, set())
                if expr is None:
                    continue
                lanes = signal_lanes(expr)
                width = expr.type.bitWidth or 1
                if not lanes:
                    # Operators and constants can only feed the cell. A dynamic
                    # select might also be a write, so do not assert that path.
                    if expr.kind.name in ("BinaryOp","UnaryOp","ConditionalOp","IntegerLiteral",
                                          "UnbasedUnsizedIntegerLiteral","Call","Replication","Conversion"):
                        entry.add(("input", width))
                    else:
                        stop(ty, f"unknown direction for {key}")
                        entry.add(("unknown", width))
                    continue
                pins.append((ty, key, lanes, width))
                for net, lo, size in lanes:
                    counts.update((net, bit) for bit in range(lo,lo+size))

        for ty, key, lanes, width in pins:
            directions = set()
            for net, lo, size in lanes:
                if any(a < lo + size and lo < b for a,b in bidir.get(net, ())):
                    directions.add("unknown")
                    continue
                state = driven.get(net)
                if state == "partial":
                    spans = [d.bounds for d in manager.getDrivers(signals[net])]
                    hit = [any(a <= i <= b for a,b in spans) for i in range(lo,lo+size)]
                    state = "full" if all(hit) else "partial" if any(hit) else "none"
                if state == "full":
                    directions.add("input")
                elif state == "none" and net in loads and all(
                        counts[net, i] == 1 for i in range(lo,lo+size)):
                    directions.add("output")
                else:
                    directions.add("unknown")
            direction = next(iter(directions)) if len(directions)==1 else "unknown"
            types[ty][key].add((direction,width))

    # Count elaborated instances without expanding any extra hierarchy.
    from staging import progress
    instances = []

    def collect(node):
        if node.kind.name == "Instance" and not (node.parentScope and node.parentScope.isUninstantiated):
            instances.append(node)

    root.visit(collect)
    instances.sort(key=lambda x: x.hierarchicalPath.count("."), reverse=True)
    progress("Checking instance drivers", 0, len(instances), "Checking children before parents")
    for i, instance in enumerate(instances, 1):
        inspect(instance)
        progress("Checking instance drivers", i, len(instances))
    if conflicts:
        # Do not retain the exception's traceback and elaborated hierarchy
        # through a self-referential list across recovery passes.
        first = conflicts[0]
        batch = DriverConflict(first.signal, first.drivers, first.code)
        batch.all = conflicts
        raise batch
    result = []
    for ty, pins in types.items():
        ports = []
        for key, evidence in pins.items():
            if not evidence:
                if holes is not None:
                    holes.append((ty,key))
                warnings.add(f"Unconnected slot {ty}.{key}: unknown width and direction, omitted")
                direction, width = "input", 1
            else:
                kinds = {k for k,_ in evidence}
                width = max(w for _,w in evidence)
                if len(evidence)>1 or "unknown" in kinds:
                    stop(ty, f"ambiguous pin {key} ({sorted(evidence)})" +
                         ("; read-only placeholder" if kinds != {"output"} else ""))
                # A read-only placeholder cannot introduce a new driver.
                direction = "output" if kinds == {"output"} else "input"
            ports.append(port(direction,key,width))
        text = stub(ty, ports)
        if params[ty]:
            decl = ", ".join(f"parameter {identifier(n)}=0" for n in params[ty])
            text = text.replace(f"{ty}(", f"{ty} #({decl})(", 1)
        result.append(text)
    return result
