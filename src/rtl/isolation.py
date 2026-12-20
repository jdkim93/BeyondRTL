"""Monotone recovery plan for one selected top. Edits apply to private copies only."""
from collections import Counter, defaultdict
from pathlib import Path
import json
import re
import pyslang as sv
from recovery import cut_text, Unsafe


class ModuleFailure(ValueError):
    def __init__(self, node, reason):
        super().__init__(reason)
        while node and node.kind.name != "ModuleDeclaration":
            node = node.parent
        self.owner = node.header.name.valueText if node else None


class Retry(Exception):
    """Restart elaboration after at least one new cut."""


def modules(tree):
    root = tree.root
    nodes = root.members if root.kind.name == "CompilationUnit" else [root]
    return [n for n in nodes if n.kind.name == "ModuleDeclaration"]


def standalone(tree, node):
    return tree.root == node or (tree.root.kind.name == "CompilationUnit"
                                 and len(tree.root.members) == 1 and tree.root.members[0] == node)


def body_span(n):
    if not n.header.ports or n.endmodule.isMissing:
        raise Unsafe("missing port list or endmodule")
    start = n.header.sourceRange.end
    if n.header.ports.kind.name == "NonAnsiPortList":
        prefix = []
        for m in n.members:
            if m.kind.name not in ("PortDeclaration", "ParameterDeclarationStatement"):
                break
            prefix.append(m)
        if not prefix or any(m.kind.name == "PortDeclaration" for m in n.members[len(prefix):]):
            raise Unsafe("noncontiguous port declarations")
        start = prefix[-1].sourceRange.end
    elif n.header.ports.kind.name != "AnsiPortList":
        raise Unsafe("unknown ports")
    return start, n.endmodule.location


def source_bytes(sm, buf):
    return sm.getSourceText(buf).removesuffix("\0").encode()


def contains(sm, start, end, pos):
    start = sm.getFullyExpandedLoc(start)
    end = sm.getFullyExpandedLoc(end)
    return start.buffer == pos.buffer == end.buffer and start.offset <= pos.offset < end.offset


def expanded_tokens(node):
    tokens = []
    def collect(x):
        if isinstance(x, sv.parsing.Token):
            tokens.append(x.rawText)
    node.visit(collect)
    return tuple(tokens)


def check_includes(tree, buf, changes):
    # Retain macro-only headers in place. Replaying an include that also emits
    # hardware would reintroduce logic into a supposedly empty boundary.
    ranges = [(a, b) for (a, b), data in changes.items() if b"`include" in data]
    if not ranges:
        return
    children = defaultdict(list)
    for inc in tree.getIncludeDirectives():
        if inc.buffer:
            pos = inc.syntax.sourceRange.start
            children[pos.buffer].append((pos.offset, inc.buffer.id))
    pending = [child for offset, child in children[buf] if any(a <= offset < b for a, b in ranges)]
    while pending:
        child = pending.pop()
        cut_text(source_bytes(tree.sourceManager, child), header=True)
        pending.extend(nested for _, nested in children[child])


def reparse(tree, main, file, settings, edits, suffix, removed=(), extra="", changed=()):
    """Apply byte ranges in their own buffers, splicing only edited includes."""
    sm = tree.sourceManager
    includes = {i.buffer.id: i.syntax.sourceRange for i in tree.getIncludeDirectives() if i.buffer}
    # A header can be included more than once. Follow each edited occurrence
    # up to its own directive, leaving unrelated includes to the preprocessor.
    children = defaultdict(list)
    linked = set()
    for buf in edits:
        while buf != main:
            if buf not in includes:
                raise Unsafe("unmapped source buffer")
            if buf in linked:
                break
            linked.add(buf)
            r = includes[buf]
            if r.start.buffer != r.end.buffer or sm.isMacroLoc(r.start):
                raise Unsafe("nonlocal include directive")
            children[r.start.buffer].append(buf)
            buf = r.start.buffer

    def render_buffer(buf):
        raw = bytearray(source_bytes(sm, buf))
        changes = list(edits.get(buf, {}).items())
        for child in children[buf]:
            r = includes[child]
            changes.append(((r.start.offset, r.end.offset), render_buffer(child)))
        previous = len(raw)
        for (a, b), replacement in sorted(changes, reverse=True):
            if not 0 <= a <= b <= previous:
                raise Unsafe("overlapping or invalid source edits")
            raw[a:b] = replacement
            previous = a
        # Moving relative includes or file-sensitive macros can change their meaning.
        if buf != main and re.search(rb"`(?:include|__FILE__|__LINE__)\b", raw):
            raise Unsafe("location-dependent include")
        return raw

    # A request can repair the same file more than once. Slang requires a
    # distinct virtual path for every private version in one source manager.
    path = str(file) + suffix
    # Some virtual Windows paths are assigned but not reported by isCached.
    assigned = {sm.getFullPath(b) for b in sm.getAllBuffers() if sm.getFullPath(b)}
    while sm.isCached(path) or Path(path) in assigned:
        path += suffix
    source = sm.assignText(path, render_buffer(main).decode() + extra)
    repaired = sv.syntax.SyntaxTree.fromBuffer(source, sm, settings)
    expected = Counter(n.header.name.valueText for n in modules(tree))
    expected.subtract(removed)
    actual = Counter(n.header.name.valueText for n in modules(repaired))
    if expected - actual or (not extra and expected != actual):
        raise Unsafe("repair lost a module declaration")
    if any(b"`" in data for ranges in edits.values() for data in ranges.values()):
        def unaffected(t):
            return [expanded_tokens(n.header if n.header.name.valueText in changed else n)
                    for n in modules(t) if n.header.name.valueText in expected
                    and n.header.name.valueText not in removed]
        if unaffected(tree) != unaffected(repaired):
            raise Unsafe("Preprocessor side effect: expanded interface or sibling changed")
    return repaired, source.id


