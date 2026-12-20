"""Regression checks for dependency reuse, source mapping and Yosys retries."""
import contextlib
import io
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src" / "rtl"))
import analyze
import pyslang as sv
from analog import partition
import staging
from isolation import Plan, partial_top


class PassTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.enterContext(contextlib.chdir(tmp.name))
        self.enterContext(patch.dict(os.environ, SIW_PROGRESS="1"))
        self.enterContext(patch.object(staging, "_attempt", 0))
        self.enterContext(patch.object(staging, "_reason", ""))
        self.root = Path.cwd()

    def files(self, **units):
        paths = []
        for name, text in units.items():
            file = self.root / (name + ".sv")
            file.write_bytes(text.encode())
            paths.append(file)
        return paths

    def test_atop_sim(self):
        source = """module top(
`ifdef ATOP_SIM
            input real AINS [24],
`endif
            input logic en, output logic flag);
`ifdef ATOP_SIM
            atop u_atop(AINS, en, flag);
`else
            assign flag=en;
`endif
            endmodule
            module atop(input real a[24], input logic en, output logic y);
            assign y=en && a[17]>0.0; endmodule"""
        files = self.files(top=source)
        for enabled in (True, False):
            types, stopped = {}, set()
            _, units, _ = analyze.resolve(files, files[0], "top", port_types=types,
                                          defines=["ATOP_SIM"] if enabled else [],
                                          stopped=stopped)
            self.assertFalse(stopped)
            self.assertEqual("AINS" in types.get("top", {}), enabled)
            self.assertEqual("u_atop" in "\n".join(units), enabled)
            if enabled:
                self.assertEqual(types["atop"]["a"], {"element": "real"})
                self.assertIn("a[17]", "\n".join(units))
        self.assertEqual(files[0].read_bytes(), source.encode())

    def test_real_array_fallback(self):
        source = "module chip(input real AINS[24], output shortreal b[5:3]); endmodule"
        comp = sv.ast.Compilation()
        comp.addSyntaxTree(sv.syntax.SyntaxTree.fromText(source))
        types, partial = {}, {}
        units = analyze.blocked_top(comp.getRoot(), "chip", ValueError("test"), set(), set(), types)
        file = self.files(chip=source)[0]
        _, recovered, _ = partial_top(file, "chip", ValueError("test"), set(), sv.Bag(), partial)
        self.assertEqual(types, partial)
        self.assertEqual(types["chip"], {"AINS": {"element": "real"}, "b": {"element": "shortreal"}})
        for text in units + recovered:
            self.assertIn("[0:23] AINS", text)
            self.assertIn("[5:3] b", text)

    def test_real_array_dynamic_read(self):
        units = partition(["module chip(input real a[2], b[3:4], input logic sel, output real y);"
                           "assign y=a[sel]+b[3]; endmodule"], "chip", set())
        self.assertIn("(a[0], a[1], b[3], sel, y)", units[0])
        self.assertNotIn("b[4]", units[0])

    def test_real_array_unsupported_bounds(self):
        for dim in ("[]", "[4097]"):
            with self.assertRaisesRegex(ValueError, "real array bounds"):
                partition([f"module chip(input real a{dim}); endmodule"], "chip", set())

    def test_batch_leaf_conflicts_and_reuse_each_source(self):
        pad = ("(inout AY,PAD,input en); tranif1(AY,PAD,en); "
               "nmos(AY,1'bx,~en); endmodule")
        files = self.files(
            top="module top(inout [1:0] x,y,input en,output ok); io u(x,y,en); assign ok=en; endmodule",
            io="module io(inout [1:0] x,y,input en); a u(x[0],y[0],en); b v(x[1],y[1],en); endmodule",
            a="module a" + pad, b="module b" + pad, unused="module unused();endmodule")
        plan, deps, stopped = Plan("top"), analyze.Dependencies(), set()
        with patch.object(deps, "parse", wraps=deps.parse) as parse:
            _, units, _ = analyze.resolve(files, files[0], "top", stopped=stopped, plan=plan, deps=deps)
        self.assertCountEqual([c.args[0] for c in parse.call_args_list], files)
        self.assertEqual(stopped, {"a", "b"})
        self.assertEqual((plan.steps, deps.passes), (1, 3))
        self.assertIn("assign ok", "\n".join(units))
        self.assertNotIn("module unused", "\n".join(units))
        self.assertIn("Recovery 1", Path("progress.txt").read_text(encoding="utf8"))

    def test_transitive_lookup_skips_inactive_generate_and_duplicate_library(self):
        files = self.files(
            top="module top(input a,output y); parent u(a,y);endmodule "
                "module local_leaf(input a,output y);assign y=a;endmodule",
            parent="module parent(input a,output y); mid u(a,y);endmodule",
            mid="module mid(input a,output y); local_leaf u(a,y); "
                "if (0) begin: off inactive v();end endmodule",
            duplicate="module local_leaf(input x);endmodule",
            inactive="module inactive();assign a=;endmodule")
        deps = analyze.Dependencies()
        stopped = set()
        analyze.resolve(files, files[0], "top", deps=deps, stopped=stopped)
        self.assertEqual(set(deps.active), set(files[:3]))
        self.assertFalse(stopped)
        self.assertEqual(deps.passes, 2)

    def test_deep_direct_chain_needs_only_one_dependency_expansion(self):
        units = {}
        for i in range(48):
            body = f"m{i+1} u(a,y);" if i < 47 else "assign y=~a;"
            units[f"m{i}"] = f"module m{i}(input a,output y);{body}endmodule"
        files = self.files(**units)
        deps, stopped = analyze.Dependencies(), set()
        _, output, _ = analyze.resolve(files, files[0], "m0", deps=deps, stopped=stopped)
        self.assertEqual((len(output), deps.passes), (48, 2))
        self.assertFalse(stopped)

    def test_generated_call_shared_by_two_instances_keeps_parent(self):
        files = self.files(
            top="module top(input a,output [1:0] y);"
                "for(genvar i=0;i<2;i++) begin: g leaf #(i) u(a,y[i]);end endmodule",
            leaf="module leaf #(parameter BAD=0)(input a,output y);"
                 "if(BAD) assign y=missing;else assign y=~a;endmodule")
        plan, stopped = Plan("top"), set()
        analyze.resolve(files, files[0], "top", plan=plan, stopped=stopped)
        self.assertFalse(plan.aliases)
        self.assertEqual(stopped, {"leaf$top.g[1].u"})

    def test_macro_calls_keep_healthy_configuration_and_header(self):
        files = self.files(top="""`define G(N,Y) gpio #(.ID(N)) u``N (a,Y);
module top(input a,output y,z);
`G(0,y)
`G(1,z)
endmodule
module gpio #(parameter ID=0)(input a,output y);
if(ID==1) begin: bad assign y=missing;end
else begin: good assign y=~a;end endmodule""")
        original = files[0].read_bytes()
        stopped = set()
        _, units, _ = analyze.resolve(files, files[0], "top", stopped=stopped)
        self.assertEqual(stopped, {"gpio$top.u1"})
        self.assertIn("assign y=~a", " ".join(units))
        self.assertEqual(original, files[0].read_bytes())

    def test_two_faulty_specializations_across_files(self):
        files = self.files(
            top="module top(input a,output y,z,w); leaf #(0) healthy(a,y); "
                "leaf #(1) faulty(a,z); leaf #(2) faulty2(a,w); endmodule",
            leaf="module leaf #(parameter BAD=0)(input a,output y); "
                 "if(BAD) begin: bad assign y=missing; end "
                 "else begin: good assign y=~a;end endmodule")
        plan, stopped = Plan("top"), set()
        _, units, _ = analyze.resolve(files, files[0], "top", plan=plan, stopped=stopped)
        self.assertNotIn("leaf", stopped)
        self.assertEqual({v[1] for v in plan.aliases.values()}, {"top.faulty", "top.faulty2"})
        self.assertIn("assign y=~a", " ".join(units))
        # Slang may coalesce diagnostics at the same line. Never infer that
        # another specialisation failed until Slang confirms it.
        self.assertLessEqual(plan.steps, 2)

    def test_changed_parent_invalidates_old_children(self):
        files = self.files(
            top="module top(input a,output y); parent u(a,y);endmodule",
            parent="module parent(input a,output y); leaf u(a,y);endmodule",
            leaf="module leaf(input a,output y);assign y=a;endmodule")
        deps, plan = analyze.Dependencies(), Plan("top")
        analyze.resolve(files, files[0], "top", deps=deps, plan=plan)
        self.assertEqual(deps.passes, 2)
        plan.level["parent"] = 1
        plan.notes["parent"] = "test"
        _, units, _ = analyze.resolve(files, files[0], "top", deps=deps, plan=plan)
        self.assertNotIn("module leaf", "\n".join(units))
        self.assertEqual(deps.passes, 3)

    def test_file_scope_error_does_not_mask_top(self):
        text = "typedef logic T;\nmodule top(input T a);endmodule"
        Path("unit0.sv").write_text(text)
        stopped = set()
        with self.assertRaisesRegex(RuntimeError, "chip.sv:9"):
            analyze.isolate_synthesis_error([text], "top", "unit0.sv:1:3: error: duplicate T",
                                            {"unit0.sv:1": "chip.sv:9"}, stopped, set())
        self.assertFalse(stopped)

    def test_connectivity_retry_keeps_dependency_cache(self):
        import wiring
        files = self.files(top="module top(input a,output y);leaf u(a,y);endmodule",
                           leaf="module leaf(input a,output y);assign y=a;endmodule")
        Path("request.json").write_text(json.dumps(dict(top=str(files[0]), files=list(map(str, files)))))
        deps = analyze.Dependencies()
        collect = wiring.collect
        def retry_once(texts, name, regions, plan):
            if not plan.steps:
                plan.advance([("leaf", 1, "test connectivity recovery")])
            return collect(texts, name, regions, plan)
        with patch.object(analyze, "Dependencies", return_value=deps), \
                patch.object(deps, "parse", wraps=deps.parse) as parse, \
                patch.object(wiring, "collect", side_effect=retry_once) as attempts, \
                patch.object(sys, "argv", ["analyze.py", "top"]), contextlib.redirect_stdout(io.StringIO()) as out:
            analyze.main()
        self.assertEqual(attempts.call_count, 2)
        self.assertEqual(parse.call_count, 2)
        self.assertEqual(json.loads(out.getvalue())["stopped"], ["leaf"])

    def test_first_yosys_retry_reuses_snapshot_and_source_lines(self):
        files = self.files(top="module top(input a,output y);\nleaf u(a,y);\nendmodule",
                           leaf="module leaf(input a,output y);\nassign y=a;\nendmodule")
        Path("request.json").write_text(json.dumps(dict(top=str(files[0]), files=list(map(str, files)))))
        def run():
            with patch.object(sys, "argv", ["analyze.py", "top"]), contextlib.redirect_stdout(io.StringIO()) as out:
                analyze.main()
            return json.loads(out.getvalue())
        first = run()
        self.assertIn("top.sv:2", first["locations"].values())
        Path("retry.json").write_text(json.dumps(dict(attempt=1, error="probe failure", top=False, mask=["leaf"])))
        with patch.object(analyze, "resolve", side_effect=AssertionError("repeated hierarchy analysis")):
            retry = run()
        self.assertEqual(retry["stopped"], ["leaf"])
        self.assertEqual(first["locations"], retry["locations"])
        status = Path("progress.txt").read_text(encoding="utf8")
        self.assertTrue(status.startswith("connectivity|100|Recovery 1 · probe failure"), status)


if __name__ == "__main__":
    unittest.main()
