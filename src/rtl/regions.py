"""Slang-owned logic boundaries in the import copy, before digital optimization."""
from collections import defaultdict
import re
import pyslang as sv
from wiring import signal_lanes


def _span(node):
    return node.sourceRange.start.offset, node.sourceRange.end.offset


def _identifier(name):
    if not re.fullmatch(r"[a-zA-Z_][a-zA-Z0-9_$]*", name):
        raise ValueError(f"unsupported escaped identifier {name!r}")
    return name


class BusAccess:
    """Offsets are relative to the packed vector's rightmost bit."""

    def __init__(self, bounds):
        self.bounds = bounds
        self.reads = {}
        self.written = 0
        self.dynamic_write = False

    def record(self, expr, write):
        lanes = signal_lanes(expr)
        if lanes:
            _, start, width = lanes[0]
            mask = ((1 << width) - 1) << start
        else:
            # A variable read may select any lane. A variable write does
            # not establish ownership of every lane in the parent.
            mask = (1 << self.bounds.width) - 1
            if write:
                self.dynamic_write = True
        if write:
            self.written |= mask
        else:
            self.reads[str(expr.syntax).strip()] = mask

    def inputs(self, name):
        if self.dynamic_write:
            raise ValueError(f"cannot isolate dynamic write to {name}")
        # Only flat packed selects participate in this transformation.
        # A member access on a struct uses the existing field routing.
        if not self.written:
            return []
        external = 0
        for mask in self.reads.values():
            external |= mask & ~self.written
        step = 1 if self.bounds.isDescending else -1
        result = []
        while external:
            # Take one contiguous run, starting with the lowest set bit.
            start = (external & -external).bit_length() - 1
            bits = external >> start
            width = (bits ^ (bits + 1)).bit_length() - 1
            right = self.bounds.right + step * start
            left = right + step * (width - 1)
            result.append(f'{name}[{right}]' if width == 1 else f'{name}[{left}:{right}]')
            external &= ~(((1 << width) - 1) << start)
        return result


