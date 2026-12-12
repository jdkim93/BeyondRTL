"""Run with the SiliconWorks Python, for example python -B checks.py."""
from compare import A, DATA, Design, HERE, ROOT, compare, boundaries, json, sv, Counter

def check():
    tests = {}
    def exercise(key, src, flags=None, **kw):
        d = Design(src, **kw) if flags is None else Design(src, flags, **kw)
        tests[key] = d.report()
        return d

    expr = """module top(input [7:0] a,input b,output wire y);
        function automatic logic f(input x); f=x & a[3];endfunction
        assign y=f(b);endmodule"""
    exercise('default_function', expr, A.AnalysisFlags(0))
    exercise('inline_function', expr, A.AnalysisFlags.InlineContAssignFunctionReads)
    for k in ('default_function', 'inline_function'):
        names = {v for v,_ in tests[k]['procedures'][0]['reads']}
        assert names == ({'a','b'} if k == 'inline_function' else {'b'})

    for name, statement in [('overlap','assign y[2:0]=a[2:0];assign y[3:2]=b[3:2];'),
                            ('split','assign y[1:0]=a[1:0];assign y[3:2]=b[3:2];')]:
        exercise(name,'module top(input [3:0] a,b,output [3:0] y);'+statement+'endmodule')
        bounds = [x[1] for x in tests[name]['drivers']['y']]
        assert len(bounds)==2 and (bounds[0][1]>=bounds[1][0]) == (name=='overlap')
    exercise('two_always','module top(input a,b,output logic y);always_comb y=a;always_comb y=b;endmodule')
    assert 'DiagCode(MultipleAlwaysAssigns)' in tests['two_always']['diagnostics']
    exercise('slice','module top(input [7:0] a,output [3:0] y);assign y=a[5:2];endmodule')
    assert tests['slice']['procedures'][0]['reads']==[('a',(2,5))]
    exercise('dynamic','module top(input [7:0] a,input [2:0] sel,output y);assign y=a[sel];endmodule')
    assert tests['dynamic']['procedures'][0]['reads']==[('a',(0,7)),('sel',(0,2))]

    src = """module sub(input a,output logic q); always_comb q=a;endmodule
          module top(input a,b,output x,y);sub u(a,x),v(b,y);endmodule"""
    for cache in (True,False):
        key = f'reused_cache_{cache}'
        d=exercise(key, src,cache=cache)
        aliases={}
        for i in d.body:
            if i.kind.name != 'Instance':
                continue
            body = i.canonicalBody if i.canonicalBody is not None else i.body
            def count(b):
                q=next(s for s in b if s.name=='q' and s.kind.name=='Variable')
                return len(d.manager.getDrivers(q))
            aliases[i.name] = dict(direct=count(i.body),canonical=count(body),
                                    has_scope=d.manager.getAnalyzedScope(i.body) is not None,
                                    procs=len(d.manager.getAnalyzedScope(body).procedures))
            assert aliases[i.name]['canonical']==1 and aliases[i.name]['procs']==1
        tests[key]['occurrences']=aliases

    d=exercise('positional','module top(input a,output b);missing u(a,,b);endmodule',missing=True)
    assert tests['positional']['drivers']['b']==[]
    tests['positional']['siw_stubs']=boundaries.missing_stubs(d.c.getRoot(), set(), d.manager)
    assert 'p2' in tests['positional']['siw_stubs'][0]
    exercise('clocked','module top(input clk,rst,d,output logic q);always_ff @(posedge clk or negedge rst) if(!rst) q<=0;else q<=d;endmodule')
    for name, src in [('for', (ROOT/'tests/fixtures/slang/loops.sv').read_text()),
                      ('for_stride','module top(input [7:0] a,output logic [7:0] y);always_comb for(int i=1;i<8;i+=2) y[i]=a[i];endmodule')]:
        d = exercise(name,src)
        visits=[]
        for p in d.procs:
            s = p.analyzedSymbol
            flow=A.FlowAnalysis(s)
            flow.onAssignment=lambda x: visits.append(str(x.left.syntax).strip())
            flow.run(s.body)
        tests[name]['lhs_visits']=visits
        assert visits.count('y[i]') == (4 if name == 'for_stride' else 1)

    # Deliberate stress test: a task calls another task that writes a module variable.
    src = """module top(input en, code,output y);
    real v;
    task automatic load(input logic a); v=a?code:0;endtask
    task automatic outer(input logic a); load(a);endtask
    always_comb outer(en);
    assign y=v>0.5; endmodule"""
    d = exercise('nested_task',src)
    tests['nested_task']['hybrid']=sorted(d.cone(True))
    tests['nested_task']['expected']=['code','en']
    print('Nested task:', tests['nested_task']['hybrid'])
    return tests

if __name__=='__main__':
    print('pyslang',sv.__version__)
    cases=compare()
    for col in ('siw','plain','flags','hybrid'):
        print(col,Counter(x[col]['status'] for x in cases.values()))
    assert len(cases)==21
    assert [k for k,x in cases.items() if x['hybrid']['status']!='exact']==['fields','dynamic_write']
    tests=check()
    (HERE/'comparison-after.json').write_text(json.dumps(cases,indent=2)+'\n')
    (HERE/'checks-after.json').write_text(json.dumps(tests,indent=2)+'\n')
    print(len(tests),'additional observations')
