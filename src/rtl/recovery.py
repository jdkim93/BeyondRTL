"""Conservative edits to the analysis copy. Never infer paths through a cut."""
import re
from collections import defaultdict
import pyslang as sv
from boundaries import identifier, port, stub


class Unsafe(ValueError):
    """Cannot prove a local boundary."""


def directives(text):
    return re.search(rb"`(define|undef|undefineall|include|ifn?def|elsif|else|endif|pragma|timescale|default_nettype|resetall|line|celldefine|endcelldefine|begin_keywords|end_keywords)\b", text)


def span(node, buf, raw):
    r = node.sourceRange
    a, b = r.start.offset, r.end.offset
    if r.start.buffer != buf or r.end.buffer != buf or not 0 <= a < b <= len(raw):
        raise Unsafe("nonlocal source range")
    # Macro references are fine. Removing directives could change later RTL.
    if directives(raw[a:b]):
        raise Unsafe("preprocessor directive in source range")
    return a, b


def components(conflicts):
    """Bipartite traversal. Reads never join two independent driver groups."""
    by_writer = defaultdict(list)
    for d in conflicts:
        for driver in d.drivers:
            by_writer[driver.containingSymbol].append(d)
    seen = set()
    for seed in conflicts:
        if seed in seen:
            continue
        group, writers, pending = [], [], [seed]
        while pending:
            d = pending.pop()
            if d in seen:
                continue
            seen.add(d)
            group.append(d)
            for driver in d.drivers:
                w = driver.containingSymbol
                if w not in writers:
                    writers.append(w)
                    pending.extend(by_writer[w])
        yield group, writers


def independent(w, targets):
    """Only split flat, untimed NBA lists under a single edge control."""
    if w.kind.name != "ProceduralBlock" or w.procedureKind.name not in ("Always", "AlwaysFF"):
        return []
    body = w.body
    if (body.kind.name != "Timed" or body.timing.kind.name != "SignalEvent"
            or body.timing.edge.name not in ("PosEdge", "NegEdge")):
        return []
    block = body.stmt
    if block.kind.name != "Block" or block.blockKind.name != "Sequential" or block.body.kind.name != "List":
        return []
    removed = []
    for stmt in block.body.list:
        if stmt.kind.name != "ExpressionStatement" or stmt.expr.kind.name != "Assignment":
            return []
        expr = stmt.expr
        if not expr.isNonBlocking or expr.timingControl or expr.op or expr.left.kind.name != "NamedValue":
            return []
        if expr.left.symbol in targets:
            removed.append(stmt)
    return removed if len(removed) < len(block.body.list) else []


def signals(node, scope, inputs, outputs, skip=()):
    def inspect(n):
        k = n.kind.name
        if k == "Assignment":
            if n.left.kind.name != "NamedValue" or n.op:
                raise Unsafe("compound or partial write")
            if n.left.symbol in skip:
                return sv.ast.VisitAction.Skip
            outputs[n.left.symbol] = None
        elif k == "NamedValue" and n.symbol.kind.name != "Parameter":
            s = n.symbol
            if (s.kind.name not in ("Net", "Variable") or not s.type.isIntegral
                    or s.hierarchicalPath != scope + "." + s.name):
                raise Unsafe("nonlocal signal")
            inputs[s] = None
        elif k == "Call" and n.isSystemCall and n.subroutineName in {
                "$sin", "$cos", "$tan", "$sqrt", "$ln", "$log10", "$exp", "$pow",
                "$ceil", "$floor", "$abs", "$signed", "$unsigned", "$clog2", "$bits",
                "$itor", "$rtoi", "$realtobits", "$bitstoreal"}:
            return
        elif k in ("Call", "HierarchicalValue", "EventTrigger", "Force", "Release",
                   "ProceduralAssign", "ProceduralDeassign", "Invalid", "ForkJoin") or (
                k == "UnaryOp" and ("Increment" in n.op.name or "Decrement" in n.op.name)):
            raise Unsafe("unverified side effects")
    node.visit(inspect)


