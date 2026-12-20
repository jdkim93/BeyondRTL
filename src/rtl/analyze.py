"""Resolve active compilation units with Slang, never execute source text."""
import json
import re
from pathlib import Path
import sys
import pyslang as sv
from boundaries import missing_stubs, DriverConflict
from staging import progress, recovery
from variants import localize, mask_variant, semantic_issues
from isolation import (ModuleFailure, Plan, Retry, check_includes, contains, modules, mask_units,
                       partial_top, reparse, source_bytes)
from analog import DEFAULT_SCALE, partition, needs_partition
from interfaces import shared_interfaces, mask_interfaces


def check(manager, errors):
    if errors:
        raise ValueError(sv.DiagnosticEngine.reportAll(manager, errors))


def definitions(tree):
    root = tree.root
    nodes = root.members if root.kind.name == "CompilationUnit" else [root]
    for node in nodes:
        if node.kind.name in ("ModuleDeclaration", "InterfaceDeclaration", "PackageDeclaration"):
            yield node.kind.name, node.header.name.valueText


def original_path(path):
    return re.sub(r"(?:\.isolated\.siw|\.repair)+$", "", path)


def source_locations(tree, normalized, root, unit, removed=None):
    """Pair syntactic blocks in source order. Ambiguous lines stay unmapped."""
    kinds = {"AlwaysBlock", "AlwaysCombBlock", "AlwaysFFBlock", "AlwaysLatchBlock",
             "ContinuousAssign", "HierarchicalInstance"}

    def blocks(t):
        result = []
        lookup = {getattr(sv.syntax.SyntaxKind, k): result.append for k in kinds}
        if removed and t is tree:
            def skip(n):
                if n in removed.values():
                    return sv.ast.VisitAction.Skip
            lookup[sv.syntax.SyntaxKind.InterfaceDeclaration] = skip
        t.root.visit(lookup_table=lookup)
        return result

    before, after = blocks(tree), blocks(normalized)
    if [x.kind for x in before] != [x.kind for x in after]:
        return {}
    sm = tree.sourceManager
    seen, paths = {}, {}
    for original, expanded in zip(before, after):
        loc = sm.getFullyExpandedLoc(original.sourceRange.start)
        if loc.buffer not in paths:
            path = Path(sm.getFullPath(loc.buffer))
            paths[loc.buffer] = original_path(path.relative_to(root).as_posix()) if path.is_relative_to(root) else None
        path = paths[loc.buffer]
        if path is None:
            continue
        line = normalized.sourceManager.getLineNumber(expanded.sourceRange.start)
        key = f"unit{unit}.sv:{line}"
        value = f"{path}:{sm.getLineNumber(loc)}"
        seen[key] = value if key not in seen else None
    return {k: v for k, v in seen.items() if v}



def keep_timescales(text, scales):
    """Restore effective unit scales discarded with the preprocessor directives."""
    if not scales:
        return text
    tree = sv.syntax.SyntaxTree.fromText(text)
    root = tree.root
    nodes = root.members if root.kind.name == "CompilationUnit" else [root]
    current = DEFAULT_SCALE
    edits = []
    for node in nodes:
        if node.kind.name not in ("ModuleDeclaration", "PackageDeclaration", "InterfaceDeclaration"):
            continue
        scale = scales.get((node.kind.name, node.header.name.valueText), DEFAULT_SCALE)
        if scale != current:
            edits.append((node.sourceRange.start.offset, scale))
            current = scale
    raw = bytearray(text.encode())
    for pos, scale in reversed(edits):
        raw[pos:pos] = f"\n`timescale {scale}\n".encode()
    if current != DEFAULT_SCALE:
        raw.extend(f"\n`timescale {DEFAULT_SCALE}\n".encode())
    return raw.decode()


def lower_supplies(text, warnings):
    if "supply" not in text:
        return text
    tree = sv.syntax.SyntaxTree.fromText(text)
    edits = []

    def visit(n):
        if not isinstance(n, sv.syntax.SyntaxNode) or n.kind.name != "NetDeclaration":
            return
        kind = n.netType.valueText
        if kind not in ("supply0", "supply1"):
            return
        if n.delay or n.strength or n.parent.kind.name != "ModuleDeclaration":
            raise ModuleFailure(n, "Unsupported supply scope, strength or delay")
        token = n.netType
        edits.append((token.location.offset, token.location.offset + len(kind), b"wire"))
        for decl in n.declarators:
            if decl.kind.name == "Comma":
                continue
            if decl.initializer or decl.dimensions:
                raise ModuleFailure(n, "Unsupported supply initializer or dimensions")
            pos = decl.sourceRange.end.offset
            edits.append((pos, pos, f" = '{kind[-1]}".encode()))
            warnings.add(f"Fixed {kind}: {n.parent.header.name.valueText}.{decl.name.valueText}")
    tree.root.visit(visit)
    raw = bytearray(text.encode())
    for a, b, data in sorted(edits, reverse=True):
        raw[a:b] = data
    return raw.decode()


