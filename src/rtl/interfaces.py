"""Identify shared header declarations before flattening include provenance."""
import re
from pathlib import Path
import pyslang as sv


def members(tree):
    root = tree.root
    return root.members if root.kind.name == "CompilationUnit" else [root]


def environment(tree, target):
    # Walk backwards so a referenced alias pulls in earlier aliases too.
    # Include imports, constants and enum declarations conservatively: they
    # can introduce names other than the name on the declaration itself.
    names = set()

    def collect(token):
        names.add(token.valueText)

    lookup = {sv.parsing.TokenKind.Identifier: collect}
    target.visit(lookup_table=lookup)
    context = []
    for n in members(tree):
        if n == target:
            break
        if n.kind.name not in ("ModuleDeclaration", "InterfaceDeclaration",
                               "PackageDeclaration", "EmptyMember"):
            context.append(n)
    relevant = []
    for n in reversed(context):
        if (n.kind.name == "TypedefDeclaration" and n.name.valueText not in names
                and n.type.kind.name in ("LogicType", "BitType", "RegType", "NamedType")):
            continue
        relevant.append(n)
        n.visit(lookup_table=lookup)
    return relevant


def shared_interfaces(trees, compilation):
    groups = {}
    for tree in trees:
        for node in members(tree):
            if node.kind.name == "InterfaceDeclaration":
                groups.setdefault(node.header.name.valueText, []).append((tree, node))
    repeated = {name: items for name, items in groups.items() if len(items) > 1}
    if not repeated:
        return {}
    settings = {}
    for d in compilation.getDefinitions():
        if d.name in repeated and d.syntax:
            loc = d.syntax.sourceRange.start
            settings[loc.buffer.id, loc.offset] = (
                str(d.timeScale), d.defaultNetType.name, d.unconnectedDrive, d.cellDefine,
                d.defaultLifetime)
    removed = {}
    for name, items in repeated.items():
        seen = set()
        for i, (tree, node) in enumerate(items):
            sm = tree.sourceManager
            loc = node.sourceRange.start
            end = node.sourceRange.end
            site = sm.getFullyExpandedLoc(loc)
            source = Path(sm.getFullPath(site.buffer))
            parent = Path(sm.getFullPath(tree.root.getLastToken().location.buffer))
            where = f"{source}:{sm.getLineNumber(site)} (in {parent})"
            origin = (source, loc.offset, end.offset)
            state = settings.get((loc.buffer.id, loc.offset))
            context = environment(tree, node)
            verified = (sm.isIncludedFileLoc(loc) and loc.buffer == end.buffer
                        and not sm.isMacroLoc(loc) and state is not None)
            if i == 0:
                first, original, label = node, origin, where
                scope, defaults, valid = context, state, verified
            elif (valid and verified and origin == original and id(tree) not in seen
                  and defaults == state and first.isEquivalentTo(node)
                  and len(scope) == len(context)
                  and all(a.isEquivalentTo(b) for a, b in zip(scope, context))):
                removed.setdefault(id(tree), {})[name] = node
            else:
                # A global conflict cannot be repaired by black-boxing a module.
                raise RuntimeError(f"Conflicting interface {name}: {label} and {where}. "
                                   "Cannot verify identical header, expanded definition and scope.")
            seen.add(id(tree))
    return removed


def mask_interfaces(text, removed):
    if not removed:
        return text
    expanded = sv.syntax.SyntaxTree.fromText(text)
    raw = bytearray(text.encode())
    found = set()
    for node in members(expanded):
        if node.kind.name != "InterfaceDeclaration":
            continue
        name = node.header.name.valueText
        if name not in removed:
            continue
        if name in found or not node.isEquivalentTo(removed[name]):
            raise RuntimeError(f"Cannot verify expanded interface {name}")
        found.add(name)
        a, b = node.sourceRange.start.offset, node.sourceRange.end.offset
        raw[a:b] = re.sub(rb"[^\r\n]", b" ", raw[a:b])
    if found != set(removed):
        raise RuntimeError("Cannot locate all shared interface declarations after expansion")
    return raw.decode()
