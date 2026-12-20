"""Signal dependencies for mixed RTL. No digital expression or numeric simulation."""
from collections import defaultdict
import re
import pyslang as sv

from boundaries import identifier, port, stub, simple_initial
from mixed_flow import Cut, OpaqueModel, Process, inspect_process, real_parts, safe_system_call
from real_ports import interface
from analog_objects import check_object

DEFAULT_SCALE = "1ns/1ps"


def reads_and_writes(symbol):
    reads = set()
    writes = {}
    floating = False
    calls = []
    unsupported = set()
    bindings = {}

    def visit(expr):
        nonlocal floating
        kind = expr.kind.name
        if kind == "ForLoop":
            if len(expr.initializers) == len(expr.steps) == 1:
                init, limit = expr.initializers[0], expr.stopExpr
                if (init.kind.name == "Assignment" and init.left.kind.name == "NamedValue"
                        and limit and limit.kind.name == "BinaryOp"):
                    var = init.left.symbol
                    key = var.name
                    def compact(x):
                        return re.sub(r"\s+", "", str(x.syntax))
                    if (compact(init) == key + "=0" and compact(expr.steps[0]) == key + "=" + key + "+1"
                            and re.fullmatch(re.escape(key) + r"<\w+", compact(limit))):
                        upper = limit.right.constant
                        if upper is None and limit.right.kind.name == "NamedValue" and limit.right.symbol.kind.name == "Parameter":
                            upper = limit.right.symbol.value
                        if upper is not None and 0 < int(upper.value) <= 512:
                            for i in range(int(upper.value)):
                                bindings[var.hierarchicalPath] = i
                                expr.body.visit(visit)
                            del bindings[var.hierarchicalPath]
                            return sv.ast.VisitAction.Skip
            unsupported.add("loop with unknown bounds")
        if kind == "Assignment":
            lhs = expr.left
            target = lhs
            if lhs.kind.name in ("RangeSelect", "ElementSelect"):
                target = lhs.value
            if target.kind.name != "NamedValue" or not lhs.syntax:
                unsupported.add("complex assignment target")
            else:
                text = str(lhs.syntax).strip()
                if lhs.kind.name == "ElementSelect" and lhs.selector.kind.name == "NamedValue":
                    index = bindings.get(lhs.selector.symbol.hierarchicalPath)
                    if index is not None:
                        text = f"{target.symbol.name}[{index}]"
                if not re.fullmatch(r"\w+(?:\[\s*\d+\s*(?::\s*\d+\s*)?\])?", text):
                    unsupported.add("dynamic write")
                writes[text] = (target.symbol.name, lhs.type.bitWidth)
                floating |= target.symbol.type.isFloating
            if expr.isCompound:
                unsupported.add("compound write")
            expr.right.visit(visit)
            return sv.ast.VisitAction.Skip
        if kind == "NamedValue":
            if expr.symbol.hierarchicalPath not in bindings and expr.symbol.kind.name not in ("Parameter", "EnumValue"):
                reads.add(expr.symbol.name)
            floating |= expr.symbol.type.isFloating
        elif kind == "Call":
            calls.append(expr)
            floating |= expr.type.isFloating
        elif kind == "RealLiteral":
            floating = True
        elif kind in ("HierarchicalValue", "ForLoop", "WhileLoop", "Timed"):
            unsupported.add(kind)

    symbol.visit(visit)
    if not floating:
        return None
    # For a pure function include all actual arguments and captured module
    # signals. Do not execute its body or propagate writes outside the frame.
    visited = set()
    for call in calls:
        if not call.isSystemCall:
            fn = call.subroutine
            if fn.hierarchicalPath in visited:
                continue
            visited.add(fn.hierarchicalPath)
            if fn.subroutineKind.name != "Function" or any(a.direction.name != "In" for a in fn.arguments):
                raise ValueError("Review mixed function with output arguments")
            def captured(x):
                if x.kind.name == "Call":
                    calls.append(x)
                if x.kind.name == "HierarchicalValue":
                    unsupported.add("hierarchical call")
                if x.kind.name == "NamedValue" and x.symbol.kind.name != "Parameter":
                    if not x.symbol.hierarchicalPath.startswith(fn.hierarchicalPath + "."):
                        reads.add(x.symbol.name)
                if x.kind.name == "Assignment":
                    if x.left.kind.name != "NamedValue" or not x.left.symbol.hierarchicalPath.startswith(fn.hierarchicalPath + "."):
                        unsupported.add("function side effect")
            fn.body.visit(captured)
            continue
        if not safe_system_call(call):
            unsupported.add("unsupported call")
    if unsupported or not writes:
        raise ValueError(f"Review mixed process {symbol.hierarchicalPath}: {sorted(unsupported)}")
    return {key: reads for key in writes}, writes