def split_net(d, raw, buf, edits, cells, stopped, warnings, module):
    """Keep each actual producer. Cut only the intervals with several producers."""
    import re
    from boundaries import identifier, port, stub
    signal = d.signal
    bounds = signal.type.fixedRange
    if bounds.width != signal.type.bitWidth:
        raise d
    base = identifier(signal.name)
    prefix = "SIW_failed_" + identifier(module) + "_" + base
    if prefix.encode() in raw:
        raise d
    sources, cuts = [], set()
    for i, driver in enumerate(d.drivers):
        loc = driver.sourceRange
        a, b = loc.start.offset, loc.end.offset
        kind = driver.containingSymbol.kind.name
        if (kind not in ("ContinuousAssign", "Instance") or
                (kind == "Instance" and not driver.isUnidirectionalPort) or
                loc.start.buffer != buf or loc.end.buffer != buf or (a, b) in edits):
            raise d
        lo, hi = driver.bounds
        hi += 1
        if not 0 <= lo < hi <= bounds.width:
            raise d
        # A generated, implicit, dynamic or compound lvalue cannot be
        # redirected by replacing a single literal source span.
        target = raw[a:b].decode()
        if not re.fullmatch(re.escape(base) + r"(?:\s*\[\s*\d+\s*(?::\s*\d+\s*)?\])?", target):
            raise d
        wire = f"{prefix}_driver{i}"
        edits[a,b] = wire.encode()
        sources.append((lo, hi, wire))
        cuts.update((lo, hi))
    body = []
    wires = [f"wire [{hi-lo-1}:0] {w};" for lo, hi, w in sources]
    cuts = sorted(cuts)
    def index(n):
        return bounds.right + (n if bounds.isDescending else -n)
    for lo, hi in zip(cuts, cuts[1:]):
        args = [f"{w}[{hi-a-1}:{lo-a}]" for a,b,w in sources if a <= lo and hi <= b]
        if not args:
            continue
        dst = base if bounds.width == 1 else f"{base}[{index(hi-1)}:{index(lo)}]"
        if len(args) == 1:
            body.append(f"assign {dst} = {args[0]};")
            continue
        ty = f"{prefix}_bits{hi-1}_{lo}"
        ports = [port("input", f"D{i}", hi-lo) for i in range(len(args))]
        cells.append(stub(ty, ports + [port("output", "Y", hi-lo)]))
        body.append(f"{ty} {ty}_cut({', '.join(args + [dst])});")
        stopped.add(ty)
        warnings.add(f"Black box {ty}: {d.code}. Internal Trace disabled")
    return " ".join(wires), " ".join(body)


def isolate_writers(tree, main, file, selected, conflicts, settings, warnings, stopped, failed, shared):
    from recovery import components, cut_text, isolate_group, Unsafe
    sm = tree.sourceManager
    cells, edits, owners = [], {}, {}
    for d in conflicts:
        pos = sm.getFullyExpandedLoc(d.location)
        matches = [n for n in modules(tree) if contains(sm, n.sourceRange.start, n.endmodule.location, pos)]
        if len(matches) != 1:
            raise d
        owners.setdefault(matches[0], []).append(d)
    for module, issues in owners.items():
        buf = module.endmodule.location.buffer
        raw = source_bytes(sm, buf)
        name = module.header.name.valueText
        local, boxes, notes, blocked = {}, [], set(), stopped.copy()
        try:
            # A source edit applies to every specialization of the definition.
            if name != selected and name in shared and (module.header.parameters or
                    any(m.kind.name == "ParameterDeclarationStatement" for m in module.members)):
                raise Unsafe("parameterized child")
            unique = {}
            for d in issues:
                if not d.signal.type.isIntegral:
                    raise d
                unique.setdefault(d.signal.name, d)
            procedures = []
            for d in unique.values():
                if all(x.containingSymbol.kind.name in ("ContinuousAssign", "Instance") for x in d.drivers):
                    if name == selected and d.signal.hierarchicalPath != selected + "." + d.signal.name:
                        raise d
                    wires, logic = split_net(d, raw, buf, local, boxes, blocked, notes, name)
                    for pos, text in [(module.header.sourceRange.end, wires), (module.endmodule.location, logic)]:
                        if pos.buffer != buf:
                            raise d
                        key = (pos.offset, pos.offset)
                        local[key] = local.get(key, b"") + (" " + text + " ").encode()
                else:
                    procedures.append(d)
            for group, writers in components(procedures):
                isolate_group(group, writers, module, buf, raw, local, boxes, blocked, notes)
            for (a, b), replacement in local.items():
                edits.setdefault(buf, {})[a, b] = replacement + cut_text(raw[a:b])
            check_includes(tree, buf, edits[buf])
        except ValueError as error:
            reason = issues[0].code
            if isinstance(error, Unsafe):
                reason += f". Isolation escalated: {error}"
            failed.setdefault(name, reason)
            continue
        cells.extend(boxes)
        warnings.update(notes)
        stopped.update(blocked)
    if failed:
        return tree
    repaired, _ = reparse(tree, main, file, settings, edits, ".isolated.siw",
                          extra="\n" + "\n".join(cells),
                          changed={m.header.name.valueText for m in owners})
    check(sm, [d for d in repaired.diagnostics if d.isError()])
    return repaired


