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
    names, ranges, eligible = {}, defaultdict(list), {}
    from units import compile_units, bottom_up
    from wiring import _members
    try:
        compilation, _, trees = compile_units(units, top)
    except ValueError:
        return []
    root = compilation.getRoot()
    references = set()
    local_interfaces = set()

    def check(x):
        if x.kind.name == "HierarchicalValue":
            # Only allow direct access through a local interface or port.
            # Paths through other module instances still require whole-design lookup.
            n = x.syntax
            d = x.symbol.declaringDefinition
            if (d and d.definitionKind.name == "Interface" and n
                    and n.kind.name == "ScopedName" and n.left.kind.name == "IdentifierName"):
                base = n.left.getFirstToken().valueText
                while n and n.kind.name not in ("ModuleDeclaration", "InterfaceDeclaration"):
                    n = n.parent
                if n:
                    references.add((n.header.name.valueText, base))
                    return
        if x.kind.name in ("HierarchicalValue", "HierarchicalReference", "DefParam", "BindDirective"):
            raise Unsafe("cross-module reference")

    root.visit(check)
    excluded_types = set(excluded)
    configs, edges = defaultdict(dict), defaultdict(set)
    pending = list(root.topInstances)
    while pending:
        x = pending.pop()
        name = x.definition.name
        values = overrides(x)
        if values is None:
            excluded_types.add(name)
        signature = tuple(values or ())
        bounds, ports = {}, {}
        for p in x.body.portList:
            if p.kind.name == "InterfacePort":
                # Preserve modports, type parameters and the actual connection
                # together. An interface is never a scalar black-box pin.
                local_interfaces.add((name, p.name))
                excluded_types.add(name)
                continue
            if (p.kind.name != "Port" or p.direction.name not in ("In", "Out")
                    or not p.type.isIntegral or p.initializer):
                excluded_types.add(name)
                continue
            ports[p.name] = (p.direction.name == "Out", p.type.bitWidth)
            if p.type.hasFixedRange and p.type.fixedRange.width == p.type.bitWidth:
                r = p.type.fixedRange
                bounds[p.name] = (min(r.left, r.right), int(r.left < r.right))
        group = configs[name].setdefault(signature, ([], bounds, ports))
        if group[1:] != (bounds, ports):
            excluded_types.add(name)
        group[0].append(x.hierarchicalPath)
        for child in _members(x.body):
            if child.kind.name == "Instance":
                if child.isInterface:
                    local_interfaces.add((name, child.name))
                edges[name].add(child.definition.name)
                pending.append(child)
    if not references <= local_interfaces:
        return []
    del root, compilation, x
    # A single parameterized blackbox can silently truncate all instances
    # to the default width. Keep an empty, elaboratable definition instead.
    specialized = {name for name, groups in configs.items() if len(groups) > 1}
    packages = set()
    interfaces = {}
    for i, tree in enumerate(trees):
        nodes = tree.root.members if tree.root.kind.name == "CompilationUnit" else [tree.root]
        for n in nodes:
            if n.kind.name == "InterfaceDeclaration":
                key = n.header.name.valueText
                if key in interfaces or key in names:
                    return []
                interfaces[key] = i
                continue
            if n.kind.name == "PackageDeclaration":
                packages.add(i)
            if n.kind.name != "ModuleDeclaration":
                if n.kind.name not in ("PackageDeclaration", "PackageImportDeclaration", "ImportDeclaration", "EmptyMember",
                                       "TypedefDeclaration", "FunctionDeclaration", "TaskDeclaration",
                                       "ParameterDeclarationStatement", "TimeUnitsDeclaration"):
                    return []
                continue
            name = n.header.name.valueText
            if name in names or name in interfaces or not re.fullmatch(r"[a-zA-Z_]\w*", name, re.ASCII):
                return []
            a, b = n.sourceRange.start.offset, n.sourceRange.end.offset
            names[name] = i
            ranges[i].append((a, b, name))

            def visit(x):
                if not isinstance(x, sv.syntax.SyntaxNode):
                    return
                if x.kind.name in ("BindDirective", "DefParam", "DefParamAssignment"):
                    raise Unsafe("nonlocal binding")

            n.visit(visit)
            if (name == top or name not in configs or name in excluded_types or name.startswith(("SIW_", "siw_region_"))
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
    # Rust exports in reverse manifest order. Plan the actual job graph,
    # including children reached through inseparable groups.
    order = bottom_up({owner: stubs for owner, _, stubs in jobs})
    if not order:
        return []
    by_name = {job[0]: job for job in jobs}
    jobs = [by_name[key] for key in reversed(order)]
    # Preserve unit numbers and line numbers for source mapping. Emit only
    # the needed definitions, without padding removed bodies with spaces.
    del trees
    # Each source can be shared by hundreds of jobs. Count removed lines once.
    sources = [text.encode() for text in units]
    padding = {(i, a): b"\n" * sources[i].count(b"\n", a, b)
               for i, spans in ranges.items() for a, b, _ in spans}
    manifest = []
    # A retry can remove a job or change its rank. Keep each export in
    # the same per-import slot and still compare every input byte.
    path_map = Path("partition-slots.json")
    slots = json.loads(path_map.read_text()) if path_map.is_file() else {}
    variants = [(owner, keep, stubs, sig, paths, bounds, ports)
                for owner, keep, stubs in jobs
                for sig, (paths, bounds, ports) in sorted(configs[owner].items())]
    for owner, keep, stubs, sig, paths, own_bounds, ports in variants:
        identity = json.dumps([owner, sig])
        num = slots.setdefault(identity, len(slots))
        folder = Path(f"part{num}")
        folder.mkdir(exist_ok=True)
        files = []
        unchanged = True
        # File-local declarations cannot affect jobs in unrelated units.
        required = packages | {names[k] for k in keep | stubs if k in names}
        required.update(interfaces[k] for k in keep if k in interfaces)
        for i in sorted(required):
            raw = sources[i]
            buf = bytearray()
            cursor = 0
            for a, b, name in ranges[i]:
                buf.extend(raw[cursor:a])
                if name in stubs:
                    left, right = eligible[name]
                    if name not in specialized:
                        buf.extend(b"(* blackbox *) ")
                    buf.extend(raw[a:left])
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
        manifest.append(dict(slot=num, owner=owner, files=files, overrides=list(sig),
                             paths=sorted(paths), specialized=owner in specialized, ports=ports,
                             standalone=keep == {owner},
                             own_bounds=own_bounds, unchanged=unchanged, stubs=sorted(stubs),
                             bounds={k: next(iter(configs[k].values()))[1]
                                     for k in stubs if k not in specialized}))
    path_map.write_text(json.dumps(slots))
    return manifest


if __name__ == "__main__":
    request = json.loads(Path("partition.json").read_text(encoding="utf8"))
    try:
        jobs = plan(request["top"], [Path(f"unit{i}.sv").read_bytes().decode()
                                    for i in range(request["count"])], request["excluded"])
    except Unsafe:
        jobs = []
    print(json.dumps(jobs))
