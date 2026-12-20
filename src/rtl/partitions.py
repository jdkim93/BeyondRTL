"""Plan independent read_slang jobs on the already expanded, verified units."""
from collections import defaultdict
import json
from pathlib import Path
import re
import pyslang as sv
from isolation import body_span, Unsafe


def plan(top, units, excluded=()):
    names, edges, ranges, eligible = {}, defaultdict(set), defaultdict(list), {}
    options = sv.ast.CompilationOptions()
    options.defaultTimeScale = sv.TimeScale.fromString("1ns/1ps")
    options.topModules = {top}
    compilation = sv.ast.Compilation(sv.Bag([options]))
    compilation.addSyntaxTree(sv.syntax.SyntaxTree.fromText("\n".join(units)))
    root = compilation.getRoot()
    if any(d.isError() for d in compilation.getAllDiagnostics()):
        return []

    def check(x):
        if x.kind.name in ("HierarchicalValue", "HierarchicalReference", "DefParam", "BindDirective"):
            raise Unsafe("cross-module reference")
        if x.kind.name == "Instance":
            active.add(x.definition.name)
            bounds = {}
            for p in x.body.portList:
                if (p.kind.name != "Port" or p.direction.name not in ("In", "Out")
                        or not p.type.isIntegral or p.initializer):
                    excluded_types.add(x.definition.name)
                elif p.type.hasFixedRange and p.type.fixedRange.width == p.type.bitWidth:
                    r = p.type.fixedRange
                    bounds[p.name] = (min(r.left, r.right), int(r.left < r.right))
            if declared.setdefault(x.definition.name, bounds) != bounds:
                excluded_types.add(x.definition.name)

    excluded_types = set(excluded)
    active = set()
    declared = {}
    root.visit(check)
    del root, compilation
    for i, text in enumerate(units):
        tree = sv.syntax.SyntaxTree.fromText(text)
        if any(d.isError() for d in tree.diagnostics):
            return []
        nodes = tree.root.members if tree.root.kind.name == "CompilationUnit" else [tree.root]
        for n in nodes:
            if n.kind.name != "ModuleDeclaration":
                if n.kind.name not in ("PackageDeclaration", "ImportDeclaration", "EmptyMember"):
                    return []
                continue
            name = n.header.name.valueText
            if name in names or not re.fullmatch(r"[a-zA-Z_]\w*", name, re.ASCII):
                return []
            a, b = n.sourceRange.start.offset, n.sourceRange.end.offset
            names[name] = i
            ranges[i].append((a, b, name))

            def visit(x):
                if not isinstance(x, sv.syntax.SyntaxNode):
                    return
                if x.kind.name == "HierarchyInstantiation":
                    edges[name].add(x.type.valueText)
                if x.kind.name in ("BindDirective", "DefParam", "DefParamAssignment"):
                    raise Unsafe("nonlocal binding")

            n.visit(visit)
            # Never re-elaborate parameter overrides as standalone defaults.
            # Keep parameterized descendants inside their original caller.
            if (name == top or name not in active or name in excluded_types or name.startswith(("SIW_", "siw_region_"))
                    or n.header.parameters or n.attributes or not n.header.ports
                    or any(m.kind.name == "ParameterDeclarationStatement" for m in n.members)):
                continue
            try:
                start, stop = body_span(n)
            except Unsafe:
                continue
            if start.offset < stop.offset:
                eligible[name] = (start.offset, stop.offset)
    if top not in names:
        return []
    # Bound process startup costs on designs with thousands of tiny leaves.
    cuts = set(sorted(eligible, key=lambda k: eligible[k][0]-eligible[k][1])[:32])
    jobs, pending, done = [], [top], set()
    while pending:
        owner = pending.pop()
        if owner in done:
            continue
        done.add(owner)
        keep, stubs, todo = set(), set(), [owner]
        while todo:
            key = todo.pop()
            if key in keep:
                continue
            keep.add(key)
            for child in sorted(edges[key]):
                if child == top or child == owner:
                    return []
                if child in cuts:
                    stubs.add(child)
                else:
                    todo.append(child)
        pending.extend(sorted(stubs - done))
        jobs.append((owner, keep, stubs))
    if len(jobs) < 2:
        return []
    # Preserve unit numbers and line numbers for source mapping. Emit only
    # the needed definitions, without padding removed bodies with spaces.
    manifest = []
    for num, (owner, keep, stubs) in enumerate(jobs):
        folder = Path(f"part{num}")
        folder.mkdir(exist_ok=True)
        files = []
        for i, text in enumerate(units):
            raw = text.encode()
            buf = bytearray()
            cursor = 0
            for a, b, name in ranges[i]:
                buf.extend(raw[cursor:a])
                if name in stubs:
                    left, right = eligible[name]
                    buf.extend(b"(* blackbox *) " + raw[a:left])
                    buf.extend(b"\n" * raw.count(b"\n", left, right))
                    buf.extend(raw[right:b])
                elif name in keep:
                    buf.extend(raw[a:b])
                else:
                    buf.extend(b"\n" * raw.count(b"\n", a, b))
                cursor = b
            buf.extend(raw[cursor:])
            if buf.strip():
                (folder / f"unit{i}.sv").write_bytes(buf)
                files.append(i)
        manifest.append(dict(owner=owner, files=files, stubs=sorted(stubs),
                             bounds={k: declared[k] for k in stubs}))
    return manifest


if __name__ == "__main__":
    request = json.loads(Path("partition.json").read_text(encoding="utf8"))
    try:
        jobs = plan(request["top"], [Path(f"unit{i}.sv").read_bytes().decode()
                                    for i in range(request["count"])], request["excluded"])
    except Unsafe:
        jobs = []
    print(json.dumps(jobs))
