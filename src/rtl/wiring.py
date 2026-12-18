"""Elaborated, occurrence-local port connections, independent of cell optimization."""
import pyslang as sv


def _constant(expr):
    value = expr.constant
    if value is None or value.hasUnknown():
        return None
    return int(value.value)


def signal_lanes(expr):
    """Return symbol slices in increasing lane order. Leave operators to Yosys."""
    kind = expr.kind.name
    if kind == 'NamedValue':
        if expr.symbol.kind.name in ('Variable', 'Net') and expr.type.isIntegral:
            return [(expr.symbol.hierarchicalPath, 0, expr.type.bitWidth)]
    elif kind == 'Conversion' and expr.type.bitWidth == expr.operand.type.bitWidth:
        return signal_lanes(expr.operand)
    elif kind == 'Concatenation':
        parts = [signal_lanes(x) for x in reversed(expr.operands)]
        if all(parts):
            return [v for part in parts for v in part]
    elif kind in ('RangeSelect','ElementSelect'):
        base = expr.value
        if not base.type.hasFixedRange:
            return None
        bounds = base.type.fixedRange
        packed = base.type.isIntegral
        if not packed and (not base.type.isUnpackedArray or kind != 'ElementSelect'):
            return None
        # Slang counts packed bits from the right and unpacked elements
        # from the left. Each outer index spans a whole inner element.
        stride, rem = divmod(base.type.bitstreamWidth, bounds.width)
        width = expr.type.bitstreamWidth
        if rem or not stride or not width or width % stride:
            return None
        if kind == 'ElementSelect':
            right = _constant(expr.selector)
        elif expr.selectionKind.name == 'Simple':
            right = _constant(expr.right)
        else:
            start = _constant(expr.left)
            if start is None:
                return None
            count = width // stride
            low = start if expr.selectionKind.name == 'IndexedUp' else start-count+1
            right = low if bounds.isDescending else low+count-1
        if right is None or not bounds.containsPoint(right):
            return None
        index = bounds.translateIndex(right) if packed else abs(right - bounds.left)
        offset = index * stride
        if base.kind.name == 'NamedValue' and base.symbol.kind.name in ('Net','Variable'):
            lanes = [(base.symbol.hierarchicalPath, 0, base.type.bitstreamWidth)]
        else:
            lanes = signal_lanes(base)
        if lanes and len(lanes) == 1 and offset + width <= lanes[0][2]:
            name, start, _ = lanes[0]
            return [(name, start + offset, width)]
    return None


def _members(body):
    for sym in body:
        kind = sym.kind.name
        if kind in ('GenerateBlock','GenerateBlockArray','InstanceArray'):
            if not sym.isUninstantiated:
                yield from _members(sym)
        elif kind in ('Port','Instance','ContinuousAssign'):
            yield sym


def _sheet(instance, regions):
    drivers, sinks, aliases, children, ports = {}, [], {}, {}, {}
    slices = {}

    def endpoint(output, cell, port, lanes):
        offset = 0
        for name, start, width in lanes or ():
            if output:
                drivers.setdefault(name, []).append((start,start+width,cell,port,offset))
            else:
                sinks.append((cell,port,offset,name,start,width))
            offset += width

    for sym in _members(instance.body):
        kind = sym.kind.name
        if kind == 'Port':
            if sym.direction.name not in ('In','Out') or not sym.type.isIntegral:
                continue
            ports[sym.name] = (sym.direction.name=='Out',sym.type.bitWidth)
            signal = sym.internalSymbol
            if signal and signal.type.bitWidth == sym.type.bitWidth:
                endpoint(sym.direction.name=='In','',sym.name,
                         [(signal.hierarchicalPath,0,sym.type.bitWidth)])
        elif kind == 'Instance':
            child = sym.hierarchicalPath[len(instance.hierarchicalPath)+1:]
            children[child] = sym.definition.name
            for c in sym.portConnections:
                e = c.expression
                if e is None or c.port.kind.name != 'Port' or c.port.direction.name not in ('In','Out'):
                    continue
                if e.kind.name == 'Assignment':
                    e = e.left
                if e.type.isIntegral and e.type.bitWidth == c.port.type.bitWidth:
                    lanes = signal_lanes(e)
                    endpoint(c.port.direction.name=='Out',child,c.port.name,lanes)
                    # Recover original indices even for genvar-dependent ports
                    # and for slices that projection later splits at fanouts.
                    if (sym.definition.name in regions and '[' in c.port.name
                            and e.kind.name in ('ElementSelect', 'RangeSelect') and lanes):
                        _, offset, _ = lanes[0]
                        bounds = e.value.type.fixedRange
                        step = 1 if bounds.isDescending else -1
                        right = bounds.right + step * offset
                        slices.setdefault(child, {})[c.port.name] = (e.value.symbol.name, right, step)
        elif kind=='ContinuousAssign':
            expr = sym.assignment
            if expr.kind.name!='Assignment' or expr.left.type.bitWidth!=expr.right.type.bitWidth:
                continue
            left, right = signal_lanes(expr.left), signal_lanes(expr.right)
            if left and right and len(left)==len(right)==1:
                dst, lo, width = left[0]
                src, base, _ = right[0]
                aliases.setdefault(dst,[]).append((lo,lo+width,src,base))

    links = []
    for cell, port, offset, net, start, width in sinks:
        # Resolve wire aliases only when each interval has exactly one source.
        todo = [(net,start,start+width,offset,frozenset())]
        while todo:
            name,a,b,index,visited = todo.pop()
            if name in visited:
                continue
            spans = [v for v in (*drivers.get(name,()), *aliases.get(name,())) if v[0]<b and a<v[1]]
            spans.sort()
            if any(x[1]>y[0] for x,y in zip(spans,spans[1:])):
                continue
            for item in spans:
                lo,hi = max(a,item[0]),min(b,item[1])
                if len(item)==4:
                    pos = item[3]+lo-item[0]
                    todo.append((item[2],pos,pos+hi-lo,index+lo-a,visited|{name}))
                else:
                    links.append(((item[2],item[3],item[4]+lo-item[0]),(cell,port,index+lo-a),hi-lo))
    return dict(ports=ports,children=children,links=links,slices=slices)


def collect(units, top, regions, plan=None):
    if not top:
        return {}
    opts = sv.ast.CompilationOptions()
    opts.defaultTimeScale = sv.TimeScale.fromString("1ns/1ps")
    opts.topModules = {top}
    opts.flags |= sv.ast.CompilationFlags.DisableInstanceCaching
    tree = sv.syntax.SyntaxTree.fromText('\n'.join(units))
    comp = sv.ast.Compilation(sv.Bag([opts]))
    comp.addSyntaxTree(tree)
    root = comp.getRoot()
    errors = [d for d in comp.getAllDiagnostics() if d.isError()]
    if errors:
        if plan is not None:
            plan.diagnostics([tree], ["expanded RTL"], errors)
        raise ValueError(sv.DiagnosticEngine.reportAll(tree.sourceManager, errors))
    sheets = {}

    def visit(inst):
        if inst.definition.name in regions:
            return
        sheets[inst.hierarchicalPath] = _sheet(inst, regions)
        for sym in _members(inst.body):
            if sym.kind.name == 'Instance':
                visit(sym)
    for inst in root.topInstances:
        visit(inst)
    return sheets