def module_edits(raw, node, drop=False, sm=None):
    start, stop = node.sourceRange.start, node.sourceRange.end
    if sm is not None:
        start = sm.getFullyExpandedLoc(start)
    if drop:
        a, b = start.offset, stop.offset
    else:
        left, right = body_span(node)
        if left.buffer != start.buffer or right.buffer != start.buffer:
            raise Unsafe("cross-file body")
        a, b = left.offset, right.offset
    if (start.buffer != stop.buffer or node.endmodule.isMissing or not 0 <= a <= b <= len(raw)
            or raw[node.endmodule.location.offset:node.endmodule.location.offset+9] != b"endmodule"):
        raise Unsafe("Invalid module extent")
    changes = {(a, b): cut_text(raw[a:b])}
    if not drop:
        changes[start.offset, start.offset] = b"(* blackbox *) "
    return changes


class Plan:
    def __init__(self, top):
        self.top = top
        self.level = {}  # absent -> declared interface -> inferred interface -> parent
        self.notes = {}
        self.parents = defaultdict(set)
        self.active_parents = defaultdict(set)
        self.paths = {}
        self.settings = None
        self.index = None
        self.inactive = {}
        self.steps = 0
        self.escalated = set()
        self.linked = set()
        self.patched = {}
        self.base_buffers = {}
        self.aliases = {}
        self.blocked = {}

    def record(self, name, reason):
        prior = self.notes.get(name, "")
        if not prior:
            self.notes[name] = reason
        elif reason not in prior:
            self.notes[name] = f"{prior}. Isolation escalated: {reason}"
        return self.notes[name]

    def advance(self, issues):
        pending = list(issues)
        seen = set()
        changed = False
        while pending:
            name, level, reason = pending.pop()
            if name in seen:
                continue
            seen.add(name)
            if name == self.top:
                level = 1
            elif level > 2:
                self.escalated.add(name)
                cause = self.record(name, reason)
                for parent in self.active_parents.get(name) or self.parents[name] or {self.top}:
                    pending.append((parent, self.level.get(parent, 0) + 1,
                                    f"{cause}. Isolation escalated: {name} -> {parent}"))
                continue
            if level <= self.level.get(name, 0):
                continue
            self.level[name] = level
            self.record(name, reason)
            changed = True
        if not changed:
            raise Unsafe("no new RTL boundary")
        self.steps += 1
        if self.steps >= 64:
            self.level[self.top] = 1
            self.record(self.top, "Recovery pass limit reached")
        raise Retry()

    def escalate(self, name, reason):
        self.advance([(name, self.level.get(name, 0) + 1, reason)])

    def remember(self, root):
        self.paths.clear()
        self.active_parents.clear()
        def instance(n):
            if n.kind.name == "Instance" and not (n.parentScope and n.parentScope.isUninstantiated):
                self.paths[n.hierarchicalPath] = n.definition.name
                parent = n.parentScope.containingInstance if n.parentScope else None
                if parent:
                    self.active_parents[n.definition.name].add(parent.parentInstance.definition.name)
        root.visit(instance)

    def failure(self, error):
        message = str(error)
        for token in re.findall(r"[\w$]+(?:\[\d+\]|\.[\w$]+)*", message):
            while token:
                if token in self.paths:
                    self.escalate(self.paths[token], message[:400])
                token = token.rpartition(".")[0]
        self.escalate(self.top, message[:400])

    def render(self, tree, buf, file, settings):
        sm = tree.sourceManager
        changes = []
        if not self.level:
            return tree, buf
        for n in modules(tree):
            name = n.header.name.valueText
            def link(x):
                if isinstance(x, sv.syntax.SyntaxNode) and x.kind.name == "HierarchyInstantiation":
                    self.parents[x.type.valueText].add(name)
            if file not in self.linked:
                n.visit(lookup_table={sv.syntax.SyntaxKind.HierarchyInstantiation: link})
            if name in self.level and name not in self.escalated:
                changes.append((n, name))
        self.linked.add(file)
        if not changes:
            return tree, buf
        edits, removed = defaultdict(dict), []
        for n, name in reversed(changes):
            try:
                owner = sm.getFullyExpandedLoc(n.sourceRange.start).buffer
                raw = source_bytes(sm, owner)
                if self.level[name] == 2 and n.endmodule.isMissing and standalone(tree, n):
                    # A truncated standalone child has no reliable end offset.
                    local = {(0, len(raw)): cut_text(raw)}
                else:
                    local = module_edits(raw, n, self.level[name] == 2, sm)
                check_includes(tree, owner, local)
                edits[owner].update(local)
                if self.level[name] == 2:
                    removed.append(name)
            except Unsafe as e:
                if name == self.top:
                    raise
                self.escalate(name, str(e))
        return reparse(tree, buf, file, settings, edits, ".repair", removed,
                       changed={name for _, name in changes})

    def diagnostics(self, trees, sources, errors):
        issues = {}
        for d in errors:
            for tree, file in zip(trees, sources):
                sm = tree.sourceManager
                pos = sm.getFullyExpandedLoc(d.location)
                for n in modules(tree):
                    if not (contains(sm, n.sourceRange.start, n.sourceRange.end, pos) or
                            (n.endmodule.isMissing and standalone(tree, n)
                             and sm.getFullyExpandedLoc(n.sourceRange.start).buffer == pos.buffer)):
                        continue
                    path = sm.getFullPath(pos.buffer) if sm.isIncludedFileLoc(pos) else file
                    where = f"{path}:{sm.getLineNumber(pos)}"
                    name = n.header.name.valueText
                    if str(d.code) in ("DiagCode(PortDoesNotExist)", "DiagCode(TooManyPortConnections)"):
                        # A named binding error is reported at the parent call site.
                        # Discard only the incompatible callee definition.
                        callees = []
                        def binding(x):
                            if (isinstance(x, sv.syntax.SyntaxNode) and x.kind.name == "HierarchyInstantiation"
                                    and contains(sm, x.sourceRange.start, x.sourceRange.end, pos)):
                                callees.append(x.type.valueText)
                        n.visit(binding)
                        if len(callees) == 1 and callees[0] != self.top:
                            issues[callees[0]] = (2, f"{where} {d.code}")
                            continue
                    if n.endmodule.isMissing:
                        if standalone(tree, n) and name != self.top:
                            issues[name] = (2, f"{where} truncated module")
                        continue
                    try:
                        start, end = body_span(n)
                        inside = contains(sm, start, end, pos)
                    except Unsafe:
                        inside = False
                    if name == self.top and not inside:
                        continue
                    level = max(self.level.get(name, 0) + 1, 1 if inside else 2)
                    reason = f"{where} {d.code}"
                    if level > issues.get(name, (0, ""))[0]:
                        issues[name] = (level, reason)
        if issues:
            # A child error may cause cascading parent diagnostics. Recheck
            # the ancestors after all independent leaves have been repaired.
            parents, todo = set(), list(issues)
            while todo:
                for parent in self.active_parents.get(todo.pop(), ()):
                    if parent not in parents:
                        parents.add(parent)
                        todo.append(parent)
            leaves = issues.keys() - parents
            self.advance([(name, *issues[name]) for name in sorted(leaves or issues)])

    def report(self, warnings, stopped):
        for key, reason in self.blocked.items():
            stopped.add(key)
            ty, _, path = key.partition("$")
            warnings.add(f"Black box {ty}: {path} (declared ports). {reason}. Internal Trace disabled")
        for alias, (ty, path, reason) in self.aliases.items():
            stopped.add(alias)
            warnings.add(f"Black box {ty}: {path} (declared ports). {reason}. Internal Trace disabled")
        for name, level in self.level.items():
            if name == self.top or name in self.escalated:
                continue
            stopped.add(name)
            method = "inferred pins from parent" if level == 2 else "declared ports"
            warnings.add(f"Black box {name}: {self.notes[name]} ({method}). Internal Trace disabled")