class Region:
    """Statements with the same tag in the same elaborated lexical scope."""

    def __init__(self, name):
        self.name = name
        self.statements = set()
        self.signals = set()
        self.writes = defaultdict(set)
        self.parameters = set()
        self.functions = {}
        self.types = set()
        self.modport_reads = {}
        self.access = defaultdict(dict)
        self.selected = set()

    def visit_statement(self, node):
        # One source span can elaborate with different genvars or parameters.
        self.occurrence = node.hierarchicalPath
        self.selected.clear()
        node.visit(self.inspect)

    def bus_access(self, expr, write=False):
        base = expr if expr.kind.name == 'NamedValue' else expr.value
        if base.kind.name != 'NamedValue' or base.symbol.kind.name not in ('Net', 'Variable'):
            return
        typ = base.type
        if (base.symbol.parentScope.isProceduralContext or not typ.isIntegral
                or not typ.hasFixedRange or typ.fixedRange.width != typ.bitWidth):
            return
        # Slang visits the selected base next. It is not a full-bus read.
        if expr is not base:
            self.selected.add(_span(base))
        elif not write and _span(base) in self.selected:
            return
        by_path = self.access[base.symbol.name]
        if self.occurrence not in by_path:
            by_path[self.occurrence] = BusAccess(typ.fixedRange)
        by_path[self.occurrence].record(expr, write)

    def external_inputs(self, name):
        accesses = list(self.access[name].values())
        if not accesses:
            return []
        layouts = [a.inputs(name) for a in accesses]
        if all(layout == layouts[0] for layout in layouts):
            return layouts[0]
        # For a repeated generate body, retain the original symbolic select
        # only if it denotes exactly the external lanes in every occurrence.
        def symbolic(a):
            refs = []
            seen = 0
            for ref, mask in a.reads.items():
                if not mask & ~a.written:
                    continue
                if mask & (seen | a.written):
                    raise ValueError(f"ambiguous generated read of {name}")
                refs.append(ref)
                seen |= mask
            return refs
        refs = symbolic(accesses[0])
        if any(symbolic(a) != refs for a in accesses[1:]):
            raise ValueError(f"inconsistent generated reads of {name}")
        return refs

    def target(self, expr):
        if expr.kind.name == 'Concatenation':
            for part in expr.operands:
                self.target(part)
            return
        base = expr
        while base.kind.name in ('RangeSelect', 'ElementSelect', 'MemberAccess'):
            base = base.value
        if base.kind.name != 'NamedValue':
            raise ValueError(f"unsupported assignment target {expr.syntax}")
        sym = base.symbol
        if sym.parentScope.isProceduralContext:
            return
        if sym.kind.name not in ('Net', 'Variable'):
            raise ValueError(f"unsupported output {sym.name}")
        name = _identifier(sym.name)
        if expr.kind.name in ('NamedValue', 'RangeSelect', 'ElementSelect'):
            self.bus_access(expr, True)
        self.writes[name].add(str(expr.syntax).strip() if base != expr else name)

    def inspect(self, node):
        kind = node.kind.name
        if kind == 'Assignment':
            self.target(node.left)
        elif kind in ('RangeSelect', 'ElementSelect'):
            self.bus_access(node)
        elif kind == 'HierarchicalValue':
            ref = str(node.syntax).strip()
            if node.symbol.kind.name != 'ModportPort' or not re.fullmatch(
                    r'[a-zA-Z_]\w*\.[a-zA-Z_]\w*', ref):
                raise ValueError(f"cross-scope reference {node.syntax}")
            self.modport_reads[_span(node)] = ref
        elif kind == 'NamedValue':
            sym = node.symbol
            if sym.parentScope.isProceduralContext:
                return
            if sym.kind.name in ('Net', 'Variable'):
                self.signals.add(_identifier(sym.name))
                self.bus_access(node)
            elif sym.kind.name == 'Parameter' and '::' not in sym.hierarchicalPath:
                self.parameters.add(_identifier(sym.name))
        elif kind == 'Call' and not node.isSystemCall:
            func = node.subroutine
            if not func.syntax or func.subroutineKind.name != 'Function':
                raise ValueError(f"unsupported subroutine {func.name}")
            if func.name not in self.functions and '::' not in func.hierarchicalPath:
                self.functions[func.name] = str(func.syntax)
                func.visit(self.inspect)

    def render(self, key, raw):
        if not self.writes:
            raise ValueError("no module-level result")
        def statement(a, b):
            text = raw[a:b]
            for (i, j), ref in sorted(self.modport_reads.items(), reverse=True):
                if a <= i < j <= b:
                    text = text[:i-a] + f'\\{ref} '.encode() + text[j-a:]
            return text.decode()
        body = '\n'.join(statement(a,b) for a,b in sorted(self.statements))
        body = '\n'.join([*self.functions.values(), body])
        ports, args, params, bindings, routes, feeds = [], [], [], [], [], []
        for index, name in enumerate(sorted(self.signals | self.writes.keys())):
            typ = f'{key}_T{index}'
            params.append(f'parameter type {typ}=logic')
            bindings.append(f'.{typ}(type({name}))')
            direction = 'output' if name in self.writes else 'input'
            ports.append(f'{direction} var {typ} {name}')
            actual = name
            # Route only the slices driven in this generate iteration. Connecting
            # the entire output bus here would invent additional drivers.
            if name in self.writes and name not in self.writes[name]:
                for part, ref in enumerate(self.external_inputs(name)):
                    port = '\\' + re.sub(r'\s+', '', ref) + ' '
                    t = f'{key}_R{index}_{part}'
                    params.append(f'parameter type {t}=logic')
                    bindings.append(f'.{t}(type({ref}))')
                    ports.append(f'input var {t} {port}')
                    args.append(f'.{port}({ref})')
                    feeds.append(f'assign {ref}={port};')
                actual = f'{key}_part{index}'
                routes.append(f'wire type({name}) {actual};')
                for lhs in sorted(self.writes[name]):
                    if not lhs.startswith(name):
                        raise ValueError(f"unsupported partial write {lhs}")
                    routes.append(f'assign {lhs}={actual}{lhs[len(name):]};')
            args.append(f'.{name}({actual})')
        for index, ref in enumerate(sorted(set(self.modport_reads.values()))):
            typ = f'{key}_M{index}'
            params.append(f'parameter type {typ}=logic')
            bindings.append(f'.{typ}(type({ref}))')
            ports.append(f'input var {typ} \\{ref} ')
            args.append(f'.\\{ref} ({ref})')
        for name in sorted(self.parameters):
            params.append(f'parameter {name}=0')
            bindings.append(f'.{name}({name})')
        for name in sorted(self.types):
            if re.search(r'\b' + re.escape(name) + r'\b', body):
                params.append(f'parameter type {name}=logic')
                bindings.append(f'.{name}({name})')
        header = f"module {key} #({','.join(params)})({','.join(ports)});"
        call = f"{key} #({','.join(bindings)}) {key}_inst({','.join(args)});"
        return ' '.join([*routes,call]), f"{header}\n{' '.join(feeds)}\n{body}\nendmodule\n"


