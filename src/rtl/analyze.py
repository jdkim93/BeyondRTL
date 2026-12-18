"""Resolve active compilation units with Slang, never execute source text."""
import json
from pathlib import Path
import sys
import pyslang as sv
from boundaries import missing_stubs, DriverConflict
from staging import progress
from analog import DEFAULT_SCALE, partition


def check(manager, errors):
    if errors:
        raise ValueError(sv.DiagnosticEngine.reportAll(manager, errors))


def definitions(tree):
    root = tree.root
    nodes = root.members if root.kind.name == "CompilationUnit" else [root]
    for node in nodes:
        if node.kind.name in ("ModuleDeclaration", "InterfaceDeclaration", "PackageDeclaration"):
            yield node.kind.name, node.header.name.valueText


def source_locations(tree, printed, root, unit):
    """Pair syntactic blocks in source order. Ambiguous lines stay unmapped."""
    kinds = {"AlwaysBlock", "AlwaysCombBlock", "AlwaysFFBlock", "AlwaysLatchBlock",
             "ContinuousAssign", "HierarchicalInstance"}

    def blocks(t):
        result = []
        def collect(n):
            if isinstance(n, sv.syntax.SyntaxNode) and n.kind.name in kinds:
                result.append(n)
        t.root.visit(collect)
        return result

    normalized = sv.syntax.SyntaxTree.fromText(printed)
    before, after = blocks(tree), blocks(normalized)
    if [x.kind for x in before] != [x.kind for x in after]:
        return {}
    sm = tree.sourceManager
    seen = {}
    for original, expanded in zip(before, after):
        loc = sm.getFullyExpandedLoc(original.sourceRange.start)
        path = Path(sm.getFullPath(loc.buffer))
        if not path.is_relative_to(root):
            continue
        line = normalized.sourceManager.getLineNumber(expanded.sourceRange.start)
        key = f"unit{unit}.sv:{line}"
        value = f"{path.relative_to(root).as_posix()}:{sm.getLineNumber(loc)}"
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
            raise ValueError("Unsupported supply scope, strength or delay")
        token = n.netType
        edits.append((token.location.offset, token.location.offset + len(kind), b"wire"))
        for decl in n.declarators:
            if decl.kind.name == "Comma":
                continue
            if decl.initializer or decl.dimensions:
                raise ValueError("Unsupported supply initializer or dimensions")
            pos = decl.sourceRange.end.offset
            edits.append((pos, pos, f" = '{kind[-1]}".encode()))
            warnings.add(f"Fixed {kind}: {n.parent.header.name.valueText}.{decl.name.valueText}")
    tree.root.visit(visit)
    raw = bytearray(text.encode())
    for a, b, data in sorted(edits, reverse=True):
        raw[a:b] = data
    return raw.decode()


def split_net(d, raw, buf, edits, cells, stopped, warnings):
    """Keep each actual producer. Cut only the intervals with several producers."""
    import re
    from boundaries import identifier, port, stub
    signal = d.signal
    bounds = signal.type.fixedRange
    if bounds.width != signal.type.bitWidth:
        raise d
    base = identifier(signal.name)
    prefix = "SIW_failed_" + base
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


