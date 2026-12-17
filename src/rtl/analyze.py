"""Resolve active compilation units with Slang, never execute source text."""
import json
from pathlib import Path
import sys
import pyslang as sv
from boundaries import missing_stubs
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


def isolate_body_errors(tree, file, selected, settings, warnings, semantic=None, stopped=None):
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
            check(sm, errors)
    buffer = tree.root.sourceRange.start.buffer
    raw = bytearray(sm.getSourceText(buffer).removesuffix("\0").encode())
    for pos, (a, b) in sorted(damaged.items(), reverse=True):
        if b > len(raw) or raw[b:b+9] != b"endmodule" or b"`" in raw[a:b]:
            check(sm, errors)
        for j in range(a,b):
            if raw[j] not in (10,13):
                raw[j] = 32
        raw[pos:pos] = b"(* blackbox *) "
    suffix = ".semantic.siw" if semantic is not None else ".siw"
    repaired = sv.syntax.SyntaxTree.fromText(raw.decode(), sm, file.name, str(file) + suffix, settings)
    check(sm, [d for d in repaired.diagnostics if d.isError()])
    return repaired


def resolve(files, top, name, locations=None, port_types=None, defines=(), includes=(), holes=None, stopped=None):
    headers = sorted({str(f.parent) for f in files if f.suffix.lower() in (".vh", ".svh", ".v", ".sv")})
    pre = sv.parsing.PreprocessorOptions()
    pre.additionalIncludePaths = list(dict.fromkeys([*includes, *headers]))
    pre.predefines = list(defines)
    options = sv.ast.CompilationOptions()
    options.defaultTimeScale = sv.TimeScale.fromString(DEFAULT_SCALE)
    if name:
        options.topModules = {name}
    settings = sv.Bag([pre, options])
    warnings = set()
    inactive_errors = {}
    sources = [top]
    index = None
    while True:
        manager = sv.SourceManager()
        trees = []
        progress("Reading compilation units", 0, len(sources))
        for i, file in enumerate(sources, 1):
            trees.append(sv.syntax.SyntaxTree.fromFile(str(file), manager, settings))
            progress("Reading compilation units", i, len(sources))
        trees = [isolate_body_errors(t, f, name, settings, warnings, stopped=stopped)
                 for t, f in zip(trees, sources)]
        choices = sorted(n for k, n in definitions(trees[0]) if k == "ModuleDeclaration")
        if not choices:
            raise ValueError(f"No module declared in {top}")
        if not name:
            return choices, [], []
        comp = sv.ast.Compilation(settings)
        for tree in trees:
            comp.addSyntaxTree(tree)
        progress("Checking hierarchy", 0, 1)
        errors = [d for d in comp.getAllDiagnostics() if d.isError()]
        packages = {str(d.args[0]) for d in errors if str(d.code) in
                    ("DiagCode(UnknownPackage)", "DiagCode(UnknownClassOrPackage)")}
        missing = packages | {str(d.args[0]) for d in errors if str(d.code) in
                              ("DiagCode(UnknownModule)", "DiagCode(UnknownInterface)")}
        if missing and index is None:
            index = {}
            candidates = [f for f in files if f.suffix.lower() in (".sv", ".v") and f != top]
            progress("Indexing sources", 0, len(candidates))
            for i, f in enumerate(candidates, 1):
                candidate = sv.syntax.SyntaxTree.fromFile(str(f), manager, settings)
                for d in candidate.diagnostics:
                    if d.isError():
                        inactive_errors[f] = f"Skipped inactive RTL {f}:{manager.getLineNumber(d.location)} {d.code}"
                        break
                for _, key in definitions(candidate):
                    index.setdefault(key, set()).add(f)
                progress("Indexing sources", i, len(candidates))
        before = len(sources)
        for key in sorted(missing):
            candidates = index.get(key, set())
            if len(candidates) > 1:
                raise ValueError(f"Ambiguous module {key}: {sorted(map(str, candidates))}")
            for f in candidates:
                if f not in sources:
                    sources.append(f)
        if len(sources) == before:
            break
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
        progress("Checking hierarchy", 0, 1)
        errors = [d for d in comp.getAllDiagnostics() if d.isError()]
        missing = {str(d.args[0]) for d in errors if str(d.code) == "DiagCode(UnknownModule)"}
    check(manager, [d for d in errors if str(d.code) != "DiagCode(UnknownModule)"])
    warnings.update(v for f,v in inactive_errors.items() if f not in sources)
    progress("Slang analysis",0,1)
    analysis = sv.analysis.AnalysisManager()
    analysis.analyze(comp)
    progress("Slang analysis", 1, 1)
    progress("Checking cell boundaries", 0, 1)
    merges = {}
    stubs = missing_stubs(comp.getRoot(), warnings, analysis, merges, holes, stopped)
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


def main():
    request = json.loads(Path("request.json").read_text(encoding="utf8"))
    from staging import stage
    top, files, includes, originals = stage(request)
    locations = {}
    port_types = {}
    holes = []
    stopped = set()
    choices, texts, warnings = resolve(
        files, top, sys.argv[1] if len(sys.argv) > 1 else None, locations, port_types,
        request.get("defines", []), [str(path) for path in includes], holes, stopped)
    from annotations import collect
    from regions import prepare
    import wiring
    warnings = set(warnings)
    if originals:
        warnings = {message.replace(str(top.parent), str(originals[top].parent)) for message in warnings}

    tags = collect(texts, warnings)
    texts, regions = prepare(texts, sys.argv[1] if len(sys.argv)>1 else None, tags, warnings)
    progress("Resolving port connections",0,1)
    structure = wiring.collect(texts, sys.argv[1] if len(sys.argv)>1 else None, regions)
    for i, text in enumerate(texts):
        progress("Preparing digital units",i,len(texts))
        Path(f"unit{i}.sv").write_bytes(text.encode("utf8"))
    print(json.dumps(dict(stopped=sorted(stopped), tags=tags, regions=regions, structure=structure, choices=choices, holes=holes, sources=len(texts), warnings=sorted(warnings), locations=locations, port_types=port_types)))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError) as error:
        sys.exit(str(error))
