"""Time the selected-top Slang adapter with UI progress enabled, before Yosys."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time


def gpio_chain(folder, count):
    folder.mkdir()
    for i in range(count):
        (folder / f"gpio{i}.sv").write_text(
            f"module gpio{i}(inout AY,PAD,input en); tranif1(AY,PAD,en); nmos(AY,1'bx,~en); endmodule")
    pads = "".join(f"gpio{i} u{i}(AY[{i}],PAD[{i}],en);" for i in range(count))
    for i in range(7):
        body = f"level{i+1} u(AY,PAD,en);" if i < 6 else pads
        (folder / f"level{i}.sv").write_text(
            f"module level{i}(inout [11:0] AY,PAD,input en);{body} endmodule")
    top = folder / "top.sv"
    top.write_text("module top(inout [11:0] AY,PAD,input en,output ok);level0 io(AY,PAD,en);assign ok=en;endmodule")
    return top


def measure(engine, top, name, expected, repeats):
    files = sorted(str(f) for f in top.parent.rglob("*") if f.is_file())
    values = []
    for _ in range(repeats):
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp)
            (work / "request.json").write_text(json.dumps(dict(top=str(top), files=files)))

            def run(*args):
                output = subprocess.check_output(
                    [sys.executable, "-B", "-X", "utf8", str(engine), *args],
                    cwd=work, env=dict(os.environ, SIW_PROGRESS="1"))
                return json.loads(output)

            run()  # separate discovery and staging, like the GUI
            start = time.perf_counter()
            report = run(name)
            values.append(time.perf_counter() - start)
            if len(report["stopped"]) != expected:
                raise ValueError(report["warnings"][:3])
            digest = hashlib.sha256(json.dumps(report, sort_keys=True).encode())
            for unit in sorted(work.glob("unit*.sv")):
                digest.update(unit.read_bytes())
            print(name, expected, f"{values[-1]:.3f}s", len(report["locations"]), digest.hexdigest(), flush=True)
    print(f"Median: {statistics.median(values):.3f}s")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engine", type=Path, default=Path(__file__).resolve().parents[1] / "src/rtl")
    parser.add_argument("--c906", type=Path, help="all.sv in a dedicated OpenC906 fixture folder")
    parser.add_argument("--repeats", type=int, default=3)
    args = parser.parse_args()
    engine = (args.engine / "analyze.py").resolve()
    with tempfile.TemporaryDirectory() as tmp:
        for count in (1, 12):
            measure(engine, gpio_chain(Path(tmp) / str(count), count), "top", count, args.repeats)
        if args.c906:
            measure(engine, args.c906.resolve(), "openC906", 0, args.repeats)