def isolate_top_writers(tree, file, selected, conflicts, settings, warnings, stopped, edits):
    """Split direct net drivers or isolate whole single-target procedures."""
    from boundaries import identifier, port, stub
    sm = tree.sourceManager
    buf = tree.root.sourceRange.start.buffer
    raw = bytearray(sm.getSourceText(buf).removesuffix("\0").encode())
    cells, declarations = [], []
    for d in conflicts:
        signal = d.signal
        if signal.hierarchicalPath != selected + "." + signal.name or not signal.type.isIntegral:
            raise d
        if all(x.containingSymbol.kind.name in ("ContinuousAssign", "Instance") for x in d.drivers):
            declarations.append(split_net(d, raw, buf, edits, cells, stopped, warnings))
            continue
        if any(x.bounds != (0, signal.type.bitWidth - 1) for x in d.drivers):
            raise d
        inputs, spans = {}, set()
        for driver in d.drivers:
            writer = driver.containingSymbol
            node = writer.syntax
            if writer.kind.name == "ContinuousAssign":
                node = node.parent
                if node.kind.name != "ContinuousAssign" or len(node.assignments) != 1:
                    raise d
            elif writer.kind.name != "ProceduralBlock" or writer.procedureKind.name not in ("Always", "AlwaysFF", "Initial"):
                raise d
            if node.parent.kind.name != "ModuleDeclaration" or node.parent.header.name.valueText != selected:
                raise d
            span = node.sourceRange
            if span.start.buffer != buf or span.end.buffer != buf or b"`" in raw[span.start.offset:span.end.offset]:
                raise d
            spans.add((span.start.offset, span.end.offset))

            def inspect(n):
                k = n.kind.name
                if k == "Assignment":
                    if n.left.kind.name != "NamedValue" or n.left.symbol != signal:
                        raise d
                elif k == "NamedValue" and n.symbol != signal and n.symbol.kind.name != "Parameter":
                    s = n.symbol
                    if (s.hierarchicalPath != selected + "." + s.name or
                            s.kind.name not in ("Net", "Variable") or not s.type.isIntegral):
                        raise d
                    inputs[identifier(s.name)] = s.type.bitWidth
                elif k in ("Call", "HierarchicalValue", "UnaryIncrement", "UnaryDecrement", "EventTrigger", "Force", "Release"):
                    raise d
            writer.visit(inspect)
        ty = identifier("SIW_failed_" + signal.name)
        inst = identifier("failed_" + signal.name)
        if not spans or ty.encode() in raw or inst.encode() in raw:
            raise d
        ports = [port("input", "D" + str(i), width) for i, width in enumerate(inputs.values())]
        ports.append(port("output", "Y", signal.type.bitWidth))
        cells.append(stub(ty, ports))
        args = ", ".join([*inputs, identifier(signal.name)])
        for span in spans:
            if span in edits:
                raise d
            edits[span] = b""
        edits[min(spans)] = f"{ty} {inst}({args});".encode()
        stopped.add(ty)
        warnings.add(f"Black box {ty}: {d.code}. Internal Trace disabled")
    if declarations:
        root = tree.root
        nodes = root.members if root.kind.name == "CompilationUnit" else [root]
        top = next(n for n in nodes if n.kind.name == "ModuleDeclaration" and n.header.name.valueText == selected)
        start = top.header.sourceRange.end
        if start.buffer != buf:
            raise conflicts[0]
        # Declare wires before use, but drive the original net after its declaration.
        wires, logic = zip(*declarations)
        edits[start.offset,start.offset] = (" "+" ".join(wires)).encode()
        end = top.endmodule.location.offset
        edits[end,end] = (" "+" ".join(logic)+" ").encode()
    for (a, b), replacement in sorted(edits.items(), reverse=True):
        raw[a:b] = replacement + b"\n" * raw[a:b].count(b"\n")
    text = raw.decode() + "\n" + "\n".join(cells)
    repaired = sv.syntax.SyntaxTree.fromText(text, sm, file.name, str(file) + ".isolated.siw", settings)
    check(sm, [d for d in repaired.diagnostics if d.isError()])
    return repaired


