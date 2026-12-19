"""Lower real boundaries to one connectivity token per element in the analysis copy."""
import pyslang as sv
from boundaries import identifier
from mixed_flow import real_parts


def real_type(t):
    t = t.canonicalType
    if t.isUnpackedArray:
        t = t.arrayElementType.canonicalType
    return t.floatKind.name.lower() if t.isFloating else None


def interface(instance, warnings=None, writers=None):
    body = instance.body
    ports = {}
    signals = {}
    edits = set()

    def replace(node, text):
        if str(node).strip():
            span = node.sourceRange
            edits.add((span.start.offset, span.end.offset, text))

    def expose(sym):
        if sym is None or not real_type(sym.type) or sym.kind.name not in ("Net", "Variable"):
            raise ValueError(f"Unclear real connection in {instance.hierarchicalPath}")
        if sym.syntax.initializer and sym.name not in (writers or {}):
            raise ValueError(f"Initialized real boundary {sym.hierarchicalPath}")
        if warnings is not None and sym.kind.name == "Net" and sym.netType.resolutionFunction:
            warnings.add(f"Real net {sym.hierarchicalPath}: resolver not evaluated, connectivity only")
        dtype = real_type(sym.type)
        signals[identifier(sym.name)] = dtype
        if sym.type.isFloating:
            return ""
        signals.update(dict.fromkeys(real_parts(sym.type, sym.name), dtype))
        dims = sym.syntax.dimensions
        if len(dims) != 1:
            raise ValueError(f"Review real array declaration {sym.hierarchicalPath}")
        dim = dims[0]
        replace(dim, "")
        # Keep parameter expressions so each specialization gets its own range.
        spec = dim.specifier
        if spec.selector.kind.name == "BitSelect":
            return f"[0:({spec})-1] "
        return f"[{spec}] "

    headers = {}
    for p in body:
        if p.kind.name != "Port" or not real_type(p.type):
            continue
        sym = p.internalSymbol
        if p.direction.name not in ("In", "Out") or not sym or sym.name != p.name:
            raise ValueError(f"Unclear real port direction or alias {p.hierarchicalPath}")
        shape = expose(sym)
        ports[p.name] = {"element": signals[p.name]} if shape else signals[p.name]
        node = sym.syntax.parent
        if node.kind.name not in ("ImplicitAnsiPort", "PortDeclaration"):
            raise ValueError(f"Unsupported real declaration {p.hierarchicalPath}")
        header = ("input" if p.direction.name == "In" else "output") + " wire " + shape
        if str(node.header).strip():
            offset = node.header.sourceRange.start.offset
            if headers.setdefault(offset, header) != header:
                raise ValueError(f"Mixed real dimensions in {node}")
            replace(node.header, header)
        else:
            offset = sym.syntax.sourceRange.start.offset
            edits.add((offset, offset, header))

    def child(x):
        if x.kind.name != "Instance":
            return
        for link in x.portConnections:
            if link.port.kind.name != "Port" or not real_type(link.port.type):
                continue
            expr = link.expression
            if expr is not None and expr.kind.name == "Assignment":
                expr = expr.left
            if expr is not None and expr.kind.name == "Conversion" and real_type(expr.operand.type):
                expr = expr.operand
            if expr is not None and expr.kind.name == "ElementSelect" and expr.type.isFloating:
                expr = expr.value
            if expr is None or expr.kind.name != "NamedValue":
                raise ValueError(f"Expected a named real signal on {link.port.hierarchicalPath}")
            sym = expr.symbol
            if sym.name in signals:
                continue
            shape = expose(sym)
            node = sym.syntax.parent
            if node.kind.name != "DataDeclaration":
                raise ValueError(f"Unsupported real interconnect {sym.hierarchicalPath}")
            # A single declaration may declare multiple signals.
            for decl in node.declarators:
                if decl.kind.name == "Declarator":
                    if expose(body.find(decl.name.valueText)) != shape:
                        raise ValueError(f"Mixed real dimensions in {node}")
            replace(node.type, "wire " + shape)
        return sv.ast.VisitAction.Skip

    for s in body:
        if s.kind.name in ("Instance", "InstanceArray", "GenerateBlock", "GenerateBlockArray"):
            s.visit(child)
    return ports, signals, edits
