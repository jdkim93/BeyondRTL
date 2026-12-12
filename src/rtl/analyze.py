"""Resolve active compilation units with Slang, never execute source text."""
import json
from pathlib import Path
import sys
import pyslang as sv
from boundaries import missing_stubs
from analog import partition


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



def resolve(files, top, name, locations=None):
    headers = sorted({str(f.parent) for f in files if f.suffix.lower() in (".vh", ".svh", ".v", ".sv")})
    pre = sv.parsing.PreprocessorOptions()
    pre.additionalIncludePaths = headers
    pre.predefines = ["SYNTHESIS=1"]
    options = sv.ast.CompilationOptions()
    options.defaultTimeScale = sv.TimeScale.fromString("1ns/1ps")
    if name:
        options.topModules = {name}
    settings = sv.Bag([pre, options])
    sources = [top]
    index = None
    while True:
        manager = sv.SourceManager()
        trees = [sv.syntax.SyntaxTree.fromFile(str(f), manager, settings) for f in sources]
        for tree in trees:
            check(manager, [d for d in tree.diagnostics if d.isError()])
        choices = sorted(n for k, n in definitions(trees[0]) if k == "ModuleDeclaration")
        if not choices:
            raise ValueError(f"No module declared in {top}")
        if not name:
            return choices, [], []
        comp = sv.ast.Compilation(settings)
        for tree in trees:
            comp.addSyntaxTree(tree)
        errors = [d for d in comp.getAllDiagnostics() if d.isError()]
        packages = {str(d.args[0]) for d in errors if str(d.code) in
                    ("DiagCode(UnknownPackage)", "DiagCode(UnknownClassOrPackage)")}
        missing = packages | {str(d.args[0]) for d in errors if str(d.code) in
                              ("DiagCode(UnknownModule)", "DiagCode(UnknownInterface)")}
        if missing and index is None:
            index = {}
            for f in files:
                if f.suffix.lower() not in (".sv", ".v") or f == top:
                    continue
                candidate = sv.syntax.SyntaxTree.fromFile(str(f), manager, settings)
                for _, key in definitions(candidate):
                    index.setdefault(key, set()).add(f)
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
    check(manager, [d for d in errors if str(d.code) != "DiagCode(UnknownModule)"])
    warnings = set()
    analysis = sv.analysis.AnalysisManager()
    analysis.analyze(comp)
    stubs = missing_stubs(comp.getRoot(), warnings, analysis)
    if missing - {s.split("module ")[1].split("(")[0] for s in stubs}:
        check(manager, errors)
    texts = []
    # A separately compiled package must precede the consumer in the
    # single-unit copy. Dependency discovery starts at the consumer.
    libraries = [t for t in trees if any(k == "PackageDeclaration" for k, _ in definitions(t))]
    trees = list(reversed(libraries)) + [t for t in trees if t not in libraries]
    for tree in trees:
        printer = sv.syntax.SyntaxPrinter()
        printer.setExpandIncludes(True)
        printer.setExpandMacros(True)
        printer.setIncludeDirectives(False)
        printer.setIncludeSkipped(False)
        printer.print(tree.root)
        texts.append(printer.str())
    texts = [clean_simulation(t, warnings) for t in texts] + stubs
    prepared = partition(texts, name, warnings)
    if locations is not None and prepared is texts:
        for i, tree in enumerate(trees):
            locations.update(source_locations(tree, texts[i], top.parent, i))
    return choices, prepared, sorted(warnings)



def clean_simulation(text, warnings):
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
        if (kind == "DelayControl" and node.parent.kind.name == "TimingControlExpression"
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
        if any("Delay" in n.kind.name for n in nodes):
            raise ValueError("Review delayed initial block before import")
        allowed = {"$display", "$monitor", "$shm_open", "$shm_probe", "$dumpfile", "$dumpvars"}
        safe = set("InitialBlock SequentialBlockStatement ExpressionStatement InvocationExpression SystemName ArgumentList OrderedArgument SimplePropertyExpr SimpleSequenceExpr StringLiteralExpression IdentifierName IntegerLiteralExpression".split())
        if calls and all(n.kind.name in safe for n in nodes) and all(
                str(n).strip().split("(")[0] in allowed for n in calls):
            return remove(node)
        if calls:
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
    top = Path(request["top"]).resolve()
    files = [Path(f).resolve() for f in request["files"]]
    locations = {}
    choices, texts, warnings = resolve(files, top, sys.argv[1] if len(sys.argv) > 1 else None, locations)
    for i, text in enumerate(texts):
        Path(f"unit{i}.sv").write_bytes(text.encode("utf8"))
    print(json.dumps(dict(choices=choices, sources=len(texts), warnings=warnings, locations=locations)))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError) as error:
        sys.exit(str(error))