def blocked_top(root, name, conflict, warnings, stopped, port_types):
    """Last resort: preserve the verified external interface, with no internal paths."""
    from boundaries import identifier, port, stub
    tops = list(root.topInstances)
    if len(tops) != 1 or tops[0].definition.name != name:
        raise conflict
    ports, args = [], []
    directions = {"In": "input", "Out": "output", "InOut": "inout"}
    real = {}
    for p in tops[0].body.portList:
        if (p.kind.name != "Port" or p.direction.name not in directions or
                not p.name or p.name in args):
            raise conflict
        width = p.type.bitWidth
        if p.type.isFloating and p.direction.name in ("In", "Out"):
            # Same indivisible token representation as real_ports.interface.
            real[p.name] = p.type.canonicalType.floatKind.name.lower()
            width = 1
        elif (p.type.isUnpackedArray and p.type.arrayElementType.isFloating
              and p.type.isFixedSize and p.type.fixedRange.width <= 4096
              and p.direction.name in ("In", "Out")):
            bounds = p.type.fixedRange
            real[p.name] = {"element": p.type.arrayElementType.canonicalType.floatKind.name.lower()}
            args.append(identifier(p.name))
            ports.append(f"{directions[p.direction.name]} wire [{bounds.left}:{bounds.right}] {p.name}")
            continue
        elif not p.type.isIntegral:
            raise conflict
        ports.append(port(directions[p.direction.name], p.name, width))
        args.append(identifier(p.name))
    ty = "SIW_failed_top_" + identifier(name)
    if real and port_types is not None:
        port_types[name] = port_types[ty] = real
    instance = "blocked_top"
    while instance in args:
        instance += "_"
    stopped.add(ty)
    reasons = (" / ".join(d.code for d in conflict.all) if isinstance(conflict, DriverConflict) else str(conflict))
    warnings.add(f"Black box {ty}: entire top {name} isolated. {reasons}. Internal Trace disabled")
    return [stub(ty, ports), f"module {name}({', '.join(ports)}); "
            f"{ty} {instance}({', '.join(args)}); endmodule"]


class Dependencies:
    """Original syntax and ordered discovery batches for one top and define set."""
    def __init__(self):
        self.manager = sv.SourceManager()
        self.active = {}
        self.candidates = {}
        self.batches = []
        self.direct = {}
        self.layer_starts = set()
        self.cuts = {}
        self.passes = 0

    def parse(self, file, settings):
        source = self.manager.readSource(file)
        return sv.syntax.SyntaxTree.fromBuffer(source, self.manager, settings), source.id

    def expand(self, requested, active, sources, plan, trees):
        # Only unconditional, direct instantiations inside the requested
        # declaration. Leave generate, ambiguity and imports to Slang.
        # The selected file is not in the library index. Its own declarations
        # must always win over a dormant duplicate in the search directories.
        known = {key for tree in trees for _, key in definitions(tree)}
        level, visited = set(requested), set()
        while level:
            children = set()
            for name in level:
                if name not in plan.level and len(plan.index.get(name, ())) == 1:
                    children.update(self.direct.get(name, ()))
            visited.update(level)
            level = children - visited - plan.level.keys() - known
            added = []
            for child in sorted(level):
                choices = plan.index.get(child, ())
                if len(choices) == 1:
                    file = next(iter(choices))
                    if file not in active:
                        active.add(file)
                        sources.append(file)
                        added.append(file)
            if added:
                self.layer_starts.add(added[0])

    def resume(self, top, plan):
        cuts = {n: level for n, level in plan.level.items() if n not in plan.escalated}
        changed = {n for n in self.cuts.keys() | cuts.keys() if self.cuts.get(n) != cuts.get(n)}
        self.cuts = cuts
        # A cut can invalidate children, never the earlier batch that requested
        # its definition. Recompute the suffix instead of retaining stale leaves.
        sources = []
        for i, (batch, names) in enumerate(self.batches):
            sources.extend(batch)
            if changed.intersection(names):
                del self.batches[i+1:]
                break
        return sources or [top]


def resolve(files, top, name, locations=None, port_types=None, defines=(), includes=(),
            holes=None, stopped=None, plan=None, deps=None):
    plan = plan or Plan(name)
    deps = deps or Dependencies()
    while True:
        loc, types, slots, disabled = {}, {}, [], set()
        try:
            result = resolve_pass(files, top, name, loc, types, defines, includes,
                                  slots, disabled, deps, plan)
        except Retry:
            continue
        except ValueError as exc:
            if isinstance(exc, ModuleFailure) and exc.owner and exc.owner not in plan.level:
                plan.level[exc.owner] = 1
                plan.record(exc.owner, str(exc))
                continue
            if not name or not plan.settings:
                raise
            if name not in plan.level:
                plan.level[name] = 1
                plan.record(name, str(exc)[:400])
                continue
            disabled, types, slots, loc = set(), {}, [], {}
            reason = plan.record(name, str(exc)[:400])
            result = partial_top(top, name, ValueError(reason), disabled, plan.settings, types)
        if locations is not None:
            locations.update(loc)
        if port_types is not None:
            port_types.update(types)
        if holes is not None:
            holes.extend(slots)
        if stopped is not None:
            stopped.update(disabled)
        return result


