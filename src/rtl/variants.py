"""Private black boxes for individually identifiable parameterized calls."""
from collections import Counter, defaultdict
import re
from isolation import Retry, Unsafe, body_span, contains, modules, reparse, source_bytes
from wiring import _members


def semantic_issues(errors, manager):
    for error in errors:
        inst = error.symbol
        if inst is None or inst.kind.name != "Instance" or not inst.syntax:
            continue
        try:
            start, end = body_span(inst.body.syntax)
        except Unsafe:
            continue
        pos = manager.getFullyExpandedLoc(error.location)
        if contains(manager, start, end, pos):
            yield inst, f"{error.code} at line {manager.getLineNumber(pos)}", [pos]


def localize(plan, root, trees, sources, buffers, issues):
    # Syntax errors have no verified instance. Never guess which elaboration
    # failed from just a definition name or the position of the first token.
    targets = {inst.hierarchicalPath: (inst, reason, locations) for inst, reason, locations in issues
               if inst.syntax and inst.body.syntax and inst.body.syntax.header.parameters}
    if not targets:
        return
    parents = set()
    for path in targets:
        while "." in path:
            path = path.rpartition(".")[0]
            parents.add(path)
    counts, sites = Counter(), Counter()
    pending = list(root.topInstances)
    while pending:
        inst = pending.pop()
        counts[inst.definition.name] += 1
        if inst.syntax and inst.syntax.parent.kind.name == "HierarchyInstantiation":
            sites[inst.syntax.parent.type.location] += 1
        pending.extend(x for x in _members(inst.body) if x.kind.name == "Instance")
    by_buffer = {buf: file for file, buf in zip(sources, buffers)}
    originals = dict(zip(sources, zip(trees, buffers)))
    manager = trees[0].sourceManager
    names = {n.header.name.valueText for t in trees for n in modules(t)}
    edits, extra, aliases = defaultdict(dict), defaultdict(str), {}
    blocked = {}
    for path, (inst, reason, locations) in sorted(targets.items()):
        name = inst.definition.name
        call = inst.syntax.parent
        if (counts[name] < 2 or path in parents or call.kind.name != "HierarchyInstantiation"
                or name in plan.level
                or not re.fullmatch(r"[a-zA-Z_]\w*", name, re.ASCII)):
            continue
        if sites[call.type.location] != 1 or call.type.location.buffer not in by_buffer:
            if locations:
                isolate_arm(root, inst, locations, reason, by_buffer, manager, edits, blocked)
            continue
        # A single token may stand for many array or generate occurrences.
        # Only edit an unshared token. Preserve parameter expressions at the
        # original call and put the duplicate header in its original unit.
        token = call.type.location
        header = inst.body.syntax.header
        start, end = header.sourceRange.start, header.sourceRange.end
        loc = header.name.location
        if (token.buffer not in by_buffer or start.buffer not in by_buffer
                or start.buffer != end.buffer or start.buffer != loc.buffer
                or not header.ports or header.ports.kind.name != "AnsiPortList"
                or any(manager.isMacroLoc(p) for p in (token, start, end, loc))):
            continue
        file, owner = by_buffer[token.buffer], by_buffer[start.buffer]
        if any(plan.base_buffers[f] != originals[f][1] for f in (file, owner)):
            continue
        raw = source_bytes(manager, start.buffer)
        data = source_bytes(manager, token.buffer)
        size = len(name)
        if (raw[loc.offset:loc.offset+size] != name.encode()
                or data[token.offset:token.offset+size] != name.encode()
                or b"\x60" in raw[start.offset:end.offset]):
            continue
        alias = f"BRTL_isolated_{len(plan.aliases) + len(aliases)}_{name}"
        if alias in names:
            continue
        edits[file][token.offset, token.offset+size] = alias.encode()
        decl = raw[start.offset:loc.offset] + alias.encode() + raw[loc.offset+size:end.offset]
        extra[owner] += "\n(* blackbox *) " + decl.decode() + " endmodule\n"
        aliases[alias] = (name, path, reason)
    if not aliases and not blocked:
        return
    patched = {}
    for file in edits.keys() | extra.keys():
        tree, buf = originals[file]
        try:
            patched[file] = reparse(tree, buf, file, plan.settings,
                                    {buf: edits[file]}, ".repair", extra=extra[file])
        except Unsafe:
            return
        if any(d.isError() for d in patched[file][0].diagnostics):
            return
    plan.patched.update(patched)
    plan.aliases.update(aliases)
    plan.blocked.update(blocked)
    plan.steps += 1
    raise Retry()


