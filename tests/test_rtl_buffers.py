"""Run with the RTL engine's Python environment."""
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src" / "rtl"))
from analyze import resolve
from isolation import Plan
from recovery import Unsafe, cut_text


INCLUDE = '`include "defs.svh"\n'
PACKAGE = "package defs; endpackage\n"
BAD = "module bad(input a,output y); assign y = ; endmodule\n"
TOP = "module top(input a,input b,output y,output ok); assign ok=a; bad u(a,y); endmodule\n"


class DirectiveTests(unittest.TestCase):
    PAD = ("module gpio(inout wire AY,PAD,input wire en);\n"
           "tranif1 (AY,PAD,en);\nnmos (AY,1'bx,~en);\n")
    IO = ("module iotop(inout wire AY,PAD,input wire en);\n"
          "gpio u_GPIO0(AY,PAD,en);\n`ifdef EXTRA\nwire spare;\n`endif\nendmodule\n")
    CHIP = ("module chip(inout wire AY,PAD,input wire en,output wire ok);\n"
            "iotop u_io(AY,PAD,en);\nassign ok=en;\n`ifndef EXTRA\nwire spare;\n`endif\nendmodule\n")

    def run_design(self, sources, defines=(), expected="gpio"):
        with tempfile.TemporaryDirectory() as tmp:
            files = [Path(tmp) / name for name in sources]
            for f in files:
                f.write_bytes(sources[f.name].encode())
            stopped = set()
            _, units, warnings = resolve(files, files[0], "chip", defines=defines, stopped=stopped)
            self.assertEqual(stopped, {expected}, warnings)
            for f in files:
                self.assertEqual(f.read_bytes(), sources[f.name].encode())
            text = "\n".join(units)
            self.assertIn("assign ok", text)
            return text, " ".join(warnings)

    def test_gpio_hierarchy(self):
        conditional = ("`ifdef EXTRA\n`ifndef OFF\nwire x;\n`endif\n"
                       "`elsif ALT\nwire b;\n`else\nwire c;\n`endif\n")
        for defines in ([], ["EXTRA"], ["EXTRA", "OFF"], ["ALT"]):
            with self.subTest(defines=defines):
                text, notes = self.run_design({"chip.sv": self.CHIP, "io.sv": self.IO,
                                               "gpio.v": self.PAD + conditional + "endmodule"}, defines)
                self.assertIn("u_GPIO0", text)
                self.assertIn("overlapping drivers", notes)

    def test_comment_string_and_macro_reference(self):
        body = ('// `endif\n/* `include "absent" */\nlocalparam string S="`ifdef";\n'
                'wire [`W-1:0] x;\n')
        self.run_design({"chip.sv": self.PAD + body + "endmodule\n" + self.IO + self.CHIP}, ["W=4"])

    def test_stateful_macros_and_parameter_override(self):
        body = ("`undef W\n`ifdef EXTRA\n`define W 8\n`else\n`define W 4\n`endif\n"
                "`include \"defs.svh\"\n")
        pad = self.PAD.replace("gpio(", "gpio #(parameter P=1)(")
        io = self.IO.replace("gpio u_GPIO0", "gpio #(.P(`W)) u_GPIO0")
        for flags, width in (([], 4), (["EXTRA"], 8)):
            src = "`define W 2\n" + pad + body + "endmodule\n" + io + self.CHIP.replace(
                "assign ok", "wire [`SIZE-1:0] bus; assign ok")
            text, _ = self.run_design({"chip.sv": src, "defs.svh": "`define SIZE `W\n"}, flags)
            self.assertIn(f".P({width})", text)
            self.assertIn(f"[{width}-1:0]", text)
            self.assertIn("parameter P=1", text)

    def test_independent_units(self):
        chip = "`define W 3\n" + self.CHIP.replace("assign ok", "wire [`W-1:0] x; assign ok")
        text, _ = self.run_design({"chip.sv": chip, "io.sv": self.IO,
                                   "gpio.v": self.PAD + "`define W 8\nendmodule"})
        self.assertIn("[3-1:0]", text)

    def test_process_cut(self):
        src = ("module chip(input a,b,output logic y,output ok); assign ok=a;\n"
               "always_comb begin\n`ifdef FLAG\ny=a;\n`else\ny=~a;\n`endif\nend\n"
               "always_comb y=b; endmodule")
        self.run_design({"chip.sv": src}, expected="SIW_failed_chip_y")

    def test_unsafe_removal_preserves_original_diagnostic(self):
        for body, reason in [
            ("`ifdef EXTRA\nendmodule\n`endif\n", "Unbalanced conditional"),
            ('`include "logic.svh"\nendmodule\n', "Preprocessor side effect"),
        ]:
            with self.subTest(reason=reason):
                _, notes = self.run_design({"chip.sv": self.CHIP, "io.sv": self.IO,
                                            "gpio.v": self.PAD + body, "logic.svh": "wire x;\n"},
                                           ["EXTRA"], "iotop")
                self.assertIn("overlapping drivers at chip.u_io.u_GPIO0.AY", notes)
                self.assertIn("Isolation escalated: gpio -> iotop", notes)
                self.assertIn(reason, notes)

    def test_nonansi_and_redefinition(self):
        pad = self.PAD.replace("(inout wire AY,PAD,input wire en);",
                               "(AY,PAD,en); inout AY,PAD; input en;")
        src = ("`define W 2\n" + pad + "`define W 8\nendmodule\n" + self.IO +
               self.CHIP.replace("assign ok", "wire [`W-1:0] bus; assign ok"))
        text, _ = self.run_design({"chip.sv": src})
        self.assertIn("inout AY,PAD", text)
        self.assertIn("[8-1:0]", text)

    def test_state_preserving_cut(self):
        text = (b"`timescale 1ns/1ps\r\n`default_nettype none\r\n"
                b"`define ADD(x) ((x) + \\\r\n  1)\r\nwire unwanted;\r\n")
        kept = cut_text(text)
        self.assertEqual(len(text), len(kept))
        self.assertTrue(kept.startswith(text.split(b"wire")[0]))
        self.assertNotIn(b"unwanted", kept)

    def test_reject_unmatched_branches(self):
        for src in (b"`else", b"`endif", b"`ifdef A\n`else\n`elsif B\n`endif", b"`ifndef A"):
            with self.subTest(src=src), self.assertRaises(Unsafe):
                cut_text(src)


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
