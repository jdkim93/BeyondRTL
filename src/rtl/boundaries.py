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


def coverage(manager, signal):
    """Check native driver intervals before optimization can erase a conflict."""
    intervals = sorted(manager.getDrivers(signal), key=lambda d: d.bounds)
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
                raise ValueError(f"Review overlapping drivers at {signal.hierarchicalPath} "
                                 f"(bit offsets {low}..{min(high, prior.bounds[1])})")
        contiguous &= low <= end + 1
        end = max(end, high)
    return "full" if contiguous and end + 1 == signal.type.bitWidth else "partial"


def missing_stubs(root, warnings, manager):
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
        driven = {s.name: coverage(manager, s) for s in members
                  if s.kind.name in ("Net", "Variable")}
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
            direction, width = next(iter(evidence), ("input", 1))
            ports.append(port(direction, key, width))
        result.append(stub(ty, ports))
    return result