def resolve_pass(files, top, name, locations, port_types, defines, includes,
                 holes, stopped, deps, plan):
    headers = sorted({str(f.parent) for f in files if f.suffix.lower() in (".vh", ".svh", ".v", ".sv")})
    pre = sv.parsing.PreprocessorOptions()
    pre.additionalIncludePaths = list(dict.fromkeys([*includes, *headers]))
    pre.predefines = list(defines)
    options = sv.ast.CompilationOptions()
    options.defaultTimeScale = sv.TimeScale.fromString(DEFAULT_SCALE)
    if stopped is None:
        stopped = set()
    if name:
        options.topModules = {name}
    settings = plan.settings = sv.Bag([pre, options])
    warnings = set()
    plan.report(warnings, stopped)
    inactive_errors = plan.inactive
    sources = deps.resume(top, plan)
    if deps.passes:
        recovery(next(reversed(plan.notes.values()), "Rechecking hierarchy"))
    index = plan.index
    manager = deps.manager
    trees = []
    buffers = []
    active = set(sources)
    while True:
        deps.passes += 1
        batch = sources[len(trees):]
        new_batch = bool(trees) or not deps.batches
        label = "Loading dependencies" if name else "Reading top declarations"
        detail = f"Dependency pass {deps.passes} · Active files: {len(sources)}" if name else ""
        progress(label, 0, len(batch), detail)
        for i, file in enumerate(batch, 1):
            if file not in deps.active:
                deps.active[file] = deps.candidates.pop(file, None) or deps.parse(file, settings)
            tree, buf = plan.patched.get(file, deps.active[file])
            plan.base_buffers[file] = buf
            if new_batch:
                if i == 1 or file in deps.layer_starts:
                    deps.batches.append(([], set()))
                deps.batches[-1][0].append(file)
                deps.batches[-1][1].update(key for _, key in definitions(tree))
            if not name:
                choices = sorted(n.header.name.valueText for n in modules(tree)
                                 if not (n.endmodule.isMissing and n.header.semi.isMissing) and n.header.name.valueText)
                if not choices:
                    check(manager, [d for d in tree.diagnostics if d.isError()])
                    raise ValueError(f"No module declared in {top}")
                return choices, [], []
            tree, buf = plan.render(tree, buf, file, settings)
            trees.append(tree)
            buffers.append(buf)
            progress(label, i, len(batch), detail)
        choices = sorted(n for k, n in definitions(trees[0]) if k == "ModuleDeclaration")
        if not choices:
            raise ValueError(f"No module declared in {top}")
        syntax_errors = [d for tree in trees for d in tree.diagnostics if d.isError()]
        if syntax_errors:
            plan.diagnostics(trees, sources, syntax_errors)
            check(manager, syntax_errors)
        comp = sv.ast.Compilation(settings)
        for tree in trees:
            comp.addSyntaxTree(tree)
        progress("Checking hierarchy", 0, 1, detail)
        errors = [d for d in comp.getAllDiagnostics() if d.isError()]
        packages = {str(d.args[0]) for d in errors if str(d.code) in
                    ("DiagCode(UnknownPackage)", "DiagCode(UnknownClassOrPackage)")}
        missing = packages | {str(d.args[0]) for d in errors if str(d.code) in
                              ("DiagCode(UnknownModule)", "DiagCode(UnknownInterface)")}
        if missing and index is None:
            index = plan.index = {}
            candidates = [f for f in files if f.suffix.lower() in (".sv", ".v") and f != top]
            progress("Indexing sources", 0, len(candidates), detail)
            for i, f in enumerate(candidates, 1):
                candidate, candidate_buf = deps.parse(f, settings)
                # Bound speculative retention for large inactive libraries.
                if len(deps.candidates) < 256:
                    deps.candidates[f] = candidate, candidate_buf
                for d in candidate.diagnostics:
                    if d.isError():
                        loc = manager.getFullyExpandedLoc(d.location)
                        path = manager.getFullPath(loc.buffer) if manager.isIncludedFileLoc(loc) else f
                        inactive_errors[f] = f"Skipped inactive RTL {path}:{manager.getLineNumber(loc)} {d.code}"
                        break
                for _, key in definitions(candidate):
                    if key in missing:
                        deps.candidates[f] = candidate, candidate_buf
                    index.setdefault(key, set()).add(f)
                for node in modules(candidate):
                    deps.direct[node.header.name.valueText] = {
                        m.type.valueText for m in node.members if m.kind.name == "HierarchyInstantiation"}
                del candidate, candidate_buf
                progress("Indexing sources", i, len(candidates), detail)
        before = len(sources)
        ambiguous = []
        for key in sorted(missing):
            candidates = index.get(key, set())
            if len(candidates) > 1:
                if key in packages:
                    raise ValueError(f"Ambiguous package {key}")
                reason = f"Ambiguous module {key}: {', '.join(sorted(map(str, candidates)))}"
                if key not in plan.level:
                    ambiguous.append((key, 2, reason))
                continue
            for f in candidates:
                if f not in active:
                    active.add(f)
                    sources.append(f)
        if ambiguous:
            plan.advance(ambiguous)
        if len(sources) == before:
            break
        deps.layer_starts.clear()
        deps.expand(missing, active, sources, plan, trees)
        # Keep the parsed units, not the obsolete elaborated hierarchy.
        del errors, comp
    progress("Checking hierarchy", 1, 1, f"{deps.passes} passes · {len(trees)} active files")
    redundant = shared_interfaces(trees, comp)
    failures = [d for d in errors if str(d.code) != "DiagCode(UnknownModule)"]
    if failures:
        plan.remember(comp.getRoot())
        localize(plan, comp.getRoot(), trees, sources, buffers, semantic_issues(failures, manager))
        plan.diagnostics(trees, sources, failures)
        check(manager, failures)
    if name in plan.level:
        fallback = blocked_top(comp.getRoot(), name, ValueError(plan.notes[name]),
                               warnings, stopped, port_types)
        return choices, fallback, sorted(warnings)
    skipped = [v for f,v in inactive_errors.items() if f not in active]
    warnings.update(skipped)
    progress("Slang analysis", 0, 1, f"Hierarchy resolved · {len(trees)} files · Passes: {deps.passes}")
    analysis = sv.analysis.AnalysisManager()
    analysis.analyze(comp)
    progress("Slang analysis", 1, 1)
    progress("Checking cell boundaries", 0, 1)
    merges = {}
    # Batch independent cuts before rechecking the remaining hierarchy.
    # Rebuild the semantic model so removed drivers cannot affect pin inference.
    pending, disabled, slots = set(), set(), []
    try:
        stubs = missing_stubs(comp.getRoot(), pending, analysis, merges, slots, disabled)
    except DriverConflict as conflict:
        del analysis
        progress("Isolating driver conflicts", 0, 1)
        def writer_location(loc):
            loc = manager.getFullyExpandedLoc(loc)
            path = Path(manager.getFullPath(loc.buffer)).resolve()
            try:
                source = path.relative_to(top.parent.resolve()).as_posix()
            except ValueError:
                source = path.name
            return f"{original_path(source)}:{manager.getLineNumber(loc)}"

        for d in conflict.all:
            lines = [writer_location(loc) for loc in d.locations]
            d.code += " at " + ", ".join(sorted(set(lines)))
        plan.remember(comp.getRoot())
        localize(plan, comp.getRoot(), trees, sources, buffers,
                 ((d.signal.parentScope.containingInstance.parentInstance, d.code, d.locations)
                  for d in conflict.all if d.signal.parentScope.containingInstance))
        original = comp
        prior = warnings.copy()
        previous = stopped.copy()
        try:
            from collections import Counter
            shared = {ty for ty, count in Counter(plan.paths.values()).items() if count > 1}
            remaining = list(conflict.all)
            failed = {}
            for i, (tree, file, buf) in enumerate(zip(trees, sources, buffers)):
                owned = {buf} | {x.buffer.id for x in tree.getIncludeDirectives() if x.buffer}
                own = [d for d in remaining if manager.getFullyExpandedLoc(d.location).buffer in owned]
                if own:
                    trees[i] = isolate_writers(tree, buf, file, name, own, settings, warnings, stopped, failed, shared)
                    remaining = [d for d in remaining if d not in own]
            if remaining:
                raise remaining[0]
            if failed:
                # Cut independent leaves together. A parent conflict can vanish
                # after its child is isolated, so defer affected ancestors.
                parents = set()
                for path, ty in plan.paths.items():
                    if ty in failed:
                        while "." in path:
                            path = path.rsplit(".", 1)[0]
                            parents.add(plan.paths.get(path))
                leaves = failed.keys() - parents - {name}
                if leaves:
                    plan.advance([(ty, plan.level.get(ty, 0) + 1, failed[ty]) for ty in sorted(leaves)])
                raise ValueError("Top-level writer cannot be isolated")
            progress("Verifying repaired hierarchy", 0, 1)
            comp = sv.ast.Compilation(settings)
            for tree in trees:
                comp.addSyntaxTree(tree)
            errors = [d for d in comp.getAllDiagnostics() if d.isError()]
            check(manager, [d for d in errors if str(d.code) != "DiagCode(UnknownModule)"])
            missing = {str(d.args[0]) for d in errors}
            analysis = sv.analysis.AnalysisManager()
            analysis.analyze(comp)
            merges, pending, disabled, slots = {}, set(), set(), []
            stubs = missing_stubs(comp.getRoot(), pending, analysis, merges, slots, disabled)
        except ValueError as exc:
            if isinstance(exc, DriverConflict):
                scope = exc.signal.hierarchicalPath.rsplit(".", 1)[0]
                owner = plan.paths.get(scope, name)
                if owner != name:
                    plan.escalate(owner, exc.code)
            # Do not retain partial repairs when a source span cannot be split.
            fallback = blocked_top(original.getRoot(), name, conflict, prior, previous, port_types)
            stopped.clear()
            stopped.update(previous)
            return choices, fallback, sorted(prior)
        del original
    except ValueError as exc:
        plan.remember(comp.getRoot())
        plan.failure(exc)
    del analysis
    for ty, level in plan.level.items():
        if level == 2 and any(msg.startswith(f"Black box {ty}:") and
                              ("wildcard pins" in msg or "mixed positional" in msg)
                              for msg in pending):
            plan.escalate(ty, f"Cannot enumerate pins for {ty}")
    warnings.update(pending)
    stopped.update(disabled)
    if holes is not None:
        holes.extend(slots)
    if missing - {s.split("module ")[1].split("(")[0].split()[0] for s in stubs}:
        check(manager, errors)
    texts = []
    # A separately compiled package must precede the consumer in the
    # Yosys file list. Dependency discovery starts at the consumer.
    libraries = [t for t in trees if any(k == "PackageDeclaration" for k, _ in definitions(t))]
    trees = list(reversed(libraries)) + [t for t in trees if t not in libraries]
    scales = {(s.syntax.kind.name, s.name): str(s.timeScale).replace(" ", "")
              for s in [*comp.getDefinitions(), *comp.getPackages()]
              if s.syntax and s.timeScale and s.timeScale != options.defaultTimeScale}
    for i,tree in enumerate(trees):
        progress("Expanding compilation units",i,len(trees))
        printer = sv.syntax.SyntaxPrinter()
        printer.setExpandIncludes(True)
        printer.setExpandMacros(True)
        printer.setIncludeDirectives(False)
        printer.setIncludeSkipped(False)
        printer.print(tree.root)
        expanded = mask_interfaces(printer.str(), redundant.get(id(tree)))
        texts.append(lower_supplies(keep_timescales(expanded, scales), warnings))
    del expanded
    progress("Expanding compilation units", len(trees), len(trees))
    temporal = set()
    normalized = []
    for i, text in enumerate(texts):
        progress("Checking simulation constructs", i, len(texts))
        tree = sv.syntax.SyntaxTree.fromText(text)
        cleaned = clean_simulation(text, warnings, temporal=temporal, tree=tree)
        normalized.append(tree if cleaned == text else None)
        texts[i] = cleaned
    texts.extend(stubs)
    mixed = bool(merges or temporal or any(map(needs_partition, texts)))
    if mixed:
        normalized.clear()
        plan.remember(comp.getRoot())
    del comp, errors, tree, printer
    progress("Separating analog and digital logic", 0, 1)
    try:
        prepared = partition(texts, name, warnings, port_types, merges, temporal) if mixed else texts
    except ValueError as exc:
        plan.failure(exc)
    # Only the remaining digital assignments may discard simulation delays.
    digital = []
    for i, text in enumerate(prepared):
        progress("Preparing digital logic", i, len(prepared))
        tree = normalized[i] if prepared is texts and i < len(normalized) else None
        digital.append(clean_simulation(text, warnings, final=True, tree=tree)
                       if "#" in text or "initial" in text else text)
    if locations is not None and prepared is texts:
        for i, tree in enumerate(trees):
            progress("Mapping source locations", i, len(trees))
            expanded = (normalized[i] if normalized else None) or sv.syntax.SyntaxTree.fromText(texts[i])
            locations.update(source_locations(tree, expanded, top.parent, i, redundant.get(id(tree))))
    return choices, digital, sorted(warnings)



