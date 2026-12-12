"""Run from any directory with SiW pyslang. No synthesis or application writes."""
import json
import sys
from collections import Counter, defaultdict
from pathlib import Path

import pyslang as sv

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
DATA = ROOT / "tests/fixtures/slang/mixed.json"
sys.path.insert(0, str(ROOT / "src/rtl"))
import analog
import boundaries

A = sv.analysis
FLAGS = (A.AnalysisFlags.InlineContAssignFunctionReads |
         A.AnalysisFlags.AlwaysStarUsesLSPs | A.AnalysisFlags.ContAssignUsesLSPs)


class Design:
    def __init__(self, source, flags=FLAGS, missing=False, cache=True):
        self.tree = sv.syntax.SyntaxTree.fromText(source)
        opt = sv.ast.CompilationOptions()
        if not cache:
            opt.flags |= sv.ast.CompilationFlags.DisableInstanceCaching
        self.c = sv.ast.Compilation(sv.Bag([opt]))
        self.c.addSyntaxTree(self.tree)
        self.top = self.c.getRoot().topInstances[0]
        self.body = self.top.body
        errors = [str(d.code) for d in self.c.getAllDiagnostics() if d.isError()]
        if missing:
            errors = [d for d in errors if d != 'DiagCode(UnknownModule)']
        assert not errors, errors
        options = A.AnalysisOptions()
        options.flags = flags
        self.manager = A.AnalysisManager(options)
        self.manager.analyze(self.c)
        self.procs = self.manager.getAnalyzedScope(self.body).procedures
        self.inputs = {s.name for s in self.body if s.kind.name == 'Port' and s.direction.name == 'In'}
        self.names = {s.name for s in self.body if s.kind.name in ('Variable', 'Net')}

    def report(self):
        return dict(procedures=[dict(
            kind=p.analyzedSymbol.kind.name,
            reads=sorted((v.symbol.name, v.bitRange) for v in p.readSet),
            drives=sorted((d.symbol.name, d.bounds) for d in p.drivers),
            calls=[f.subroutineName for f in p.callExpressions],
            timing=len(p.timingControls)) for p in self.procs],
            drivers={s.name: sorted((d.source.name, d.bounds, d.isInputPort) for d in self.manager.getDrivers(s))
                     for s in self.body if s.kind.name in ('Variable', 'Net')},
            diagnostics=sorted(str(d.code) for d in self.manager.getDiagnostics()))

    def cone(self, enrich=False):
        # Deliberately signal-level for the previous 21 expected signal sets.
        edges = defaultdict(set)
        for p in self.procs:
            reads = {r.symbol.name for r in p.readSet}
            writes = {d.symbol.name for d in p.drivers}
            if enrich:
                for statement in p.timingControls:
                    reads.update(refs(statement.timing, {}))
                for f in p.callExpressions:
                    if not f.isSystemCall:
                        sub = self.manager.getAnalyzedSubroutine(f.subroutine)
                        for v in sub.readSet:
                            if v.symbol.hierarchicalPath.startswith(self.top.name + '.') and v.symbol.name in self.names:
                                reads.add(v.symbol.name)
                        writes.update(d.symbol.name for d in sub.drivers if d.symbol.name in self.names)
                refined = scalar_flow(p, writes)
                if refined is not None:
                    for target, drivers in refined.items():
                        edges[target].update(drivers)
                    continue
            for key in writes:
                edges[key].update(reads)
        seen, todo = set(), ['y']
        while todo:
            key = todo.pop()
            if key not in seen:
                seen.add(key)
                todo.extend(edges[key])
        return seen & self.inputs


def refs(expr, state):
    result = set()
    def visit(x):
        if x.kind.name == 'NamedValue':
            key = x.symbol.name
            result.update(state.get(key, {key}))
    expr.visit(visit)
    return result


def scalar_flow(p, outputs):
    # Research only. Blocking whole-value writes; condition dependencies
    # deliberately over-approximate across the process, no cross-branch solver.
    s = p.analyzedSymbol
    if s.kind.name != 'ProceduralBlock' or p.callExpressions or p.timingControls:
        return None
    flow = A.FlowAnalysis(s)
    controls, unsupported = set(), set()
    def assign(x):
        if x.left.kind.name != 'NamedValue' or x.isNonBlocking or x.isCompound:
            unsupported.add('non-scalar')
            return
        env = flow.currentState
        if env is None:
            unsupported.add('unreachable')
            return
        env[x.left.symbol.name] = refs(x.right, env)
    def conditional(x):
        for c in x.conditions:
            controls.update(refs(c.expr, flow.currentState or {}))
    def merge(a, b):
        a, b = a or {}, b or {}
        return {k: a.get(k, {k}) | b.get(k, {k}) for k in a.keys() | b.keys()}
    flow.currentState = {}
    flow.createTopState = dict
    flow.onAssignment = assign
    flow.onConditionalBegin = conditional
    flow.onLoopBegin = lambda x: unsupported.add('loop')
    flow.onCaseBegin = lambda x: unsupported.add('case')
    flow.onStateCopy = lambda x: dict(x or {})
    flow.onBranchMerge = merge
    try:
        flow.run(s.body)
        state = flow.currentState or {}
        if unsupported or flow.bad or not outputs.issubset(state):
            return None
        return {k: state[k] | controls for k in outputs}
    finally:
        # Break the native callback -> Python closure -> flow reference cycle.
        flow.onAssignment = flow.onConditionalBegin = lambda _: None


def score(actual, expected):
    if actual is None:
        return {'status': 'review'}
    return dict(status='missing' if expected-actual else ('extra' if actual-expected else 'exact'),
                signals=sorted(actual), extra=sorted(actual-expected), missing=sorted(expected-actual))


def compare():
    results = {}
    for case in json.loads(DATA.read_text(encoding='utf-8')):
        name, source = case['name'], case['src']
        expected = set(case['expected'])
        d = Design(source)
        row = dict(expected=sorted(expected), api=d.report())
        try:
            analog.partition([source], 'top', set())
            _, outputs = analog.model(d.top)
            actual = next(({key for key, _ in args} for t, _, args in outputs if t == 'y'), None)
        except ValueError as error:
            actual = None
            row['reason'] = str(error)
        row['siw'] = score(actual, expected)
        row['plain'] = score(Design(source, A.AnalysisFlags(0)).cone(), expected)
        row['flags'] = score(d.cone(), expected)
        row['hybrid'] = score(d.cone(True), expected)
        results[name] = row
    return results


if __name__ == '__main__':
    cases = compare()
    print('pyslang', sv.__version__)
    for col in ('siw','plain','flags','hybrid'):
        print(col, Counter(v[col]['status'] for v in cases.values()))
        for k,v in cases.items():
            if v[col]['status'] != 'exact':
                print(k, v[col], v.get('reason','') if col=='siw' else '')
    (HERE/'comparison-after.json').write_text(json.dumps(cases,indent=2)+'\n')