def boundary(base, inputs, outputs, raw, cells, stopped, warnings, reason, wire=None):
    ins = [s for s in inputs if wire or s not in outputs]
    if not outputs:
        raise Unsafe("unknown outputs")
    ty = identifier("SIW_failed_" + base)
    while ty in stopped or ty.encode() in raw:
        ty += "_"
    ports = [port("input", "D" + str(i), s.type.bitWidth) for i, s in enumerate(ins)]
    ports.extend(port("output", "Y" + str(i), s.type.bitWidth) for i, s in enumerate(outputs))
    args = [identifier(s.name) for s in ins]
    args.extend([wire] if wire else [identifier(s.name) for s in outputs])
    cells.append(stub(ty, ports))
    stopped.add(ty)
    warnings.add(f"Black box {ty}: {reason}. Outputs: {', '.join(s.name for s in outputs)}. Internal Trace disabled")
    return f" {ty} {ty}_cut({', '.join(args)}); ".encode()


def isolate_group(group, writers, module, buf, raw, edits, cells, stopped, warnings):
    targets = {d.signal for d in group}
    scope = group[0].signal.hierarchicalPath.rsplit(".", 1)[0]
    inputs, outputs, removed = {}, {}, []
    whole = []
    for w in writers:
        node = w.syntax
        if not node or not node.parent:
            raise Unsafe("implicit writer")
        if w.kind.name == "ContinuousAssign":
            node = node.parent
            if node.kind.name != "ContinuousAssign" or len(node.assignments) != 1:
                raise Unsafe("shared assign")
        elif w.kind.name != "ProceduralBlock" or w.procedureKind.name not in (
                "Always", "AlwaysFF", "AlwaysComb", "AlwaysLatch", "Initial"):
            raise Unsafe("unsupported writer")
        generated = node.parent != module
        if generated:
            # A loop repeats the same source span. Only collapse a sole writer
            # to a whole module signal, never an indexed or loop-local target.
            block = node.parent
            if (block.kind.name != "GenerateBlock" or block.parent.kind.name != "LoopGenerate"
                    or block.parent.parent != module or any(
                        isinstance(child, sv.syntax.SyntaxNode) and child != node
                        and child.kind.name != "NamedBlockClause" for child in block)):
                raise Unsafe("nested writer")
            node = block.parent
        cut = [] if generated else independent(w, targets)
        reads, writes = {}, {}
        signals(w, scope, reads, writes)
        if generated and (len(writes) != 1 or not targets.issuperset(writes)):
            raise Unsafe("shared generate body")
        if cut:
            reads.clear()
            signals(w, scope, reads, outputs, writes.keys() - targets)
            removed.extend(span(s, buf, raw) for s in cut)
        else:
            outputs.update(writes)
            whole.append(span(node, buf, raw))
            removed.append(whole[-1])
        inputs.update(reads)
    if not targets.issubset(outputs) or any(s not in inputs for s in outputs):
        raise Unsafe("incomplete boundary")
    for key in set(removed):
        if key in edits:
            raise Unsafe("overlapping edits")
        edits[key] = b""
    reason = " / ".join(d.code for d in group) + f" ({len(writers)} processes)"
    instance = boundary(module.header.name.valueText + "_" + group[0].signal.name,
                        inputs, outputs, raw, cells, stopped, warnings, reason)
    if whole:
        # Keep the diagnostic on an original writer line, including after reload.
        edits[min(whole)] = instance
    else:
        end = module.endmodule.location.offset
        edits[end, end] = edits.get((end, end), b"") + instance