def clean_simulation(text, warnings, final=False, temporal=None, tree=None):
    tree = tree or sv.syntax.SyntaxTree.fromText(text)
    edits = []

    allowed = {"$display", "$monitor", "$shm_open", "$shm_probe", "$dumpfile", "$dumpvars"}
    safe = set("InitialBlock SequentialBlockStatement ExpressionStatement InvocationExpression SystemName ArgumentList OrderedArgument SimplePropertyExpr SimpleSequenceExpr StringLiteralExpression IdentifierName IntegerLiteralExpression".split())

    def remove(node):
        span = node.sourceRange
        edits.append((span.start.offset, span.end.offset))
        return sv.ast.VisitAction.Skip

    def visit(node):
        if not isinstance(node, sv.syntax.SyntaxNode):
            return
        kind = node.kind.name
        if temporal is not None and (kind in ("DelayControl", "Delay3", "WaitStatement", "ForeverStatement",
                                             "TimingControlExpression") or
                (kind == "TimingControlStatement" and node.parent.kind.name not in
                 ("AlwaysBlock", "AlwaysFFBlock", "AlwaysLatchBlock", "AlwaysCombBlock"))):
            owner = node.parent
            while owner and owner.kind.name != "ModuleDeclaration":
                owner = owner.parent
            if owner:
                temporal.add(owner.header.name.valueText)
        if (final and kind == "DelayControl" and node.parent.kind.name == "TimingControlExpression"
                and node.parent.parent.kind.name == "NonblockingAssignmentExpression"):
            warnings.add("Nonblocking assignment delays omitted for connectivity")
            return remove(node)
        # A standalone observer may share a process with real logic. Preserve
        # its semicolon (if/else bodies) and never discard argument side effects.
        if not final and kind == "InvocationExpression" and node.parent.kind.name == "ExpressionStatement":
            task = str(node).strip().split("(")[0]
            if task in allowed and node.parent.expr == node:
                args = []
                node.visit(lambda n: args.append(n) if isinstance(n, sv.syntax.SyntaxNode) else None)
                if (all(n.kind.name in safe for n in args)
                        and sum(n.kind.name == "InvocationExpression" for n in args) == 1):
                    warnings.add(f"Simulation observer {task} omitted for connectivity at line "
                                 f"{tree.sourceManager.getLineNumber(node.sourceRange.start)}")
                    return remove(node)
        if kind not in ("InitialBlock", "ConcurrentAssertionMember"):
            return
        nodes = []
        node.visit(lambda n: nodes.append(n) if isinstance(n, sv.syntax.SyntaxNode) else None)
        calls = [n for n in nodes if n.kind.name == "InvocationExpression"]
        if kind == "ConcurrentAssertionMember":
            if calls or any(n.kind.name == "ActionBlock" and str(n).strip() != ";" for n in nodes):
                raise ModuleFailure(node, "Review assertion with actions before import")
            return remove(node)
        # read_slang rejects nonblocking initializers. For a straight-line
        # literal-only block no RHS can observe an earlier write. Keep offsets.
        if final and all(n.kind.name in {
                "InitialBlock", "SequentialBlockStatement", "ExpressionStatement",
                "NonblockingAssignmentExpression", "IdentifierName", "IntegerLiteralExpression",
                "IntegerVectorExpression", "UnbasedUnsizedLiteralExpression"} for n in nodes):
            assigns = [n for n in nodes if n.kind.name == "NonblockingAssignmentExpression"]
            if assigns and all(n.left.kind.name == "IdentifierName" and n.right.kind.name in
                               ("IntegerLiteralExpression", "IntegerVectorExpression",
                                "UnbasedUnsizedLiteralExpression") for n in assigns):
                for n in assigns:
                    offset = n.operatorToken.location.offset
                    edits.append((offset, offset + 1))
                warnings.add("Constant initial assignments normalized for connectivity")
        if final and any("Delay" in n.kind.name for n in nodes):
            raise ModuleFailure(node, "Review delayed initial block before import")
        if calls and all(n.kind.name in safe for n in nodes) and all(
                str(n).strip().split("(")[0] in allowed for n in calls):
            return remove(node)
        if final and calls:
            raise ModuleFailure(node, "Review initial block with mixed actions before import")

    kinds = ["InitialBlock", "ConcurrentAssertionMember", "DelayControl"]
    if not final:
        kinds.append("InvocationExpression")
    if temporal is not None:
        kinds.extend(["Delay3", "WaitStatement", "ForeverStatement", "TimingControlExpression",
                      "TimingControlStatement"])
    tree.root.visit(lookup_table={getattr(sv.syntax.SyntaxKind, k): visit for k in kinds})
    if not edits:
        return text
    raw = bytearray(text.encode("utf8"))
    for start, end in edits:
        for i in range(start, end):
            if raw[i] not in (10, 13):
                raw[i] = 32
    return raw.decode("utf8")


