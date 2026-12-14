"""Lower scalar real boundaries to indivisible connectivity tokens in the analysis copy."""
import pyslang as sv
from boundaries import identifier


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
        if sym is None or not sym.type.isFloating or sym.kind.name not in ("Net", "Variable"):
            raise ValueError(f"Unclear real connection in {instance.hierarchicalPath}")
        if sym.syntax.initializer and sym.name not in (writers or {}):
            raise ValueError(f"Initialized real boundary {sym.hierarchicalPath}")
        if warnings is not None and sym.kind.name == "Net" and sym.netType.resolutionFunction:
            warnings.add(f"Real net {sym.hierarchicalPath}: resolver not evaluated, connectivity only")
        dtype = sym.type.canonicalType.floatKind.name.lower()
        signals[identifier(sym.name)] = dtype
        return dtype

    for p in body:
        if p.kind.name != "Port" or not p.type.isFloating:
            continue
        sym = p.internalSymbol
        if p.direction.name not in ("In", "Out") or not sym or sym.name != p.name:
            raise ValueError(f"Unclear real port direction or alias {p.hierarchicalPath}")
        ports[p.name] = expose(sym)
        node = sym.syntax.parent
        if node.kind.name not in ("ImplicitAnsiPort", "PortDeclaration"):
            raise ValueError(f"Unsupported real declaration {p.hierarchicalPath}")
        replace(node.header, ("input" if p.direction.name == "In" else "output") + " wire ")

    def child(x):
        if x.kind.name != "Instance":
            return
        for link in x.portConnections:
            if link.port.kind.name != "Port" or not link.port.type.isFloating:
                continue
            expr = link.expression
            if expr is not None and expr.kind.name == "Assignment":
                expr = expr.left
            if expr is None or expr.kind.name != "NamedValue":
                raise ValueError(f"Expected a named real signal on {link.port.hierarchicalPath}")
            sym = expr.symbol
            if sym.name in signals:
                continue
            expose(sym)
            node = sym.syntax.parent
            if node.kind.name != "DataDeclaration":
                raise ValueError(f"Unsupported real interconnect {sym.hierarchicalPath}")
            # A single declaration may declare multiple signals.
            for decl in node.declarators:
                if decl.kind.name == "Declarator":
                    expose(body.find(decl.name.valueText))
            replace(node.type, "wire ")
        return sv.ast.VisitAction.Skip

    for s in body:
        if s.kind.name in ("Instance", "InstanceArray", "GenerateBlock", "GenerateBlockArray"):
            s.visit(child)
    return ports, signals, edits
