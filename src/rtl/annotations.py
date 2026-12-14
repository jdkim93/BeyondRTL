"""Slang syntax coordinates in the exact units handed to read_slang."""
import pyslang as sv


def collect(units, warnings):
    tags = {}
    base = 0
    for i, text in enumerate(units):
        offset = base
        base += len(text.encode()) + 1
        if 'siw_block' not in text and 'siw_group' not in text:
            continue
        tree = sv.syntax.SyntaxTree.fromText(text)
        sm = tree.sourceManager

        def point(loc):
            return [sm.getLineNumber(loc), sm.getColumnNumber(loc)]

        def visit(node):
            attrs = {}
            for group in getattr(node, 'attributes', ()):
                for spec in group.specs:
                    if not isinstance(spec, sv.syntax.SyntaxNode):
                        continue
                    key = spec.name.valueText
                    if key not in ('siw_block', 'siw_group', 'siw_block_id', 'siw_group_id'):
                        continue
                    expr = spec.value.expr if spec.value else None
                    literal = expr and expr.kind.name == 'StringLiteralExpression'
                    value = expr.getFirstToken().valueText.strip() if literal else ''
                    if key == 'siw_block':
                        value = value.lstrip('$')
                    if key in attrs or not value or not value.isprintable():
                        if key.endswith('_id'):
                            raise ValueError(f"Invalid or duplicate {key} in unit{i} at {point(node.sourceRange.start)}")
                        warnings.add(f"Invalid or duplicate {key} in unit{i} at {point(node.sourceRange.start)}")
                        value = None
                    attrs[key] = value
            if not attrs:
                return
            owner = node.parent
            while owner and owner.kind.name != 'ModuleDeclaration':
                owner = owner.parent
            if not owner:
                return
            mod = owner.header.name.valueText
            info = tags.setdefault(mod, dict(blocks=[], signals={}, connections={}, block_ids={}, group_ids={}))
            for category in ('block', 'group'):
                key = f'siw_{category}'
                ident = attrs.get(key + '_id')
                if not ident:
                    continue
                name = attrs.get(key)
                if not name:
                    raise ValueError(f'{mod}: {key}_id requires {key} on the same declaration')
                ids = info[category + '_ids']
                if ids.setdefault(name, ident) != ident:
                    raise ValueError(f'{mod}: conflicting {key}_id for {name}')
            kind = node.kind.name
            block = attrs.get('siw_block')
            if block:
                if kind in ('ContinuousAssign','AlwaysBlock','AlwaysCombBlock','AlwaysFFBlock','AlwaysLatchBlock'):
                    info['blocks'].append((offset + node.sourceRange.start.offset, block))
                else:
                    warnings.add(f'{mod}: unsupported siw_block on {kind}')
            group = attrs.get('siw_group')
            if not group:
                return
            if kind == 'NamedPortConnection' and node.parent.decl:
                inst = node.parent.decl.name.valueText
                info['connections'].setdefault(inst, {})[node.name.valueText] = group
            elif kind == 'ImplicitAnsiPort':
                info['signals'][node.declarator.name.valueText] = group
            elif kind in ('NetDeclaration','DataDeclaration','PortDeclaration') and node.parent == owner:
                for decl in node.declarators:
                    if isinstance(decl, sv.syntax.SyntaxNode):
                        info['signals'][decl.name.valueText] = group
            else:
                warnings.add(f'{mod}: unsupported siw_group on {kind}')
        tree.root.visit(visit)
    return tags
