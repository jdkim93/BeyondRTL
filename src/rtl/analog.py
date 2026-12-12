"""Signal dependencies for mixed RTL. No digital expression or numeric simulation."""
from collections import defaultdict
import re
import pyslang as sv

from boundaries import identifier, port, stub


def scalar_dependencies(symbol, targets):
    """Track blocking updates in simple mixed processes, including branch joins.

    Never narrow a dependency for a partial write, a call or a timed process.
    Slang supplies control flow; each state maps symbols to their input sets.
    """
    if symbol.kind.name != "ProceduralBlock":
        return None
    unsupported = set()
    def eligible(x):
        if isinstance(x, sv.ast.Statement) and x.kind.name not in (
                "List", "Block", "Conditional", "ExpressionStatement", "Empty"):
            unsupported.add(x.kind.name)
        if x.kind.name in ("Call", "HierarchicalValue", "Increment", "Decrement"):
            unsupported.add(x.kind.name)
        if x.kind.name == "Assignment" and (
                x.left.kind.name != "NamedValue" or x.isCompound or x.isNonBlocking):
            unsupported.add("nonblocking or partial assignment")
    symbol.body.visit(eligible)
    if unsupported:
        return None

    flow = sv.analysis.FlowAnalysis(symbol)
    controls = set()
    def inputs(expr):
        env = flow.currentState or {}
        result = set()
        def read(x):
            if x.kind.name == "NamedValue" and x.symbol.kind.name not in ("Parameter", "EnumValue"):
                result.update(env.get(x.symbol.name, {x.symbol.name}))
        expr.visit(read)
        return result

    def write(expr):
        if flow.currentState is None:
            unsupported.add("unreachable")
        else:
            flow.currentState[expr.left.symbol.name] = inputs(expr.right)

    def condition(stmt):
        for cond in stmt.conditions:
            controls.update(inputs(cond.expr))

    def join(left, right):
        left, right = left or {}, right or {}
        return {k: left.get(k, {k}) | right.get(k, {k}) for k in left.keys() | right.keys()}

    flow.currentState = {}
    flow.createTopState = dict
    flow.onStateCopy = lambda state: dict(state or {})
    flow.onBranchMerge = join
    flow.onAssignment = write
    flow.onConditionalBegin = condition
    try:
        flow.run(symbol.body)
        state = flow.currentState or {}
        if unsupported or flow.bad or not targets.keys() <= state.keys():
            return None
        return {key: state[key] | controls for key in targets}
    finally:
        # Avoid retaining the compilation through the callback closures.
        flow.onAssignment = flow.onConditionalBegin = lambda _: None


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
        if call.subroutineName not in (
                "$itor", "$rtoi", "$bitstoreal", "$realtobits", "$signed", "$unsigned"):
            unsupported.add("unsupported call")
    if unsupported or not writes:
        raise ValueError(f"Review mixed process {symbol.hierarchicalPath}: {sorted(unsupported)}")
    return scalar_dependencies(symbol, writes) or {key: reads for key in writes}, writes


