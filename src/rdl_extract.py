"""Embedded SystemRDL elaborator adapter. stdout is the Rust import protocol."""
import contextlib
import json
from pathlib import Path
import sys

from systemrdl import RDLCompiler
from systemrdl.node import RegNode, FieldNode


def read_catalog(filename):
    path = Path(filename).resolve()
    compiler = RDLCompiler()
    compiler.compile_file(str(path), incl_search_paths=[str(path.parent)])
    root = compiler.elaborate()
    rows = []
    for node in root.descendants(unroll=True):
        if isinstance(node, RegNode):
            row = dict(kind="Register", address=node.absolute_address,
                       width=node.get_property("regwidth"))
        elif isinstance(node, FieldNode):
            row = dict(kind="Field", address=node.parent.absolute_address,
                       msb=node.msb, lsb=node.lsb, access=node.get_property("sw").name)
        else:
            continue
        properties = set(node.list_properties())
        for key in ("name", "doc_remark", "doc_desc_title", "doc_internal_only"):
            if key in properties:
                value = node.get_property(key)
                if value:
                    row[key] = hex(value) if isinstance(value, int) else value
        description = node.get_property("desc")
        if description:
            row["description"] = description
        if isinstance(node, FieldNode):
            for key in ("onread", "onwrite"):
                effect = node.get_property(key)
                if effect is not None:
                    row[key] = effect.name
            reset = node.get_property("reset")
            if isinstance(reset, int):
                row["reset"] = hex(reset)
            elif reset is not None and hasattr(reset, "get_path"):
                row["reset"] = reset.get_path()
        rows.append(dict(row, path=node.get_path()))
    return rows


if __name__ == "__main__":
    with contextlib.redirect_stdout(sys.stderr):
        rows = read_catalog(sys.argv[1])
    print(json.dumps(rows, ensure_ascii=True))
