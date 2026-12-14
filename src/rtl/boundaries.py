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


def coverage(manager, signal, merges=None):
    """Check native driver intervals before optimization can erase a conflict."""
    intervals = sorted(manager.getDrivers(signal), key=lambda d: d.bounds)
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
                if merges is not None and (reason := analog_writers(signal, intervals)):
                    merges[signal.name] = reason
                    return "full"
                raise ValueError(f"Review overlapping drivers at {signal.hierarchicalPath} "
                                 f"(bit offsets {low}..{min(high, prior.bounds[1])})")
        contiguous &= low <= end + 1
        end = max(end, high)
    return "full" if contiguous and end + 1 == signal.type.bitWidth else "partial"


def missing_stubs(root, warnings, manager, merges=None, holes=None):
    # Each occurrence contributes evidence. Never infer from the spelling of a pin.
    types = defaultdict(dict)
    styles = {}
    seen = set()

    def inspect(instance):
        if instance.kind.name != "Instance" or instance.hierarchicalPath in seen:
            return
        seen.add(instance.hierarchicalPath)
        # Slang tracks drivers on the canonical body. Do not transfer its
        # instance path to the project or count its drivers a second time.
        body = instance.canonicalBody or instance.body
        members = list(body)
        local = {} if merges is not None else None
        driven = {s.name: coverage(manager, s, local) for s in members
                  if s.kind.name in ("Net", "Variable")}
        if local:
            merges[instance.hierarchicalPath] = local
            for key, reason in local.items():
                warnings.add(f"Analog {instance.hierarchicalPath}.{key}: {reason}, union of dependencies")
        missing = [s for s in members if s.kind.name == "UninstantiatedDef"]
        if not missing:
            return
        bidirectional = set()
        loads = set()
        widths = {}
        for sym in members:
            if sym.kind.name == "Port":
                if sym.direction.name not in ("In", "Out"):
                    bidirectional.add(sym.name)
                if sym.direction.name == "Out":
                    loads.add(sym.name)
            if sym.kind.name in ("Net", "Variable"):
                widths[sym.name] = sym.type.bitWidth
            if sym.kind.name == "Instance":
                for link in sym.portConnections:
                    expr = link.expression
                    if expr is None:
                        continue
                    if expr.kind.name == "Assignment":
                        expr = expr.left
                    if expr.kind.name == "NamedValue":
                        if link.port.direction.name == "In":
                            loads.add(expr.symbol.name)
                        elif link.port.direction.name != "Out":
                            bidirectional.add(expr.symbol.name)
        scope = manager.getAnalyzedScope(body)
        if scope:
            for proc in scope.procedures:
                loads.update(r.symbol.name for r in proc.readSet)
        pins = []
        for cell in missing:
            ty = cell.definitionName
            warnings.add(f"Missing definition: {ty} (black box, inferred pins)")
            if cell.paramExpressions:
                raise ValueError(f"Review parameters on missing module {ty}")
            slots = [v for v in cell.syntax.connections if v.kind.name != "Comma"]
            for i, item in enumerate(slots):
                named = item.kind.name == "NamedPortConnection"
                if styles.setdefault(ty, named) != named:
                    raise ValueError(f"Cannot mix positional and named pins on missing {ty}")
                key = item.name.valueText if named else f"p{i}"
                expr = getattr(item, "expr", None)
                if item.kind.name == "WildcardPortConnection":
                    raise ValueError(f"Unknown wildcard pins on {ty}")
                net = str(expr).strip() if expr is not None else ""
                if not net and named and "(" not in str(item):
                    net = key
                pins.append((ty, key, net))
        counts = Counter(net for _, _, net in pins)
        for ty, key, net in pins:
            entry = types[ty].setdefault(key, set())
            if not net:
                continue
            if net in bidirectional or driven.get(net) == "partial":
                raise ValueError(f"Unknown black box direction: {ty}.{key} on partial or bidirectional {net}")
            if driven.get(net) == "full":
                entry.add(("input", widths[net]))
            elif net in loads and counts[net] == 1 and driven.get(net) == "none":
                entry.add(("output", widths[net]))
            elif match := re.fullmatch(r"(\d+)'[bBoOdDhH][a-fA-F0-9xXzZ_]+", net):
                entry.add(("input", int(match.group(1))))
            else:
                raise ValueError(f"Unknown black box direction: {ty}.{key} on {net}")

    root.visit(inspect)
    result = []
    for ty, pins in types.items():
        ports = []
        for key, evidence in pins.items():
            if len(evidence) > 1:
                raise ValueError(f"Conflicting black box pin {ty}.{key}")
            # A positional hole still consumes a slot. Its dummy input is never connected.
            if not evidence and holes is not None:
                holes.append((ty, key))
                warnings.add(f"Unconnected slot {ty}.{key}: unknown width and direction, omitted")
            direction, width = next(iter(evidence), ("input", 1))
            ports.append(port(direction, key, width))
        result.append(stub(ty, ports))
    return result