def model(instance):
    body = instance.body
    widths = {}
    reals = set()
    for s in body:
        if s.kind.name in ("Net", "Variable", "Port"):
            if s.type.isFloating:
                if s.kind.name == "Port":
                    raise ValueError(f"Review real interface {s.hierarchicalPath}")
                reals.add(s.name)
            else:
                widths[s.name] = s.type.bitWidth
    graph = defaultdict(set)
    outputs = {}
    remove = set()
    for node in body.syntax.members:
        if node.kind.name == "DataDeclaration" and node.type.kind.name in ("RealType", "ShortRealType", "RealTimeType"):
            if any(d.kind.name == "Declarator" and d.initializer for d in node.declarators):
                raise ValueError("Review initialized real variable")
            remove.add((node.sourceRange.start.offset, node.sourceRange.end.offset))
    for s in body:
        if s.kind.name not in ("ContinuousAssign", "ProceduralBlock"):
            continue
        # The loop interpreter is reserved for mixed processes. Purely
        # digital procedural loops belong to read_slang.
        signals = set()
        def detect(x):
            if x.kind.name in ("MemberAccess", "ElementSelect") and x.type.isFloating:
                raise ValueError(f"Review real array or field access in {instance.hierarchicalPath}")
            if x.kind.name == "NamedValue" and x.symbol.type.isFloating:
                signals.add(x.symbol.name)
            if x.kind.name == "RealLiteral" or (x.kind.name == "Call" and x.type.isFloating):
                signals.add("real")
        s.visit(detect)
        if not signals:
            continue
        info = reads_and_writes(s)
        if info is None:
            continue
        reads, writes = info
        node = s.syntax
        if s.kind.name == "ContinuousAssign":
            node = node.parent
            if node.kind.name != "ContinuousAssign" or len(node.assignments) != 1:
                raise ValueError("Review multiple or inline real assignments")
        if node.kind.name not in ("AlwaysCombBlock", "ContinuousAssign", "AlwaysBlock"):
            raise ValueError("Review sequential mixed logic")
        remove.add((node.sourceRange.start.offset, node.sourceRange.end.offset))
        for target, (base, width) in writes.items():
            if target in graph or (base not in reals and base not in widths):
                raise ValueError(f"Conflicting or unknown mixed driver: {target}")
            graph[target].update(reads[target])
            if base not in reals:
                outputs[target] = width

    result = []
    for target, width in sorted(outputs.items()):
        pending = list(graph[target])
        visited = set()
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
                inputs[identifier(key)] = widths[key]
            else:
                raise ValueError(f"Unresolved mixed dependency {key}")
        result.append((target, width, sorted(inputs.items())))
    return sorted(remove), result


def partition(texts, name, warnings):
    if not any(re.search(r"\b(?:real|shortreal|realtime)\b", text) for text in texts):
        return texts
    # Reparse the expanded copy. Its byte offsets are independent of includes and macros.
    source = "\n".join(texts)
    tree = sv.syntax.SyntaxTree.fromText(source)
    options = sv.ast.CompilationOptions()
    options.topModules = {name}
    options.flags |= sv.ast.CompilationFlags.DisableInstanceCaching
    compilation = sv.ast.Compilation(sv.Bag([options]))
    compilation.addSyntaxTree(tree)
    root = compilation.getRoot()
    errors = [d for d in compilation.getAllDiagnostics() if d.isError()]
    if errors:
        raise ValueError(sv.DiagnosticEngine.reportAll(tree.sourceManager, errors))
    plans = {}

    def inspect(x):
        if x.kind.name != "Instance":
            return
        syntax = x.body.syntax
        if not syntax or not re.search(r"\b(?:real|shortreal|realtime)\b", str(syntax)):
            return
        key = syntax.endmodule.location.offset
        plan = model(x)
        removed, outputs = plan
        known, variants = plans.setdefault(key, (removed, []))
        if removed != known:
            raise ValueError(f"Review parameter-dependent real boundary at {x.hierarchicalPath}")

        if outputs not in variants:
            variants.append(outputs)

    root.visit(inspect)
    edits = []
    stubs = []
    for end, (removed, variants) in plans.items():
        edits.extend((a, b, "") for a, b in removed)
        signatures = set()
        for outputs in variants:
            signature = tuple(sorted((signal, width) for target, w, inputs in outputs
                                     for signal, width in [*inputs, (target, w)]))
            if signature in signatures:
                raise ValueError("Ambiguous mixed boundary specialization")
            signatures.add(signature)
            condition = " && ".join(f"$bits({key}) == {w}" for key, w in signature)
            for target, width, inputs in outputs:
                ty = f"SIW_analog_{len(stubs)}"
                if ty in source:
                    raise ValueError(f"Boundary name collision: {ty}")
                ports = [port("input", f"in{i}", w) for i, (_, w) in enumerate(inputs)]
                ports.append(port("output", "result", width))
                stubs.append(stub(ty, ports))
                args = ", ".join([key for key, _ in inputs] + [target])
                cell = f"{ty} u_{ty}({args});"
                if len(variants) > 1:
                    cell = f"if ({condition}) begin : gen_{ty} {cell} end"
                edits.append((end, end, f"\n{cell}\n"))
    if not edits:
        return texts
    warnings.add("Real-valued paths use conservative signal dependencies")
    raw = source.encode("utf8")
    for start, end, new in sorted(edits, reverse=True):
        raw = raw[:start] + new.encode("utf8") + raw[end:]
    return [raw.decode("utf8"), *stubs]