def prepare(units, top, tags, warnings):
    """Batch all boundaries into the same read_slang invocation."""
    marked = {offset: name for info in tags.values() for offset, name in info.pop('blocks')}
    if not marked:
        return units, {}
    source = '\n'.join(units)
    raw = source.encode()
    tree = sv.syntax.SyntaxTree.fromText(source)
    options = sv.ast.CompilationOptions()
    options.defaultTimeScale = sv.TimeScale.fromString("1ns/1ps")
    options.topModules = {top}
    options.flags |= sv.ast.CompilationFlags.DisableInstanceCaching
    comp = sv.ast.Compilation(sv.Bag([options]))
    comp.addSyntaxTree(tree)
    root = comp.getRoot()
    errors = [d for d in comp.getAllDiagnostics() if d.isError()]
    if errors:
        raise ValueError(sv.DiagnosticEngine.reportAll(tree.sourceManager, errors))
    plans = {}
    skipped = set()
    seen = set()

    def inspect(node):
        if node.kind.name not in ('ContinuousAssign','ProceduralBlock') or not node.syntax:
            return
        syntax = node.syntax.parent if node.kind.name == 'ContinuousAssign' else node.syntax
        start, end = _span(syntax)
        name = marked.get(start)
        if name is None:
            return
        seen.add(start)
        parent = syntax.parent
        scope = _span(parent) if parent.kind.name in ('ModuleDeclaration','GenerateBlock','GenerateRegion') else (start,end)
        region = plans.setdefault((scope,name), Region(name))
        region.statements.add((start,end))
        try:
            region.visit_statement(node)
            for item in node.parentScope.containingInstance:
                if item.kind.name=='TypeAlias':
                    region.types.add(item.name)
        except ValueError as error:
            skipped.add((scope,name))
            warnings.add(f"siw_block {name}: {error}. Preserved ungrouped RTL")

    root.visit(inspect)
    for start in marked.keys()-seen:
        warnings.add(f"siw_block {marked[start]} is inactive or unavailable after elaboration")
    edits, modules, owners = {}, [], {}
    prefix = 'siw_region_'
    while prefix in source:
        prefix += '_'
    for index, (identity, region) in enumerate(plans.items()):
        if identity in skipped:
            continue
        key = f'{prefix}{index}'
        try:
            call, module = region.render(key, raw)
        except ValueError as error:
            warnings.add(f"siw_block {region.name}: {error}. Preserved ungrouped RTL")
            continue
        owners[key] = region.name
        modules.append(module)
        for pos, span in enumerate(sorted(region.statements)):
            a,b = span
            edits[span] = (call if pos==0 else '') + '\n'*raw[a:b].count(b'\n')
    # Preserve unit numbering and line positions for untagged source navigation.
    output, base = [], 0
    for unit in units:
        data = unit.encode()
        end = base+len(data)
        for (a,b), value in sorted(edits.items(),reverse=True):
            if base<=a<b<=end:
                data = data[:a-base] + value.encode() + data[b-base:]
        output.append(data.decode())
        base = end+1
    return output+modules, owners