def mask_units(texts, names):
    """Apply a trial or committed module cut without touching the input files."""
    result, found = [], set()
    for text in texts:
        raw = bytearray(text.encode())
        tree = sv.syntax.SyntaxTree.fromText(text)
        for n in reversed(modules(tree)):
            name = n.header.name.valueText
            if name in names:
                if name in found:
                    raise Unsafe("duplicate definition")
                for (a, b), replacement in sorted(module_edits(raw, n).items(), reverse=True):
                    raw[a:b] = replacement
                found.add(name)
        result.append(raw.decode())
    if found != set(names):
        raise Unsafe("missing definition for module cut")
    return result


def candidates(texts, selected):
    """Only probe reachable, independently replaceable source definitions."""
    from units import compile_units, active_edges, bottom_up
    try:
        comp, _, trees = compile_units(texts, selected)
    except ValueError:
        return []
    order = bottom_up(active_edges(comp.getRoot()))
    eligible = set()
    for tree in trees:
        for n in modules(tree):
            name = n.header.name.valueText
            if name.startswith(("SIW_", "siw_region_")) or "blackbox" in str(n.header):
                continue
            try:
                a, b = body_span(n)
                if a.offset < b.offset:
                    eligible.add(name)
            except Unsafe:
                pass
    return [name for name in order if name != selected and name in eligible]


