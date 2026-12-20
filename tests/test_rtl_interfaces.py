"""Expanded interface provenance, conflicts, source mapping and job inputs."""
import contextlib
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src" / "rtl"))
import analyze
from partitions import plan
from units import compile_units


class SharedInterfaces(unittest.TestCase):
    def setUp(self):
        self.enterContext(contextlib.chdir(self.enterContext(tempfile.TemporaryDirectory())))
        self.top = Path("top.sv").resolve()
        self.child = Path("child.sv").resolve()
        self.locations = {}

    def resolve(self, header, a="", b="", second=None):
        Path("bus.svh").write_bytes(header.encode())
        Path("intf.svh").write_text('`ifndef INTFS\n`define INTFS\n`include "bus.svh"\n`endif\n')
        Path("other.svh").write_text(second or "")
        self.top.write_text(a + '`include "intf.svh"\nmodule top(input i,output o);\n'
                            'child u(i,o);\nendmodule')
        include = "other" if second else "intf"
        self.child.write_text(b + f'`include "{include}.svh"\nmodule child(input i,output o);\n'
                              'assign o=i;\nendmodule')
        return analyze.resolve([self.top, self.child], self.top, "top", locations=self.locations)[1]

    def test_nested_header_keeps_line_mapping(self):
        header = "interface bus;\r\n logic a, b; /* 공유 */\r\n assign b=a;\r\nendinterface : bus\r\n"
        units = self.resolve(header)
        self.assertEqual(sum(t.count("interface bus") for t in units), 1)
        self.assertEqual(Path("bus.svh").read_bytes(), header.encode())
        self.assertEqual(self.locations["unit1.sv:" + str(units[1].splitlines().index("assign o=i;")+1)],
                         "child.sv:3")
        compile_units(units, "top")

    def test_different_source_rejected_even_when_equal(self):
        header = "interface bus;logic a;endinterface\n"
        with self.assertRaisesRegex(RuntimeError, "bus.svh.*top.sv.*other.svh.*child.sv"):
            self.resolve(header, second=header)

    def test_macro_width_and_modport_conflicts(self):
        for body, first, second in [("logic [`M:0] a;", "7", "3"),
                                    ("logic a;modport rx(`M a);", "input", "output")]:
            with self.subTest(body=body), self.assertRaisesRegex(RuntimeError, "bus.svh.*top.sv.*child.sv"):
                self.resolve("interface bus;" + body + "endinterface\n",
                             f"`define M {first}\n", f"`define M {second}\n")

    def test_local_type_context(self):
        header = "interface bus; word_t a; endinterface\n"
        a = "typedef logic [7:0] word_t;\n"
        units = self.resolve(header, a, a)
        self.assertEqual(sum(t.count("interface bus") for t in units), 1)
        self.assertEqual(sum(t.count("typedef") for t in units), 2)
        with self.assertRaisesRegex(RuntimeError, "Conflicting interface bus"):
            self.resolve(header, a, a.replace("7", "3"))

    def test_no_dedup_within_one_unit(self):
        with self.assertRaisesRegex(RuntimeError, "Conflicting interface"):
            self.resolve("interface bus;endinterface\n", '`include "bus.svh"\n')

    def test_transitive_type_and_private_typedefs(self):
        header = "interface bus; word_t a; endinterface\n"
        shared = "typedef logic [7:0] data_t; typedef data_t word_t;\n"
        units = self.resolve(header, "typedef logic private_t;\n" + shared, shared)
        self.assertEqual(sum(t.count("interface bus") for t in units), 1)
        with self.assertRaisesRegex(RuntimeError, "Conflicting interface"):
            self.resolve(header, shared, shared.replace("7", "3"))

    def test_directive_context(self):
        with self.assertRaisesRegex(RuntimeError, "Conflicting interface"):
            self.resolve("interface bus;logic a;endinterface\n", "`default_nettype none\n")

    def test_plain_interface_port_is_not_cut_or_rewritten(self):
        units = ["interface bus;logic a;endinterface module top(input i,output o);"
                 "bus b();assign b.a=i;io u(b,o);endmodule",
                 "module io(bus b,output o);leaf v(b.a,o);endmodule",
                 "module leaf(input i,output o);assign o=i;endmodule"]
        jobs = plan("top", units)
        self.assertEqual([j["owner"] for j in jobs], ["top", "leaf"])
        self.assertEqual(Path("part0/unit1.sv").read_text(), units[1])

    def test_interface_owner_in_separate_unit(self):
        units = ["package p; typedef logic bit_t; endpackage",
                 "interface bus; p::bit_t a; modport rx(input a); endinterface",
                 "module top(input i,output o); mid u(i,o);endmodule",
                 "module mid(input i,output o);bus b();assign b.a=i;io u(b,o);endmodule",
                 "module io(bus.rx b,output o);leaf v(b.a,o);endmodule",
                 "module leaf(input i,output o);assign o=i;endmodule"]
        jobs = plan("top", units)
        self.assertEqual([j["owner"] for j in jobs], ["top", "mid", "leaf"])
        for job in jobs:
            text = [Path(f"part{job['slot']}/unit{k}.sv").read_text() for k in job["files"]]
            self.assertEqual(sum("interface bus" in t for t in text), int(job["owner"] == "mid"))
            compile_units(text, job["owner"])
        self.assertTrue(all(j["unchanged"] for j in plan("top", units)))