def merged_initial(s, merges):
    if not merges or s.kind.name != "ProceduralBlock" or s.procedureKind.name != "Initial":
        return False
    writes = set()
    def collect(x):
        if x.kind.name == "Assignment" and x.left.kind.name == "NamedValue":
            writes.add(x.left.symbol.name)
    s.visit(collect)
    return bool(writes & merges.keys()) and simple_initial(s)


def model(instance, qualities=None, exposed=None, merges=None, roles=None):
    merges = merges or {}
    body = instance.body
    if exposed is None:
        exposed = interface(instance)[1]
    widths = {}
    reals = set()
    members = {s.name: s for s in body if s.kind.name in ("Net", "Variable")}
    parts = {}
    remove = set()
    cuts = defaultdict(list)
    objects = set()
    object_reads = defaultdict(set)

    def discard(node):
        remove.add((node.sourceRange.start.offset, node.sourceRange.end.offset))

    for s in body:
        if s.kind.name in ("Net", "Variable", "Port"):
            if s.type.isClass:
                if s.kind.name != "Variable" or s.syntax.parent.kind.name != "DataDeclaration":
                    raise ValueError(f"Unsupported class boundary {s.hierarchicalPath}")
                check_object(s)
                discard(s.syntax.parent)
                parts[s.name] = {s.name}
                reals.add(s.name)
                objects.add(s.name)
                continue
            keys = real_parts(s.type, s.name)
            if s.name in exposed:
                widths.update(dict.fromkeys(keys, 1))
                if not s.type.isFloating:
                    parts[s.name] = keys
                continue
            if keys:
                if s.kind.name == "Port":
                    raise ValueError(f"Review real interface {s.hierarchicalPath}")
                node = s.syntax.parent
                if node.kind.name != "DataDeclaration" or (s.initializer and not s.type.isFloating):
                    raise ValueError(f"Review initialized real variable {s.hierarchicalPath}")
                discard(node)
                parts[s.name] = keys
                reals.update(keys)
            else:
                widths[s.name] = s.type.bitWidth
    graph = defaultdict(set)
    port_inits = {s.name: s.initializer for s in body if s.kind.name == "Port" and s.initializer}
    for key in parts.keys() | merges.keys():
        init = members[key].initializer or port_inits.get(key)
        if init is not None:
            if key not in parts:
                discard(members[key].syntax.initializer)
            graph[key].update(Process(parts, members).read(init, {}))
    joined = set()
    outputs = {}
    for s in body:
        if s.kind.name not in ("ContinuousAssign", "ProceduralBlock"):
            continue
        # The loop interpreter is reserved for mixed processes. Purely
        # digital procedural loops belong to read_slang.
        mixed, use_flow, calls = inspect_process(s)
        if not mixed and not merged_initial(s, merges):
            continue
        if use_flow:
            cut = Process(parts, members).analyze(s, calls)
            reads, writes = cut.reads, cut.writes
            for obj in cut.objects:
                for deps in reads.values():
                    object_reads[obj].update(deps)
            for target in writes:
                cuts[target].append(cut)
            for fn in calls:
                if fn.subroutineKind.name == "Task" and fn in body:
                    discard(fn.syntax)
        else:
            info = reads_and_writes(s)
            if not info:
                raise ValueError(f"Unresolved mixed process {s.hierarchicalPath}")
            reads, writes = info
            for target in writes:
                cuts[target].append(Cut(reason="function or loop input union"))
        if not writes:
            raise ValueError(f"No mixed output boundary at {s.hierarchicalPath}")
        node = s.syntax
        if s.kind.name == "ContinuousAssign":
            node = node.parent
            if node.kind.name != "ContinuousAssign" or len(node.assignments) != 1:
                raise ValueError("Review multiple or inline real assignments")
        if node.kind.name not in ("AlwaysCombBlock", "ContinuousAssign", "AlwaysBlock", "AlwaysFFBlock") and not (
                node.kind.name == "InitialBlock" and (simple_initial(s) or use_flow)):
            raise ValueError("Review sequential mixed logic")
        discard(node)
        for target, (base, width) in writes.items():
            if target in graph and target in merges:
                joined.add(target)
            elif target in graph or (base not in reals and base not in widths):
                raise ValueError(f"Conflicting or unknown mixed driver: {target}")
            graph[target].update(reads[target])
            if base not in reals:
                outputs[target] = 1 if base in exposed else width

    for obj in objects:
        if obj not in graph:
            raise ValueError(f"Uninitialized class object {obj}")
        graph[obj].update(object_reads[obj])
    if joined != merges.keys():
        raise ValueError(f"Cannot isolate analog writers {sorted(merges.keys()-joined)}")
    result = []
    for target, width in sorted(outputs.items()):
        pending = list(graph[target])
        visited = {target}
        inputs = {}
        while pending:
            key = pending.pop()
            if key in visited:
                continue
            visited.add(key)
            if key in reals and key in graph:
                pending.extend(graph[key])
            elif key in widths:
                if not widths[key]:
                    raise ValueError(f"Review non-integral mixed dependency {key}")
                inputs[key if key in exposed else identifier(key)] = widths[key]
            else:
                raise ValueError(f"Unresolved mixed dependency {key}")
        if qualities is not None:
            affected = [c for k in visited for c in cuts.get(k, [])]
            if roles is not None:
                # Resolve timing/control expressions through internal real temporaries.
                labels = {}
                for kind in ("control", "timing"):
                    todo = [k for c in affected for k in getattr(c, kind)]
                    seen = set()
                    while todo:
                        key = todo.pop()
                        if key in seen:
                            continue
                        seen.add(key)
                        if key in inputs:
                            labels[key] = kind
                        elif key in reals:
                            todo.extend(graph.get(key, ()))
                roles[target] = labels
            reasons = sorted({c.reason for c in affected if c.reason} |
                             {merges[k] for k in visited if k in merges})
            level = ("blackbox" if any(c.opaque for c in affected) else
                     "conservative" if reasons else "state" if any(c.state for c in affected) else "")
            qualities[target] = (level, ", ".join(reasons))
        result.append((target, width, sorted(inputs.items())))
    return sorted(remove), result


