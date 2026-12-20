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


def active_edges(root):
    """Direct module edges, including elaborated arrays and active generate arms."""
    from wiring import _members
    edges = {}
    pending = list(root.topInstances)
    while pending:
        parent = pending.pop()
        children = edges.setdefault(parent.definition.name, set())
        for child in _members(parent.body):
            if child.kind.name == "Instance":
                children.add(child.definition.name)
                pending.append(child)
    return edges


def bottom_up(edges):
    """Order every shared child before all its callers. Refuse recursive type graphs."""
    parents = {name: set() for name in edges}
    remaining = {name: len(children) for name, children in edges.items()}
    for name, children in edges.items():
        for child in children:
            parents[child].add(name)
    ready = [name for name in edges if not remaining[name]]
    result = []
    while ready:
        level, ready = sorted(ready), []
        result.extend(level)
        for child in level:
            for parent in parents[child]:
                remaining[parent] -= 1
                if not remaining[parent]:
                    ready.append(parent)
    return result if len(result) == len(edges) else []
