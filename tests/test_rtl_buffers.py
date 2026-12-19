"""Run with the RTL engine's Python environment."""
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src" / "rtl"))
from analyze import resolve
from isolation import Plan


INCLUDE = '`include "defs.svh"\n'
PACKAGE = "package defs; endpackage\n"
BAD = "module bad(input a,output y); assign y = ; endmodule\n"
TOP = "module top(input a,input b,output y,output ok); assign ok=a; bad u(a,y); endmodule\n"


class BufferTests(unittest.TestCase):
    def run_case(self, source, header, expected, nested=None):
        with tempfile.TemporaryDirectory() as tmp:
            f = Path(tmp) / "top.sv"
            h = f.with_name("defs.svh")
            f.write_bytes(source.encode())
            h.write_bytes(header.encode())
            if nested:
                f.with_name("inner.svh").write_bytes(nested.encode())
            plan, stopped = Plan("top"), set()
            _, units, warnings = resolve([f, h], f, "top", plan=plan, stopped=stopped)
            self.assertEqual(f.read_bytes(), source.encode())
            self.assertEqual(h.read_bytes(), header.encode())
            self.assertEqual(stopped, {expected} if isinstance(expected, str) else expected, warnings)
            self.assertIn("assign ok", "\n".join(units))
            return plan

    def test_leading_header(self):
        self.run_case(INCLUDE + BAD + TOP, PACKAGE, "bad")

    def test_macro_keyword(self):
        self.run_case("`define MOD module\n`MOD " + BAD[7:] + TOP, "", "bad")

    def test_header_error_overlaps_main_offsets(self):
        for source in (INCLUDE + TOP, TOP + INCLUDE):
            with self.subTest(source=source):
                plan = self.run_case(source, "\n" + " " * 29 + BAD, "bad")
                self.assertIn("defs.svh:2", plan.notes["bad"])

    def test_binding_does_not_remove_unrelated_callee(self):
        source = (INCLUDE + "module top(input a,output ok); good g(a,ok); bad b(a, ); endmodule\n"
                  "module leaf(input a,output y);assign y=a;endmodule\n"
                  "module good(input a,output ok);assign ok=a;endmodule\n")
        header = " " * 18 + "module bad(input a,output y); leaf u(.missing(a),.y(y)); endmodule\n"
        plan = self.run_case(source, header, "leaf")
        self.assertEqual(plan.level, {"leaf": 2})

    def test_local_driver_cut(self):
        self.run_case(INCLUDE + "module top(input a,b,output logic y,output ok); assign ok=a; "
                      "always_comb y=a; always_comb y=b; endmodule", PACKAGE, "SIW_failed_top_y")

    def test_driver_cut_in_header(self):
        header = ("module child(input a,b,output logic y); "
                  "always_comb y=a; always_comb y=b; endmodule\n")
        self.run_case(INCLUDE + TOP.replace("bad u(a,y)", "child u(a,b,y)"), header, "SIW_failed_child_y")

    def test_nested_header(self):
        plan = self.run_case(INCLUDE + TOP, '`include "inner.svh"\n', "bad", BAD)
        self.assertIn("inner.svh:1", plan.notes["bad"])

    def test_driver_after_module_repair(self):
        source = TOP.replace("output ok", "output ok,output logic w").replace(
            "assign ok=a;", "assign ok=a; always_comb w=a; always_comb w=b;")
        self.run_case(INCLUDE + source, BAD, {"bad", "SIW_failed_top_w"})


if __name__ == "__main__":
    unittest.main()