def mask_variant(texts, top, names, error, failures=None):
    """Refine a verified Yosys definition cut using its elaborated instance path."""
    from isolation import Plan
    from units import compile_units
    import pyslang as sv
    match = re.fullmatch(r"RTL check failed: Warning: found logic loop in module (\w+)\$([^:]+):", error)
    if not failures and (not match or names != [match[1]]):
        return None
    comp, indices, trees = compile_units(texts, top)
    occurrences = {}
    # A source location in a generate arm can be exclusive to one
    # specialization. Slang also visits statements in inactive branches.
    def inspect(x):
        if failures:
            if (x.kind.name not in ("ProceduralBlock", "ContinuousAssign")
                    or x.parentScope.isUninstantiated or not x.syntax):
                return
            inst = x.parentScope.containingInstance.parentInstance
            node = x.syntax.parent if x.kind.name == "ContinuousAssign" else x.syntax
            a, b = node.sourceRange.start, node.sourceRange.end
            for ty, point, reason in failures.get(indices.get(a.buffer.id), ()):
                if ty == inst.definition.name and a.buffer == b.buffer and a.offset <= point < b.offset:
                    occurrences[inst.hierarchicalPath] = (inst, reason, [a])
        elif (x.kind.name == "Instance" and x.hierarchicalPath == match[2]
              and x.definition.name == match[1]):
            occurrences[x.hierarchicalPath] = (x, error, [])
    comp.getRoot().visit(inspect)
    if len(occurrences) != 1:
        return None
    sources = [f"unit{i}.sv" for i in range(len(trees))]
    buffers = [tree.root.sourceRange.start.buffer for tree in trees]
    trial = Plan(top)
    trial.settings = sv.Bag()
    trial.base_buffers = dict(zip(sources, buffers))
    try:
        localize(trial, comp.getRoot(), trees, sources, buffers, occurrences.values())
    except Retry:
        output = list(texts)
        for file, (tree, buf) in trial.patched.items():
            output[sources.index(file)] = source_bytes(tree.sourceManager, buf).decode()
        compile_units(output, top)
        return output, trial
    return None


def isolate_arm(root, target, locations, reason, by_buffer, manager, edits, blocked):
    """Remove an invalid conditional arm only when exclusive to one configuration.

    This is for failures before digital synthesis. Parent calls stay intact,
    including shared genvar tokens. Never cut a branch active in a healthy
    specialization, even if Slang coalesces diagnostics on a shared line.
    """
    from partitions import overrides
    from recovery import cut_text
    signature = overrides(target)
    if signature is None:
        return
    users = defaultdict(list)
    def visit(node):
        if (node.kind.name != "GenerateBlock" or node.isUninstantiated
                or not node.syntax or node.syntax.parent.kind.name not in
                ("IfGenerate", "ElseClause", "StandardCaseItem", "DefaultCaseItem")):
            return
        owner = node.parentScope.containingInstance.parentInstance
        if owner.definition.name != target.definition.name:
            return
        span = node.syntax.sourceRange
        if (span.start.buffer not in by_buffer or span.start.buffer != span.end.buffer
                or manager.isMacroLoc(span.start) or manager.isMacroLoc(span.end)):
            return
        users[span.start, span.end].append(owner)
    root.visit(visit)
    for (start, end), instances in users.items():
        if not any(x.hierarchicalPath == target.hierarchicalPath for x in instances):
            continue
        if not all(contains(manager, start, end, manager.getFullyExpandedLoc(p)) for p in locations):
            continue
        if not all(overrides(x) == signature for x in instances):
            continue
        raw = source_bytes(manager, start.buffer)[start.offset:end.offset]
        if b"`" in raw:
            continue
        file = by_buffer[start.buffer]
        edits[file][start.offset, end.offset] = b"begin end " + cut_text(raw)
        for inst in instances:
            key = inst.definition.name + "$" + inst.hierarchicalPath
            blocked[key] = reason
        return