def isolate_body_errors(tree, file, selected, settings, warnings, semantic=None, stopped=None, edits=None):
    errors = semantic if semantic is not None else [d for d in tree.diagnostics if d.isError()]
    if not errors:
        return tree
    sm = tree.sourceManager
    root = tree.root
    nodes = root.members if root.kind.name == "CompilationUnit" else [root]
    damaged = {}
    for d in errors:
        pos = d.location
        for n in nodes:
            if (n.kind.name != "ModuleDeclaration" or n.endmodule.isMissing or
                    not n.header.ports or n.header.ports.kind.name not in ("AnsiPortList", "NonAnsiPortList") or
                    n.header.name.valueText == selected):
                continue
            if isinstance(d, DriverConflict):
                # The declaration can be a port in the header; locate the writer.
                pos = d.locations[0]
            start, stop = n.header.sourceRange.end, n.endmodule.location
            if n.header.ports.kind.name == "NonAnsiPortList":
                prefix = []
                for member in n.members:
                    if member.kind.name not in ("PortDeclaration", "ParameterDeclarationStatement"):
                        break
                    prefix.append(member)
                if not prefix or any(m.kind.name == "PortDeclaration" for m in n.members[len(prefix):]):
                    continue
                start = prefix[-1].sourceRange.end
            if (start.buffer == stop.buffer == pos.buffer == n.sourceRange.start.buffer and
                    start.offset <= pos.offset < stop.offset and
                    pos.buffer == tree.root.sourceRange.start.buffer and
                    Path(sm.getFullPath(pos.buffer)).resolve() in (file.resolve(), Path(str(file) + ".siw").resolve())):
                damaged[n.sourceRange.start.offset] = (start.offset, stop.offset)
                if stopped is not None:
                    stopped.add(n.header.name.valueText)
                warnings.add(f"Black box {n.header.name.valueText}: {file}:{sm.getLineNumber(pos)} {d.code}. Internal Trace disabled")
                break
        else:
            if isinstance(d, DriverConflict):
                raise d
            check(sm, errors)
    buffer = tree.root.sourceRange.start.buffer
    raw = bytearray(sm.getSourceText(buffer).removesuffix("\0").encode())
    for pos, (a, b) in sorted(damaged.items(), reverse=True):
        if b > len(raw) or raw[b:b+9] != b"endmodule" or b"`" in raw[a:b]:
            if isinstance(errors[0], DriverConflict):
                raise errors[0]
            check(sm, errors)
        if edits is not None:
            edits[a,b] = b" "
            edits[pos,pos] = b"(* blackbox *) "
            continue
        for j in range(a,b):
            if raw[j] not in (10,13):
                raw[j] = 32
        raw[pos:pos] = b"(* blackbox *) "
    if edits is not None:
        return tree
    suffix = ".semantic.siw" if semantic is not None else ".siw"
    repaired = sv.syntax.SyntaxTree.fromText(raw.decode(), sm, file.name, str(file) + suffix, settings)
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
        elif not p.type.isIntegral:
            raise conflict
        ports.append(port(directions[p.direction.name], p.name, width))
        args.append(identifier(p.name))
    if not ports:
        raise conflict
    ty = "SIW_failed_top_" + identifier(name)
    if real and port_types is not None:
        port_types[name] = port_types[ty] = real
    instance = "blocked_top"
    while instance in args:
        instance += "_"
    stopped.add(ty)
    reasons = " / ".join(d.code for d in conflict.all)
    warnings.add(f"Black box {ty}: entire top {name} isolated. {reasons}. Internal Trace disabled")
    return [stub(ty, ports), f"module {name}({', '.join(ports)}); "
            f"{ty} {instance}({', '.join(args)}); endmodule"]