def isolate_synthesis_error(texts, selected, report, locations, stopped, warnings, aliases=None):
    """Prefer a verified local cut, then fall back to an unambiguous child body."""
    import re
    from recovery import synthesis_cuts
    damaged, failures = {}, {}
    precise = True
    for message in report.splitlines():
        match = re.search(r"unit([0-9]+)\.sv:([0-9]+)(?::([0-9]+))?:\s*error:\s*(.*)", message, re.I)
        if match:
            unit, line, column, reason = match.groups()
        elif "Feature unimplemented" in report and (dump := re.search(
                r"Source line unit([0-9]+)\.sv:([0-9]+):([0-9]+):", message)):
            unit, line, column = dump.groups()
            reason = "Unsupported Yosys expression"
        else:
            continue
        name = f"unit{unit}.sv"
        tree = sv.syntax.SyntaxTree.fromFile(name)
        sm = tree.sourceManager
        nodes = tree.root.members if tree.root.kind.name == "CompilationUnit" else [tree.root]
        owners = [n for n in nodes if n.kind.name == "ModuleDeclaration" and
                  sm.getLineNumber(n.header.sourceRange.end) <= int(line) <= sm.getLineNumber(n.endmodule.location)]
        if not owners and not any(n.kind.name == "ModuleDeclaration" and
                                  sm.getLineNumber(n.sourceRange.start) <= int(line) <=
                                  sm.getLineNumber(n.sourceRange.end) for n in nodes):
            where = locations.get(f"{name}:{line}", f"{name}:{line}")
            raise RuntimeError(f"Compilation unit error at {where}: {reason}")
        if len(owners) != 1:
            raise ValueError("Cannot locate a unique failing body")
        ty = owners[0].header.name.valueText
        where = locations.get(f"{name}:{line}", f"{name}:{line}")
        damaged.setdefault(ty, set()).add(f"{where} {reason}")
        index = int(unit)
        if index >= len(texts) or Path(name).read_bytes() != texts[index].encode():
            precise = False
            continue
        lines = texts[index].encode().splitlines(keepends=True)
        row = int(line) - 1
        if 0 <= row < len(lines) and not column:
            # A line-only diagnostic is usable only with an unambiguous token.
            token = re.search(r"'(\$\w+)'", reason)
            if token and lines[row].count(token[1].encode()) == 1:
                column = lines[row].index(token[1].encode()) + 1
            elif lines[row].count(b";") <= 1:
                column = len(lines[row]) - len(lines[row].lstrip()) + 1
        if not column or not 0 <= row < len(lines) or not 1 <= int(column) <= len(lines[row]):
            precise = False
            continue
        offset = sum(map(len, lines[:row])) + int(column) - 1
        failures.setdefault(index, []).append((ty, offset, f"{where} {reason}"))
    if not damaged:
        raise ValueError("No verified source location")
    if precise:
        blocked, notes = stopped.copy(), set()
        try:
            texts[:] = synthesis_cuts(texts, selected, failures, blocked, notes)
        except ValueError:
            pass
        else:
            stopped.update(blocked)
            warnings.update(notes)
            return
    if precise and aliases is not None and len(damaged) == 1:
        try:
            refined = mask_variant(texts, selected, list(damaged), report, failures)
        except ValueError:
            refined = None
        if refined:
            texts[:], trial = refined
            trial.report(warnings, stopped)
            aliases.update({key: value[0] for key, value in trial.aliases.items()})
            return
    if selected in damaged or any(ty.startswith("SIW_") or ty in stopped for ty in damaged):
        raise ValueError("Error is outside an isolatable child")
    texts[:] = mask_units(texts, damaged)
    for ty, reasons in damaged.items():
        stopped.add(ty)
        warnings.add(f"Black box {ty}: {'; '.join(sorted(reasons))}. Internal Trace disabled")


