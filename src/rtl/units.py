"""Separate compilation units with shared library lookup and local UTF-8 offsets."""
import pyslang as sv


def compile_units(texts, top, *, plan=None, cache=False):
    options = sv.ast.CompilationOptions()
    options.defaultTimeScale = sv.TimeScale.fromString("1ns/1ps")
    options.topModules = {top}
    if not cache:
        options.flags |= sv.ast.CompilationFlags.DisableInstanceCaching
    compilation = sv.ast.Compilation(sv.Bag([options]))
    manager = sv.SourceManager()
    trees, indices, paths = [], {}, []
    for i, text in enumerate(texts):
        path = f"unit{i}.sv"
        buf = manager.assignText(path, text)
        indices[buf.id.id] = i
        tree = sv.syntax.SyntaxTree.fromBuffer(buf, manager)
        compilation.addSyntaxTree(tree)
        trees.append(tree)
        paths.append(path)
    compilation.getRoot()
    errors = [d for d in compilation.getAllDiagnostics() if d.isError()]
    if errors:
        if plan is not None:
            plan.diagnostics(trees, paths, errors)
        raise ValueError(sv.DiagnosticEngine.reportAll(manager, errors))
    return compilation, indices, trees