def resolve(files, top, name, locations=None, port_types=None, defines=(), includes=(),
            holes=None, stopped=None, dependency_cache=None):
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
    settings = sv.Bag([pre, options])
    warnings = set()
    inactive_errors = {}
    sources = [top]
    index = None
    # Only the single Yosys isolation retry in this private import directory
    # can reuse a completed dependency search. Rebuild semantics for repairs.
    if dependency_cache is not None and dependency_cache.is_file():
        known = json.loads(dependency_cache.read_text(encoding="utf8"))
        if known["top"] == name:
            sources = [Path(p) for p in known["sources"]]
            warnings.update(known["skipped"])
            index = {}
    # Syntax is immutable within this request. Re-elaborate the growing
    # dependency closure, but never parse the same active files every pass.
    manager = sv.SourceManager()
    trees = []
    active = set(sources)
    cached = {}
    round_no = 0
    while True:
        round_no += 1
        batch = sources[len(trees):]
        label = "Loading dependencies" if name else "Reading top declarations"
        detail = f"Dependency pass {round_no} · Active files: {len(sources)}" if name else ""
        progress(label, 0, len(batch), detail)
        for i, file in enumerate(batch, 1):
            tree = cached.pop(file, None)
            if tree is None:
                tree = sv.syntax.SyntaxTree.fromFile(str(file), manager, settings)
            trees.append(isolate_body_errors(tree, file, name, settings, warnings, stopped=stopped))
            progress(label, i, len(batch), detail)
        choices = sorted(n for k, n in definitions(trees[0]) if k == "ModuleDeclaration")
        if not choices:
            raise ValueError(f"No module declared in {top}")
        if not name:
            return choices, [], []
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
            index = {}
            candidates = [f for f in files if f.suffix.lower() in (".sv", ".v") and f != top]
            progress("Indexing sources", 0, len(candidates), detail)
            for i, f in enumerate(candidates, 1):
                candidate = sv.syntax.SyntaxTree.fromFile(str(f), manager, settings)
                # Retain only requested candidates, not the whole library.
                for d in candidate.diagnostics:
                    if d.isError():
                        inactive_errors[f] = f"Skipped inactive RTL {f}:{manager.getLineNumber(d.location)} {d.code}"
                        break
                for _, key in definitions(candidate):
                    if key in missing:
                        cached[f] = candidate
                    index.setdefault(key, set()).add(f)
                progress("Indexing sources", i, len(candidates), detail)
        before = len(sources)
        for key in sorted(missing):
            candidates = index.get(key, set())
            if len(candidates) > 1:
                raise ValueError(f"Ambiguous module {key}: {sorted(map(str, candidates))}")
            for f in candidates:
                if f not in active:
                    active.add(f)
                    sources.append(f)
        if len(sources) == before:
            break
    progress("Checking hierarchy", 1, 1, f"{round_no} passes · {len(trees)} active files")
    # Only isolate errors known to be local to a child body. Never consume
    # unresolved packages, ambiguous definitions, or failed port binding.
    local = [d for d in errors if str(d.code) == "DiagCode(UndeclaredIdentifier)"]
    if local:
        for i, (tree, file) in enumerate(zip(trees, sources)):
            own = [d for d in local if d.location.buffer == tree.root.sourceRange.start.buffer]
            if own:
                trees[i] = isolate_body_errors(tree, file, name, settings, warnings, own, stopped)
        comp = sv.ast.Compilation(settings)
        for tree in trees:
            comp.addSyntaxTree(tree)
        progress("Rechecking repaired hierarchy", 0, 1)
        errors = [d for d in comp.getAllDiagnostics() if d.isError()]
        missing = {str(d.args[0]) for d in errors if str(d.code) == "DiagCode(UnknownModule)"}
    check(manager, [d for d in errors if str(d.code) != "DiagCode(UnknownModule)"])
    skipped = [v for f,v in inactive_errors.items() if f not in active]
    warnings.update(skipped)
    if dependency_cache is not None and not dependency_cache.exists():
        dependency_cache.write_text(json.dumps(dict(top=name, sources=list(map(str, sources)),
                                                    skipped=skipped)), encoding="utf8")
    progress("Slang analysis", 0, 1, f"Hierarchy resolved · {len(trees)} files · Passes: {round_no}")
    analysis = sv.analysis.AnalysisManager()
    analysis.analyze(comp)
    progress("Slang analysis", 1, 1)
    progress("Checking cell boundaries", 0, 1)
    merges = {}
    # Retry only after all damaged child bodies have been replaced together.
    # Rebuild the semantic model so removed drivers cannot affect pin inference.
    pending, disabled, slots = set(), set(), []
    try:
        stubs = missing_stubs(comp.getRoot(), pending, analysis, merges, slots, disabled)
    except DriverConflict as conflict:
        progress("Isolating driver conflicts", 0, 1)
        def writer_location(loc):
            path = Path(manager.getFullPath(loc.buffer)).resolve()
            try:
                source = path.relative_to(top.parent.resolve()).as_posix()
            except ValueError:
                source = path.name
            return f"{source}:{manager.getLineNumber(loc)}"

        for d in conflict.all:
            lines = [writer_location(loc) for loc in d.locations]
            d.code += " at " + ", ".join(sorted(set(lines)))
        original = comp
        prior = warnings.copy()
        previous = stopped.copy()
        try:
            remaining = list(conflict.all)
            for i, (tree, file) in enumerate(zip(trees, sources)):
                own = [d for d in remaining if d.location.buffer == tree.root.sourceRange.start.buffer]
                if own:
                    direct = [d for d in own if d.signal.hierarchicalPath == name + "." + d.signal.name]
                    if direct:
                        edits = {}
                        children = [d for d in own if d not in direct]
                        if children:
                            isolate_body_errors(tree, file, name, settings, warnings, children, stopped, edits)
                        trees[i] = isolate_top_writers(tree, file, name, direct, settings, warnings, stopped, edits)
                    else:
                        trees[i] = isolate_body_errors(tree, file, name, settings, warnings, own, stopped)
                    remaining = [d for d in remaining if d not in own]
            if remaining:
                raise remaining[0]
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
        except DriverConflict:
            # Do not retain partial repairs when a source span cannot be split.
            fallback = blocked_top(original.getRoot(), name, conflict, prior, previous, port_types)
            stopped.clear()
            stopped.update(previous)
            return choices, fallback, sorted(prior)
    warnings.update(pending)
    stopped.update(disabled)
    if holes is not None:
        holes.extend(slots)
    if missing - {s.split("module ")[1].split("(")[0].split()[0] for s in stubs}:
        check(manager, errors)
    texts = []
    # A separately compiled package must precede the consumer in the
    # single-unit copy. Dependency discovery starts at the consumer.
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
        texts.append(lower_supplies(keep_timescales(printer.str(), scales), warnings))
    progress("Expanding compilation units", len(trees), len(trees))
    temporal = set()
    texts = [clean_simulation(t, warnings, temporal=temporal) for t in texts] + stubs
    prepared = partition(texts, name, warnings, port_types, merges, temporal)
    # Only the remaining digital assignments may discard simulation delays.
    digital = [clean_simulation(t, warnings, final=True) if "#" in t or "initial" in t else t
               for t in prepared]
    if locations is not None and prepared is texts:
        for i, tree in enumerate(trees):
            locations.update(source_locations(tree, texts[i], top.parent, i))
    return choices, digital, sorted(warnings)