def main():
    request = json.loads(Path("request.json").read_text(encoding="utf8"))
    from staging import stage
    from annotations import collect
    from regions import prepare
    import wiring
    import os
    top, files, includes, _ = stage(request)
    name = sys.argv[1] if len(sys.argv) > 1 else None
    plan = Plan(name)
    deps = Dependencies()
    retry, snapshot = Path("retry.json"), Path("repaired.json")
    action = json.loads(retry.read_text(encoding="utf8")) if name and retry.exists() else None
    if action:
        recovery(action["error"], action["attempt"])
    prefix = os.path.join(str(top.parent), "")
    while True:
        locations, port_types, holes, stopped = {}, {}, [], set()
        aliases = {}
        if action and snapshot.is_file():
            progress("Restoring analyzed RTL", 0, 1)
            # Reuse the last successful pre-region units so subsequent Yosys
            # positions refer to exactly the same code, including prior cuts.
            state = json.loads(snapshot.read_text(encoding="utf8"))
            texts, choices, locations = state["texts"], state["choices"], state["locations"]
            holes, port_types = state["holes"], state["port_types"]
            stopped, warnings = set(state["stopped"]), set(state["warnings"])
            aliases = state.get("aliases", {})
            del state
        else:
            choices, texts, notes = resolve(
                files, top, name, locations, port_types, request.get("defines", []),
                [str(path) for path in includes], holes, stopped,
                plan, deps)
            warnings = {message.replace(prefix, "") for message in notes}
            aliases = {alias: ty for alias, (ty, _, _) in plan.aliases.items()}
        if action:
            reason = action["error"][:400]
            try:
                if action["top"]:
                    raise ValueError("last resort")
                if action["mask"]:
                    try:
                        refined = mask_variant(texts, name, action["mask"], action["error"])
                    except ValueError:
                        refined = None
                    if refined:
                        texts, trial = refined
                        trial.report(warnings, stopped)
                        aliases.update({k: v[0] for k, v in trial.aliases.items()})
                    else:
                        texts = mask_units(texts, action["mask"])
                        for ty in action["mask"]:
                            stopped.add(ty)
                            warnings.add(f"Black box {ty}: hierarchy probe restored import. {reason}. Internal Trace disabled")
                else:
                    isolate_synthesis_error(texts, name, action["error"], locations, stopped, warnings, aliases)
            except ValueError as error:
                if f"SIW_failed_top_{name}" in stopped:
                    raise
                plan.level[name] = 1
                plan.record(name, f"{reason} ({error})")
                action = None
                del texts
                continue
        if name:
            progress("Saving recovery snapshot", 0, 1)
            with snapshot.open("w", encoding="utf8") as stream:
                json.dump(dict(aliases=aliases, texts=texts, choices=choices, locations=locations, holes=holes,
                               port_types=port_types, stopped=sorted(stopped), warnings=sorted(warnings)),
                          stream, ensure_ascii=False)
            progress("Preparing logic regions", 0, 1)
        tags = collect(texts, warnings)
        try:
            texts, regions = prepare(texts, name, tags, warnings)
        except ValueError as error:
            warnings.add(f"Logic grouping unavailable: {str(error).splitlines()[0]}. Preserved ungrouped RTL")
            regions = {}
        if name:
            progress("Resolving port connections",0,1)
        try:
            structure = wiring.collect(texts, name, regions, plan)
        except Retry:
            del texts, regions, tags
            action = None
            continue
        except ValueError as error:
            if name in plan.level:
                raise
            plan.level[name] = 1
            plan.record(name, str(error).splitlines()[0])
            action = None
            del texts, regions, tags
            continue
        break
    # Only now can connectivity no longer send us back to dependency resolution.
    del deps, plan
    for i, text in enumerate(texts):
        progress("Preparing digital units",i,len(texts))
        Path(f"unit{i}.sv").write_bytes(text.encode("utf8"))
    if name:
        progress("Preparing digital units", len(texts), len(texts))
    print(json.dumps(dict(aliases=aliases, stopped=sorted(stopped), tags=tags, regions=regions, structure=structure, choices=choices, holes=holes, sources=len(texts), warnings=sorted(warnings), locations=locations, port_types=port_types)))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, RuntimeError) as error:
        sys.exit(str(error))
