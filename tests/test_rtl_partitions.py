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


class Partitions(unittest.TestCase):
    def setUp(self):
        self.enterContext(contextlib.chdir(self.enterContext(tempfile.TemporaryDirectory())))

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

    def test_parameter_override_stays_with_parent(self):
        self.assertFalse(plan("top", [
            "module top(input [3:0] a,output [3:0] y);leaf #(4) u(a,y);endmodule",
            "module leaf #(parameter N=1)(input [N-1:0] a,output [N-1:0] y);assign y=a;endmodule"]))

    def test_analog_keeps_unit_offsets_and_unchanged_strings(self):
        units = ["module top(input real a,output logic y);wire t; dig u(t,y);assign t=a>0;endmodule",
                 "module dig(input t,output y);assign y=t;endmodule"]
        result = partition(units, "top", set())
        self.assertIs(result[1], units[1])
        self.assertIn("SIW_analog", result[0])
        self.assertNotIn("module dig", result[0])