def clean_simulation(text, warnings, final=False, temporal=None):
    tree = sv.syntax.SyntaxTree.fromText(text)
    edits = []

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
        if kind not in ("InitialBlock", "ConcurrentAssertionMember"):
            return
        nodes = []
        node.visit(lambda n: nodes.append(n) if isinstance(n, sv.syntax.SyntaxNode) else None)
        calls = [n for n in nodes if n.kind.name == "InvocationExpression"]
        if kind == "ConcurrentAssertionMember":
            if calls or any(n.kind.name == "ActionBlock" and str(n).strip() != ";" for n in nodes):
                raise ValueError("Review assertion with actions before import")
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
            raise ValueError("Review delayed initial block before import")
        allowed = {"$display", "$monitor", "$shm_open", "$shm_probe", "$dumpfile", "$dumpvars"}
        safe = set("InitialBlock SequentialBlockStatement ExpressionStatement InvocationExpression SystemName ArgumentList OrderedArgument SimplePropertyExpr SimpleSequenceExpr StringLiteralExpression IdentifierName IntegerLiteralExpression".split())
        if calls and all(n.kind.name in safe for n in nodes) and all(
                str(n).strip().split("(")[0] in allowed for n in calls):
            return remove(node)
        if final and calls:
            raise ValueError("Review initial block with mixed actions before import")

    tree.root.visit(visit)
    raw = bytearray(text.encode("utf8"))
    for start, end in edits:
        for i in range(start, end):
            if raw[i] not in (10, 13):
                raw[i] = 32
    return raw.decode("utf8")