if __name__ == "__main__":
    # The Rust worker runs each probe through its cancellable Yosys launcher.
    import sys
    request = json.loads(Path("probe.json").read_text(encoding="utf8"))
    units = [Path(f"unit{i}.sv").read_bytes().decode() for i in range(request["count"])]
    if "mask" not in request:
        print(json.dumps(candidates(units, request["top"])))
    else:
        try:
            trial = mask_units(units, request["mask"])
        except Unsafe as exc:
            print(f"Cannot isolate {request['mask']}: {exc}", file=sys.stderr)
            sys.exit(2)
        for i, text in enumerate(trial):
            Path(f"probe{i}.sv").write_bytes(text.encode())
        print("[]")


def partial_top(file, name, reason, stopped, settings, port_types=None):
    """Keep independently verifiable explicit ANSI ports if the header is damaged."""
    from boundaries import identifier, port, stub
    manager = sv.SourceManager()
    tree = sv.syntax.SyntaxTree.fromFile(str(file), manager, settings)
    found = [n for n in modules(tree) if n.header.name.valueText == name and not (n.endmodule.isMissing and n.header.semi.isMissing)]
    if len(found) != 1:
        raise reason
    n = found[0]
    declarations = {}
    real = {}
    ports = n.header.ports
    if ports and ports.kind.name == "AnsiPortList":
        for slot in ports.ports:
            if slot.kind.name != "ImplicitAnsiPort":
                continue
            # Never import Slang's error types or guess missing widths/directions.
            floating = re.fullmatch(
                r"\s*(input|output)\s+(?:(?:wire|var)\s+)?(real|shortreal|realtime)\s+"
                r"([A-Za-z_]\w*)\s*(?:\[\s*(-?\d+)\s*(?::\s*(-?\d+)\s*)?\])?\s*",
                str(slot), re.ASCII)
            if floating:
                direction, dtype, key, left, right = floating.groups()
                shape = ""
                if left is not None:
                    if right is None:
                        if int(left) < 1:
                            continue
                        left, right = 0, int(left) - 1
                    if abs(int(left) - int(right)) >= 4096:
                        continue
                    shape = f"[{left}:{right}] "
                real[key] = {"element": dtype} if shape else dtype
                declarations[key] = (f"{direction} wire {shape}{key}"
                                     if key not in declarations else None)
                continue
            match = re.fullmatch(r"\s*(input|output|inout)\s+(?:(?:wire|reg|logic|signed|unsigned)\s+)*"
                                 r"(?:\[\s*(\d+)\s*:\s*(\d+)\s*\]\s*)?([A-Za-z_]\w*)\s*",
                                 str(slot), re.ASCII)
            if not match:
                continue
            direction, left, right, key = match.groups()
            size = abs(int(left or 0) - int(right or 0)) + 1
            if size <= 65535:
                declarations[key] = port(direction, key, size) if key not in declarations else None
    args = [k for k, v in declarations.items() if v]
    pins = [declarations[k] for k in args]
    ty = "SIW_failed_top_" + identifier(name)
    if real and port_types is not None:
        port_types[name] = port_types[ty] = {k: real[k] for k in args if k in real}
    inst = "blocked_top"
    while inst in args:
        inst += "_"
    stopped.add(ty)
    warning = f"Black box {ty}: entire top {name} isolated. Partial interface ({len(args)} explicit pins). {str(reason).splitlines()[0][:400]}. Internal Trace disabled"
    return [name], [stub(ty, pins), f"module {name}({', '.join(pins)}); {ty} {inst}({', '.join(args)}); endmodule"], [warning]