def synthesis_cuts(texts, top, failures, stopped, warnings):
    """Use precise Yosys source positions only on unchanged, elaborated units."""
    opts = sv.ast.CompilationOptions()
    opts.topModules = {top}
    opts.defaultTimeScale = sv.TimeScale.fromString("1ns/1ps")
    comp = sv.ast.Compilation(sv.Bag([opts]))
    manager = sv.SourceManager()
    buffers = [manager.assignText(text) for text in texts]
    trees = [sv.syntax.SyntaxTree.fromBuffer(buf, manager) for buf in buffers]
    for tree in trees:
        comp.addSyntaxTree(tree)
    if any(d.isError() for d in comp.getAllDiagnostics()):
        raise Unsafe("cannot elaborate digital units")
    bodies = {}
    def collect(node):
        if node.kind.name == "Instance":
            bodies.setdefault(node.definition.name, node.canonicalBody or node.body)
    comp.getRoot().visit(collect)
    result = texts.copy()
    for unit, errors in failures.items():
        buf = buffers[unit].id
        raw = bytearray(texts[unit].encode())
        edits, cells, groups = {}, [], defaultdict(list)
        for name, point, reason in errors:
            if name not in bodies or name.startswith("SIW_"):
                raise Unsafe("unknown module")
            found = []
            for w in bodies[name]:
                if w.kind.name not in ("ProceduralBlock", "ContinuousAssign") or not w.syntax:
                    continue
                node = w.syntax.parent if w.kind.name == "ContinuousAssign" else w.syntax
                if node.parent.kind.name != "ModuleDeclaration" or node.parent.header.parameters:
                    continue
                a, b = span(node, buf, raw)
                if a <= point < b:
                    found.append(w)
            if len(found) != 1:
                raise Unsafe("ambiguous process")
            groups[found[0]].append((point, reason))
        for w, hits in groups.items():
            scope = w.hierarchicalPath
            node = w.syntax.parent if w.kind.name == "ContinuousAssign" else w.syntax
            module = node.parent
            if any(m.kind.name == "ParameterDeclarationStatement" for m in module.members):
                raise Unsafe("specialized body")
            a, b = span(node, buf, raw)
            end = module.endmodule.location.offset
            if w.kind.name == "ContinuousAssign" and len(node.assignments) != 1:
                raise Unsafe("shared assign")
            inputs, outputs = {}, {}
            signals(w, scope, inputs, outputs)
            reason = " / ".join(sorted({reason for _, reason in hits}))
            base = f"{module.header.name.valueText}_at_{a}"
            rhs = []
            def assignment(n):
                if n.kind.name == "Assignment" and n.syntax and n.left.kind.name == "NamedValue":
                    lo, hi = span(n.syntax.right, buf, raw)
                    if all(lo <= point < hi for point, _ in hits):
                        rhs.append((n, lo, hi))
            w.visit(assignment)
            # Preserve the FF and its control cone when only its data is unknown.
            if (len(rhs) == 1 and w.kind.name == "ProceduralBlock"
                    and w.procedureKind.name in ("Always", "AlwaysFF")
                    and rhs[0][0].isNonBlocking and not rhs[0][0].timingControl):
                n, lo, hi = rhs[0]
                reads, writes = {}, {}
                signals(n.right, scope, reads, writes)
                wire = "SIW_data_" + base
                if writes or wire.encode() in raw:
                    raise Unsafe("unsafe RHS substitution")
                target = n.left.symbol
                decl = f" wire [{target.type.bitWidth-1}:0] {wire}; ".encode()
                inst = boundary(base, reads, [target], raw, cells, stopped, warnings, reason, wire)
                edits[lo, hi] = wire.encode()
                edits[a, a] = decl + inst
            else:
                edits[a, b] = b""
                inst = boundary(base, inputs, outputs, raw, cells, stopped, warnings, reason)
                edits[end, end] = edits.get((end, end), b"") + inst
        for (a, b), data in sorted(edits.items(), reverse=True):
            raw[a:b] = data + b"\n" * raw[a:b].count(b"\n")
        result[unit] = raw.decode() + "\n" + "\n".join(cells)
    return result