def opaque_leaf(instance, qualities, reason, merges=None):
    """Only remove an isolated analog leaf with explicit input and output ports."""
    inputs, outputs = [], []
    removed = []
    body = instance.body
    for s in body:
        k = s.kind.name
        if k == "Port":
            if (s.direction.name in ("In", "Out") and s.type.isUnpackedArray
                    and s.type.arrayElementType.isFloating):
                pins = inputs if s.direction.name == "In" else outputs
                pins.extend((key, 1) for key in sorted(real_parts(s.type, identifier(s.name))))
                continue
            if s.name in (merges or {}) and s.initializer:
                init = s.internalSymbol.syntax.initializer.sourceRange
                removed.append((init.start.offset, init.end.offset))
            if (s.direction.name not in ("In", "Out") or not (s.type.isIntegral or s.type.isFloating)
                    or s.type.bitWidth < 1):
                raise ValueError(f"Unclear analog port {s.hierarchicalPath}")
            (inputs if s.direction.name == "In" else outputs).append(
                (identifier(s.name), 1 if s.type.isFloating else s.type.bitWidth))
        elif k in ("ContinuousAssign", "ProceduralBlock"):
            if not inspect_process(s)[0] and not merged_initial(s, merges):
                raise ValueError(f"Cannot isolate analog region from digital logic ({reason})")
        elif k not in ("Net", "Variable", "Parameter", "TypeAlias", "Subroutine"):
            raise ValueError(f"Cannot isolate analog boundary containing {k} ({reason})")
    if not outputs:
        raise ValueError(f"No outputs for opaque model ({reason})")

    def guard(x):
        if x.kind.name in ("HierarchicalValue", "HierarchicalReference"):
            raise ValueError(f"External reference in opaque model {x.syntax}")

    body.visit(guard)
    for node in body.syntax.members:
        if node.kind.name not in ("PortDeclaration", "ParameterDeclarationStatement"):
            removed.append((node.sourceRange.start.offset, node.sourceRange.end.offset))
    for target, _ in outputs:
        qualities[target] = ("blackbox", str(reason))
    return removed, [(key, width, sorted(inputs)) for key, width in sorted(outputs)]


def needs_partition(text):
    return re.search(r"\b(?:real|shortreal|realtime|wait|forever|class)\b|"
                     r"\$(?:u?random|time|stime)", text)