def isolate_synthesis_error(texts, selected, report, locations, stopped, warnings):
    """Map read_slang errors from emitted units back to unique expanded ANSI children."""
    import re
    damaged = {}
    for message in report.splitlines():
        match = re.search(r"unit([0-9]+)\.sv:([0-9]+)(?::[0-9]+)?:\s*error:\s*(.*)", message, re.I)
        if not match:
            continue
        unit, line, reason = match.groups()
        name = f"unit{unit}.sv"
        tree = sv.syntax.SyntaxTree.fromFile(name)
        sm = tree.sourceManager
        nodes = tree.root.members if tree.root.kind.name == "CompilationUnit" else [tree.root]
        owners = [n for n in nodes if n.kind.name == "ModuleDeclaration" and
                  sm.getLineNumber(n.header.sourceRange.end) < int(line) < sm.getLineNumber(n.endmodule.location)]
        if len(owners) != 1:
            raise ValueError("Cannot locate a unique failing body")
        ty = owners[0].header.name.valueText
        if ty == selected or ty.startswith("SIW_"):
            raise ValueError("Error is outside an isolatable child")
        where = locations.get(f"{name}:{line}", f"{name}:{line}")
        damaged.setdefault(ty, set()).add(f"{where} {reason}")
    if not damaged:
        raise ValueError("No verified child source location")
    done = set()
    for i, text in enumerate(texts):
        tree = sv.syntax.SyntaxTree.fromText(text)
        raw = bytearray(text.encode())
        nodes = tree.root.members if tree.root.kind.name == "CompilationUnit" else [tree.root]
        for n in reversed(list(nodes)):
            if n.kind.name != "ModuleDeclaration" or n.header.name.valueText not in damaged:
                continue
            ty = n.header.name.valueText
            if ty in done or not n.header.ports or n.header.ports.kind.name != "AnsiPortList":
                raise ValueError(f"Cannot verify boundary {ty}")
            a, b = n.header.sourceRange.end.offset, n.endmodule.location.offset
            raw[a:b] = bytes(c if c in (10,13) else 32 for c in raw[a:b])
            pos = n.sourceRange.start.offset
            raw[pos:pos] = b"(* blackbox *) "
            stopped.add(ty)
            done.add(ty)
            warnings.add(f"Black box {ty}: {'; '.join(sorted(damaged[ty]))}. Internal Trace disabled")
        texts[i] = raw.decode()
    if done != damaged.keys():
        raise ValueError("Generated module has no corresponding source boundary")


def main():
    request = json.loads(Path("request.json").read_text(encoding="utf8"))
    from staging import stage
    top, files, includes, _ = stage(request)
    locations = {}
    port_types = {}
    holes = []
    stopped = set()
    choices, texts, warnings = resolve(
        files, top, sys.argv[1] if len(sys.argv) > 1 else None, locations, port_types,
        request.get("defines", []), [str(path) for path in includes], holes, stopped,
        Path("dependencies.json") if len(sys.argv) > 1 else None)
    from annotations import collect
    from regions import prepare
    import wiring
    warnings = set(warnings)
    # Findings survive in project.json. Retain the source relative to the
    # RTL root, not the workstation username or transient staging directory.
    import os
    prefix = os.path.join(str(top.parent), "")
    warnings = {message.replace(prefix, "") for message in warnings}

    retry = Path("isolate-error.txt")
    if retry.is_file():
        isolate_synthesis_error(texts, sys.argv[1], retry.read_text(encoding="utf8"),
                                locations, stopped, warnings)
    tags = collect(texts, warnings)
    texts, regions = prepare(texts, sys.argv[1] if len(sys.argv)>1 else None, tags, warnings)
    progress("Resolving port connections",0,1)
    structure = wiring.collect(texts, sys.argv[1] if len(sys.argv)>1 else None, regions)
    for i, text in enumerate(texts):
        progress("Preparing digital units",i,len(texts))
        Path(f"unit{i}.sv").write_bytes(text.encode("utf8"))
    progress("Preparing digital units", len(texts), len(texts))
    print(json.dumps(dict(stopped=sorted(stopped), tags=tags, regions=regions, structure=structure, choices=choices, holes=holes, sources=len(texts), warnings=sorted(warnings), locations=locations, port_types=port_types)))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError) as error:
        sys.exit(str(error))
