"""Plan independent read_slang jobs on the already expanded, verified units."""
from collections import defaultdict
import json
from pathlib import Path
import re
import pyslang as sv
from isolation import body_span, Unsafe


def overrides(instance):
    """Only replay values whose size and signedness survive a -G literal."""
    values = []
    for p in instance.body.parameters:
        if p.isLocalParam:
            continue
        if p.kind.name != "Parameter":
            return None
        if not p.isOverridden:
            continue
        if (not p.type.isIntegral or p.value.hasUnknown()
                or not re.fullmatch(r"[a-zA-Z_]\w*", p.name, re.ASCII)):
            return None
        value = p.value.value
        width = value.bitWidth
        if not 0 < width <= 256:
            return None
        sign = "s" if value.isSigned else ""
        bits = int(value) & ((1 << width) - 1)
        values.append(f"{p.name}={width}'{sign}h{bits:x}")
    return values


def plan(top, units, excluded=()):
    names, edges, ranges, eligible = {}, defaultdict(set), defaultdict(list), {}
    from units import compile_units
    try:
        compilation, _, trees = compile_units(units, top, cache=True)
    except ValueError:
        return []
    root = compilation.getRoot()

    def check(x):
        if x.kind.name in ("HierarchicalValue", "HierarchicalReference", "DefParam", "BindDirective"):
            raise Unsafe("cross-module reference")
        if x.kind.name == "Instance":
            active.add(x.definition.name)
            values = overrides(x)
            # A single type can have equal ports but different internal logic.
            # Keep conflicting specializations under their original caller.
            if values is None or signatures.setdefault(x.definition.name, values) != values:
                excluded_types.add(x.definition.name)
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
    signatures, declared = {}, {}
    root.visit(check)
    del root, compilation
    packages = set()
    for i, tree in enumerate(trees):
        nodes = tree.root.members if tree.root.kind.name == "CompilationUnit" else [tree.root]
        for n in nodes:
            if n.kind.name == "PackageDeclaration":
                packages.add(i)
            if n.kind.name != "ModuleDeclaration":
                if n.kind.name not in ("PackageDeclaration", "PackageImportDeclaration", "ImportDeclaration", "EmptyMember",
                                       "TypedefDeclaration", "FunctionDeclaration", "TaskDeclaration",
                                       "ParameterDeclarationStatement", "TimeUnitsDeclaration"):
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
            if (name == top or name not in active or name in excluded_types or name.startswith(("SIW_", "siw_region_"))
                    or n.attributes or not n.header.ports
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
                if child in eligible:
                    stubs.add(child)
                else:
                    todo.append(child)
        pending.extend(sorted(stubs - done))
        jobs.append((owner, keep, stubs))
    if len(jobs) < 2:
        return []
    # Preserve unit numbers and line numbers for source mapping. Emit only
    # the needed definitions, without padding removed bodies with spaces.
    del trees
    # Each source can be shared by hundreds of jobs. Count removed lines once.
    sources = [text.encode() for text in units]
    padding = {(i, a): b"\n" * sources[i].count(b"\n", a, b)
               for i, spans in ranges.items() for a, b, _ in spans}
    manifest = []
    for num, (owner, keep, stubs) in enumerate(jobs):
        folder = Path(f"part{num}")
        folder.mkdir(exist_ok=True)
        files = []
        unchanged = True
        # File-local declarations cannot affect jobs in unrelated units.
        required = packages | {names[k] for k in keep | stubs if k in names}
        for i in sorted(required):
            raw = sources[i]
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
                    buf.extend(padding[i, a])
                cursor = b
            buf.extend(raw[cursor:])
            if buf.strip():
                path = folder / f"unit{i}.sv"
                if not path.is_file() or path.read_bytes() != buf:
                    if unchanged:
                        # A preceding job may fail before this one runs.
                        (folder / "success.json").unlink(missing_ok=True)
                    unchanged = False
                    path.write_bytes(buf)
                files.append(i)
        manifest.append(dict(owner=owner, files=files, overrides=signatures.get(owner, []),
                             unchanged=unchanged, stubs=sorted(stubs),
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