def partition(texts, name, warnings, port_types=None, merges=None, temporal=None):
    merges = dict(merges or {})
    if port_types is None:
        port_types = {}
    if temporal is not None and not temporal and not merges and not any(map(needs_partition, texts)):
        return texts
    # Reparse the expanded copy. Its byte offsets are independent of includes and macros.
    source = "\n".join(texts)
    tree = sv.syntax.SyntaxTree.fromText(source)
    options = sv.ast.CompilationOptions()
    options.defaultTimeScale = sv.TimeScale.fromString(DEFAULT_SCALE)
    options.topModules = {name}
    options.flags |= sv.ast.CompilationFlags.DisableInstanceCaching
    compilation = sv.ast.Compilation(sv.Bag([options]))
    compilation.addSyntaxTree(tree)
    root = compilation.getRoot()
    errors = [d for d in compilation.getAllDiagnostics() if d.isError()]
    if errors:
        raise ValueError(sv.DiagnosticEngine.reportAll(tree.sourceManager, errors))
    plans = {}
    replacements = set()

    def inspect(x):
        if x.kind.name != "Instance":
            return
        syntax = x.body.syntax
        if not syntax:
            return
        key = syntax.endmodule.location.offset
        qualities = {}
        roles = {}
        try:
            writers = merges.pop(x.hierarchicalPath, {})
            ports, signals, changes = interface(x, warnings, writers)
            if (temporal is not None and x.definition.name not in temporal and
                    not writers and not signals and not needs_partition(str(syntax))):
                return
            if ports and port_types.setdefault(x.definition.name, ports) != ports:
                raise ValueError("Conflicting real port specializations")
            replacements.update(changes)
            try:
                removed, outputs = model(x, qualities, signals, writers, roles)
            except OpaqueModel as reason:
                roles.clear()
                removed, outputs = opaque_leaf(x, qualities, reason, writers)
        except ValueError as error:
            raise ValueError(f"Mixed boundary {x.hierarchicalPath}: {error}") from error
        for target, (level, reason) in qualities.items():
            if reason:
                warnings.add(f"Analog {level} {x.hierarchicalPath}.{target}: {reason}")
        # A selected element is always one token, even when the enclosing
        # array changes bounds between parameter specializations.
        bounds = tuple(sorted((s.name, s.type.fixedRange.left, s.type.fixedRange.right)
                              for s in x.body if s.kind.name in ("Net", "Variable")
                              and s.name in signals and s.type.isUnpackedArray))
        outputs = [(t, w, ins, qualities[t][0], signals, roles.get(t, {})) for t, w, ins in outputs]
        known, variants = plans.setdefault(key, (removed, []))
        if removed != known:
            raise ValueError(f"Review parameter-dependent real boundary at {x.hierarchicalPath}")

        if (bounds, outputs) not in variants:
            variants.append((bounds, outputs))

    root.visit(inspect)
    if merges:
        raise ValueError(f"Unresolved analog writers in {sorted(merges)}")
    edits = list(replacements)
    stubs = []
    for end, (removed, variants) in plans.items():
        edits.extend((a, b, "") for a, b in removed)
        signatures = set()
        for bounds, outputs in variants:
            if not outputs:
                continue
            arrays = {key for key, _, _ in bounds}
            signature = {f"$bits({signal}) == {width}" for target, w, inputs, _, _, _ in outputs
                         for signal, width in [*inputs, (target, w)]
                         if signal.split("[")[0] not in arrays}
            signature.update(f"$left({key}) == {left} && $right({key}) == {right}"
                             for key, left, right in bounds)
            signature = tuple(sorted(signature))
            if signature in signatures:
                raise ValueError("Ambiguous mixed boundary specialization")
            signatures.add(signature)
            condition = " && ".join(signature)
            for target, width, inputs, level, signals, labels in outputs:
                tag = level + "_" if level else ""
                ty = f"SIW_analog_{tag}{len(stubs)}"
                if ty in source:
                    raise ValueError(f"Boundary name collision: {ty}")
                names = [f"{labels.get(n, 'in')}{i}" for i, (n, _) in enumerate(inputs)]
                ports = [port("input", names[i], w) for i, (_, w) in enumerate(inputs)]
                ports.append(port("output", "result", width))
                stubs.append(stub(ty, ports))
                types = {names[i]: signals[n] for i, (n, _) in enumerate(inputs) if n in signals}
                if target in signals:
                    types["result"] = signals[target]
                if types:
                    port_types[ty] = types
                args = ", ".join([key for key, _ in inputs] + [target])
                cell = f"{ty} u_{ty}({args});"
                if len(variants) > 1:
                    cell = f"if ({condition}) begin : gen_{ty} {cell} end"
                edits.append((end, end, f"\n{cell}\n"))
    if not edits:
        return texts
    warnings.add("Real-valued paths use signal dependencies, without numerical simulation")
    # Slang offsets are UTF-8 bytes in the single compilation unit. Apply
    # edits once per affected source, retaining all other strings by reference.
    pending = sorted(edits, reverse=True)
    result = []
    base = 0
    for text in texts:
        raw = text.encode("utf8")
        limit = base + len(raw)
        if pending and pending[-1][0] <= limit:
            buf, cursor = bytearray(), base
            while pending and pending[-1][0] <= limit:
                start, end, new = pending.pop()
                if not cursor <= start <= end <= limit:
                    raise ValueError("Overlapping or cross-file analog change")
                buf.extend(raw[cursor-base:start-base])
                buf.extend(new.encode("utf8"))
                cursor = end
            buf.extend(raw[cursor-base:])
            text = buf.decode("utf8")
        result.append(text)
        base = limit + 1
    if pending:
        raise ValueError("Invalid analog source offset")
    return result + stubs
