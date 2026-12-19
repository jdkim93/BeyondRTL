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
import staging
from isolation import Plan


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
        self.assertEqual((plan.steps, deps.passes), (1, 4))
        self.assertIn("assign ok", "\n".join(units))
        self.assertNotIn("module unused", "\n".join(units))
        self.assertIn("Recovery 1", Path("progress.txt").read_text(encoding="utf8"))

    def test_changed_parent_invalidates_old_children(self):
        files = self.files(
            top="module top(input a,output y); parent u(a,y);endmodule",
            parent="module parent(input a,output y); leaf u(a,y);endmodule",
            leaf="module leaf(input a,output y);assign y=a;endmodule")
        deps, plan = analyze.Dependencies(), Plan("top")
        analyze.resolve(files, files[0], "top", deps=deps, plan=plan)
        self.assertEqual(deps.passes, 3)
        plan.level["parent"] = 1
        plan.notes["parent"] = "test"
        _, units, _ = analyze.resolve(files, files[0], "top", deps=deps, plan=plan)
        self.assertNotIn("module leaf", "\n".join(units))
        self.assertEqual(deps.passes, 4)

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
