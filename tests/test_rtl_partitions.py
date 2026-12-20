"""Only separate independent, elaborated module definitions."""
import contextlib
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src" / "rtl"))
from analog import partition
from isolation import Unsafe
from partitions import plan
from units import compile_units


class Partitions(unittest.TestCase):
    def setUp(self):
        self.enterContext(contextlib.chdir(self.enterContext(tempfile.TemporaryDirectory())))

    def test_private_names_do_not_leak_and_local_duplicates_are_diagnosed(self):
        private = "typedef logic [2:0] data_t; module leaf(input data_t a);endmodule"
        with self.assertRaisesRegex(ValueError, "data_t"):
            compile_units([private, "module top(input data_t a);leaf u(a);endmodule"], "top")
        comp, _, _ = compile_units(["typedef logic data_t; " + private], "leaf")
        self.assertIn("DiagCode(Redefinition)", [str(d.code) for d in comp.getAllDiagnostics()])

    def test_shared_package_and_local_imports_survive_partition(self):
        jobs = plan("top", ["package p; typedef logic [2:0] word_t; endpackage",
                            "import p::*; module top(input word_t a,output y);leaf u(a,y);endmodule",
                            "module leaf(input p::word_t a,output y);assign y=a[2];endmodule"])
        self.assertEqual([j["files"] for j in jobs], [[0, 1, 2], [0, 2]])
        for i, job in enumerate(jobs):
            compile_units([Path(f"part{i}/unit{k}.sv").read_text() for k in job["files"]], job["owner"])

    def test_repeated_children_and_disabled_generate(self):
        units = ["module top(input a, output y,z); leaf u(a,y),v(a,z); "
                 "if (0) begin: skip unused x(a); end endmodule",
                 "module leaf(input a, output y); assign y=~a; endmodule",
                 "module unused(input a); wire b=a; endmodule"]
        jobs = plan("top", units)
        self.assertEqual([job["owner"] for job in jobs], ["top", "leaf"])
        self.assertIn("blackbox", Path("part0/unit1.sv").read_text())
        self.assertNotIn("assign y", Path("part0/unit1.sv").read_text())
        self.assertEqual(Path("part1/unit1.sv").read_text(), units[1])

    def test_stub_bounds_from_slang(self):
        jobs = plan("top", [
            "module top(input [0:23] a,output y);leaf u(a,y);endmodule",
            "module leaf(input [0:23] a,output y);assign y=a[17];endmodule"])
        self.assertEqual(jobs[0]["bounds"]["leaf"]["a"], (0, 1))

    def test_cross_module_read_stays_together(self):
        with self.assertRaises(Unsafe):
            plan("top", ["module top(input a,output y); child u(a); assign y=u.b; endmodule "
                         "module child(input a);wire b=a;endmodule"])

    def test_parameter_override_replayed(self):
        jobs = plan("top", [
            "module top(input [3:0] a,output [3:0] y);leaf #(4) u(a,y);endmodule",
            "module leaf #(parameter N=1)(input [N-1:0] a,output [N-1:0] y);assign y=a;endmodule"])
        self.assertEqual(jobs[1]["overrides"], ["N=32'sh4"])

    def test_different_parameters_same_width_stay_with_parent(self):
        self.assertFalse(plan("top", [
            "module top(input a,output y,z);leaf #(0) u(a,y);leaf #(1) v(a,z);endmodule",
            "module leaf #(parameter N=1)(input a,output y);assign y=a^N;endmodule"]))

    def test_private_types_and_retry_cache(self):
        units = ["typedef logic [1:0] data_t; module top(input data_t a,output y);leaf u(a[0],y);endmodule",
                 "typedef logic data_t; module leaf(input data_t a,output y);assign y=a;endmodule"]
        self.assertEqual(len(plan("top", units)), 2)
        self.assertTrue(all(j["unchanged"] for j in plan("top", units)))
        units[1] = units[1].replace("y=a", "y=~a")
        self.assertEqual([j["unchanged"] for j in plan("top", units)], [True, False])

    def test_more_than_32_modules(self):
        leaves = [f"module m{i}(input a); wire b=a;endmodule" for i in range(35)]
        calls = "".join(f"m{i} u{i}(a);" for i in range(35))
        self.assertEqual(len(plan("top", ["module top(input a);" + calls + "endmodule", *leaves])), 36)

    def test_analog_keeps_unit_offsets_and_unchanged_strings(self):
        units = ["module top(input real a,output logic y);wire t; dig u(t,y);assign t=a>0;endmodule",
                 "module dig(input t,output y);assign y=t;endmodule"]
        result = partition(units, "top", set())
        self.assertIs(result[1], units[1])
        self.assertIn("SIW_analog", result[0])
        self.assertNotIn("module dig", result[0])
