use super::*;
use crate::model::{End, Kind};
use std::collections::BTreeSet;
use std::path::PathBuf;

#[test]
fn original_indices() {
    let n:Netlist=serde_json::from_str(r#"{"modules":{"top":{"cells":{},"ports":{"a":{"direction":"input","offset":4,"upto":1,"bits":[2,3,4,5]},"y":{"direction":"output","offset":8,"bits":[2,3,4,5]}}}}}"#).unwrap();
    let p = n.project("top").unwrap();
    let p: Project = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    let w = &p.connections[0];
    assert_eq!(p.port(w.from).unwrap().slice(0, 2), "[6:7]");
    assert_eq!(p.port(w.to).unwrap().slice(0, 2), "[9:8]");
    let mut legacy = p.port(w.from).unwrap().clone();
    legacy.rtl_range = None;
    legacy.rtl_span = Some(("a".into(), 4));
    assert_eq!(legacy.slice(0, 2), "[5:4]");
}
fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/axis_uart")
}

#[test]
#[ignore = "requires pyslang and Yosys read_slang"]
fn project_defines_select_same_branch_during_discovery_compile_and_trace() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let rtl = root.join("rtl/src");
    let inc = root.join("rtl/common headers");
    let cfg = root.join("beyondrtl/defines.f");
    std::fs::create_dir_all(&rtl).unwrap();
    std::fs::create_dir_all(&inc).unwrap();
    std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    let top = rtl.join("entry.sv");
    std::fs::write(
        &top,
        r#"
`ifdef SYNTHESIS
    `include "model.svh"
    module synth(input logic a,b,output wire y);
        assign y = (`REV == 2) ? b : `DEFAULT_INPUT;
    endmodule
`else
    module behavior(input logic a,b,output wire y);
        assign y = a;
    endmodule
`endif"#,
    )
    .unwrap();
    std::fs::write(inc.join("model.svh"), "`define DEFAULT_INPUT a\n").unwrap();
    let check = |entry: TopImport, name: &str, expected: &str| {
        assert_eq!(entry.choices, [name]);
        let n = entry.compile(name).unwrap();
        let p = n.project(name).unwrap();
        let p = Project::decode(&serde_json::to_vec(&p).unwrap()).unwrap();
        let g = crate::trace::Graph::build(&p);
        let pin = |name: &str| g.pins.iter().position(|p| p.name == name).unwrap();
        for input in ["a", "b"] {
            assert_eq!(
                g.query(pin(input), None).pins.contains(&pin("y")),
                input == expected
            );
        }
    };
    check(TopImport::open(&top).unwrap(), "behavior", "a");
    std::fs::write(
        &cfg,
        "+define+SYNTHESIS\n+define+REV=1\n+incdir+../rtl/common headers\n",
    )
    .unwrap();
    let entry = TopImport::open(&top).unwrap();
    let settings = defines::Settings::load(Some(&cfg), &["REV=2".into()]).unwrap();
    std::fs::write(&cfg, "// cleared\n").unwrap();
    check(entry, "synth", "a");
    check(TopImport::configured(&top, settings).unwrap(), "synth", "b");
    check(TopImport::open(&top).unwrap(), "behavior", "a");
}

#[test]
#[ignore = "requires pyslang and Yosys read_slang"]
fn mixed_timescale_package_and_explicit_units() {
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path().join("top.sv");
    std::fs::write(
        dir.path().join("cfg.sv"),
        "package cfg; parameter real GAIN=2.0; endpackage",
    )
    .unwrap();
    std::fs::write(
        &top,
        r#"
`timescale 10ns/1ps
module top(input logic a,en,output reg y);
    timeunit 1fs; timeprecision 1fs;
    import cfg::*;
    real td;
    assign td = en ? GAIN : 1.0;
    always @(a) y <= #(td) a;
endmodule"#,
    )
    .unwrap();
    let n = TopImport::open(&top).unwrap().compile("top").unwrap();
    let p = n.project("top").unwrap();
    let g = crate::trace::Graph::build(&p);
    let pin = |name: &str| g.pins.iter().position(|p| p.name == name).unwrap();
    for input in ["a", "en"] {
        assert!(g.query(pin(input), None).pins.contains(&pin("y")));
    }
}

fn signal(project: &Project, end: End) -> (&str, &str, usize) {
    let i = &project.instances[&end.instance];
    let owner = i.rtl_cell.as_deref().unwrap_or(&i.name);
    let label = &project.port(end).unwrap().name;
    if let Some((name, range)) = label.strip_suffix(']').and_then(|s| s.rsplit_once('[')) {
        let low = range.rsplit(':').next().unwrap().parse().unwrap();
        (owner, name, low)
    } else {
        (owner, label, 0)
    }
}

// Independent oracle: reconstruct every scalar sink and its net ID directly
// from the elaborator, without using the importer's span grouping algorithm.
fn verify_module(n: &Netlist, key: &str, p: &Project) -> usize {
    let module = &n.modules[key];
    let mut expected = BTreeMap::new();
    for (name, port) in &module.ports {
        if port.direction == "output" {
            for (i, bit) in port.bits.iter().enumerate() {
                expected.insert(("$outputs", name.as_str(), i), bit.clone());
            }
        }
    }
    for (owner, cell) in &module.cells {
        for (pin, bits) in &cell.connections {
            if cell.port_directions[pin] == "input" {
                for (i, bit) in bits.iter().enumerate() {
                    expected.insert((owner.as_str(), pin.as_str(), i), bit.clone());
                }
            }
        }
    }
    let mut actual = BTreeMap::new();
    for w in &p.connections {
        let (driver, output, low) = signal(p, w.from);
        let (sink, input, offset) = signal(p, w.to);
        for i in 0..usize::from(w.width) {
            let bit = match driver {
                "$inputs" => module.ports[output].bits[low + i].clone(),
                "$constants" => Bit::Literal(output.strip_prefix("1'b").unwrap().to_owned()),
                other => {
                    assert_eq!(module.cells[other].port_directions[output], "output");
                    module.cells[other].connections[output][low + i].clone()
                }
            };
            assert!(actual.insert((sink, input, offset + i), bit).is_none());
        }
    }
    assert_eq!(actual, expected, "Incorrect connectivity in {}", p.name);
    actual.len()
}
fn verify_uart(n: &Netlist) {
    assert_eq!(n.choices().len(), 3);
    for (key, name) in n.choices() {
        let p = n.project(&key).unwrap();
        let count = verify_module(n, &key, &p);
        let ffs = p
            .instances
            .values()
            .filter(|i| p.definitions[&i.definition].kind == Kind::Sequential)
            .count();
        assert_eq!(
            ffs,
            match name.as_str() {
                "uart" => 0,
                "uart_rx" => 9,
                "uart_tx" => 6,
                _ => panic!("unexpected module"),
            }
        );
        println!(
            "{name}: {} instances, {} wires, {count} scalar sink bits, {ffs} FF cells",
            p.instances.len(),
            p.connections.len()
        );
    }
    // Independent of synthesis JSON: expected named connections from uart.v.
    let p = n.project("uart").unwrap();
    let mut links = BTreeSet::new();
    for w in &p.connections {
        let (a, b, _) = signal(&p, w.from);
        let (c, d, _) = signal(&p, w.to);
        links.insert((a, b, c, d, w.width));
    }
    let mut expected = BTreeSet::new();
    for child in ["uart_rx_inst", "uart_tx_inst"] {
        for (pin, width) in [("clk", 1), ("rst", 1), ("prescale", 16)] {
            expected.insert(("$inputs", pin, child, pin, width));
        }
    }
    for (child, pin, top, width) in [
        ("uart_rx_inst", "rxd", "rxd", 1),
        ("uart_rx_inst", "m_axis_tready", "m_axis_tready", 1),
        ("uart_tx_inst", "s_axis_tdata", "s_axis_tdata", 8),
        ("uart_tx_inst", "s_axis_tvalid", "s_axis_tvalid", 1),
    ] {
        expected.insert(("$inputs", top, child, pin, width));
    }
    for (child, pin, top, width) in [
        ("uart_tx_inst", "busy", "tx_busy", 1),
        ("uart_rx_inst", "busy", "rx_busy", 1),
        ("uart_tx_inst", "txd", "txd", 1),
        ("uart_tx_inst", "s_axis_tready", "s_axis_tready", 1),
        ("uart_rx_inst", "frame_error", "rx_frame_error", 1),
        ("uart_rx_inst", "overrun_error", "rx_overrun_error", 1),
        ("uart_rx_inst", "m_axis_tdata", "m_axis_tdata", 8),
        ("uart_rx_inst", "m_axis_tvalid", "m_axis_tvalid", 1),
    ] {
        expected.insert((child, pin, "$outputs", top, width));
    }
    assert_eq!(links, expected);
}
#[test]
fn uart_netlist_matches_source_and_every_sink_bit() {
    verify_uart(&Netlist::read(&fixture().join("netlist.json")).unwrap());
}
#[test]
fn full_uart16550_saved_hierarchy_matches_every_netlist_sink() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/uart16550");
    let n = Netlist::read(&dir.join("netlist.json")).unwrap();
    let mut root = crate::project_files::load(&dir).unwrap();
    assert!(!root.notes.is_empty() && !root.rdl.sources.is_empty());
    fn check_notes(sheet: &Project, tree: &crate::notes::NoteTree) -> usize {
        let mut count = 0;
        for (&owner, note) in tree {
            for entry in note.functions.iter().chain(&note.checks) {
                assert!(!entry.title.is_empty());
                let mut refs = 0;
                for part in &entry.body {
                    if let crate::notes::Part::Reference { target, label } = part {
                        assert_eq!(
                            crate::notes::resolve(sheet, owner, *target).unwrap().label,
                            *label
                        );
                        refs += 1;
                    }
                }
                assert!(refs > 0);
                count += 1;
            }
            if !note.children.is_empty() {
                let ty = sheet.definitions[&sheet.instances[&owner].definition]
                    .rtl_type
                    .as_ref()
                    .unwrap();
                let mut child = sheet.modules[ty].clone();
                child.modules = sheet.modules.clone();
                child.rdl = sheet.rdl.clone();
                count += check_notes(&child, &note.children);
            }
        }
        count
    }
    assert!(check_notes(&root, &root.notes) >= 29);
    root.notes.clear();
    root.rdl = Default::default();
    assert!(root == n.project("uart_top").unwrap());
    let mut total = verify_module(&n, "uart_top", &root);
    assert_eq!(root.modules.len(), 9);
    for (key, p) in &root.modules {
        total += verify_module(&n, key, p);
    }
    println!("UART16550 verified {total} scalar sink bits");
}

#[test]
#[ignore = "requires Yosys"]
fn top_file_import_skips_unused_rtl_and_limits_top_choices() {
    let temp = tempfile::tempdir().unwrap();
    for dir in ["sub dir", "inc"] {
        std::fs::create_dir(temp.path().join(dir)).unwrap();
    }
    std::fs::write(temp.path().join("inc/width.svh"), "`define DATA_BITS 4\n").unwrap();
    std::fs::write(temp.path().join("sub dir/child.sv"),"`include \"width.svh\"\nmodule child(input [`DATA_BITS-1:0] a, output [3:0] b);assign b=a;endmodule").unwrap();
    std::fs::write(temp.path().join("top.v"),"module top(input [3:0] a,output [3:0] b);child u(a,b);endmodule\nmodule other(input a,output b);assign b=a;endmodule").unwrap();
    std::fs::write(
        temp.path().join("broken.sv"),
        "module unused(!! syntax error",
    )
    .unwrap();
    let input = TopImport::open(&temp.path().join("top.v")).unwrap();
    assert_eq!(input.choices, ["other", "top"]);
    let netlist = input.compile("top").unwrap();
    let p = netlist.project("top").unwrap();
    assert!(p.modules.contains_key("child"));
    assert!(p.connections.iter().any(|w| w.width == 4));
}

#[test]
#[ignore = "requires Yosys"]
fn full_uart_from_top_file() {
    let n = TopImport::open(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("examples/uart16550")
            .join("rtl/uart_top.v"),
    )
    .unwrap()
    .compile("uart_top")
    .unwrap();
    let p = n.project("uart_top").unwrap();
    assert!(p.modules.len() >= 9);
    if super::slang::Slang::installed().is_some() {
        assert!(p
            .modules
            .values()
            .any(|sheet| sheet
                .instances
                .values()
                .any(
                    |i| sheet.definitions[&i.definition].kind == Kind::Sequential
                        && i.rtl_source
                            .as_ref()
                            .is_some_and(|s| s.contains("uart_regs.v:"))
                )));
    }
    assert!(verify_module(&n, "uart_top", &p) > 0);
    for (key, m) in &p.modules {
        verify_module(&n, key, m);
    }
}

#[test]
#[ignore = "requires Yosys"]
fn ambiguous_active_module_is_isolated_and_inactive_branch_is_ignored() {
    let temp = tempfile::tempdir().unwrap();
    let top = temp.path().join("entry.sv");
    for sub in ["ip_a", "ip_b"] {
        let dir = temp.path().join(sub);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(
            dir.join("impl.v"),
            "module child(output y);assign y=1;endmodule",
        )
        .unwrap();
    }
    std::fs::write(
        &top,
        "module chosen(output y); if (0) child u(y); else assign y=1; endmodule",
    )
    .unwrap();
    assert!(TopImport::open(&top).unwrap().compile("chosen").is_ok());
    std::fs::write(&top, "module chosen(output y); child u(y); endmodule").unwrap();
    let n = TopImport::open(&top).unwrap().compile("chosen").unwrap();
    assert!(n.stopped.contains("child"));
    let error = n.warnings.join(" ");
    assert!(
        error.contains("Ambiguous module child")
            && error.contains("ip_a")
            && error.contains("ip_b")
    );
    std::fs::write(&top, "module broken(!!").unwrap();
    assert!(TopImport::open(&top).is_err());
}

#[test]
#[ignore = "requires pyslang and Yosys read_slang"]
fn missing_cell_keeps_positional_holes_and_warns() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("top.sv");
    std::fs::write(
        &file,
        "module top(input a, output b); unknown u(a,,b); endmodule",
    )
    .unwrap();
    let net = TopImport::open(&file).unwrap().compile("top").unwrap();
    assert!(net.warnings.iter().any(|w| w.contains("unknown")));
    let p = net.project("top").unwrap();
    assert!(p.modules.is_empty());
    assert!(!p
        .definitions
        .values()
        .flat_map(|d| &d.ports)
        .any(|q| q.name == "p1"));
    assert_eq!(p.connections.len(), 2);
    assert!(p
        .definitions
        .values()
        .any(|d| d.ports.iter().any(|p| p.name == "p2" && p.output)));
    std::fs::write(
        &file,
        "module top(input a, output b); wire w; unknown u(.x(w)); assign b=a; endmodule",
    )
    .unwrap();
    let net = TopImport::open(&file).unwrap().compile("top").unwrap();
    assert!(net.stopped.contains("unknown"));
}

#[test]
#[ignore = "requires pyslang and Yosys read_slang"]
fn mixed_partial_bus_isolated_after_save() {
    const FLAG: &str = "SIW_TEST_OFFLINE_MIXED";
    if std::env::var_os(FLAG).is_some() {
        let root = Path::new(".");
        assert_eq!(std::fs::read_dir(root).unwrap().count(), 1);
        let mut p = Project::load(root).unwrap();
        check_mixed(&p);
        let graph = crate::trace::Graph::build(&p);
        let pin = graph.pins.iter().find(|p| p.name == "en").unwrap();
        let end = End {
            instance: pin.block[0],
            port: pin.id,
        };
        p.connections.retain(|w| w.from != end);
        p.save(root).unwrap();
        let edited = Project::load(root).unwrap();
        let graph = crate::trace::Graph::build(&edited);
        let idx = |name: &str| graph.pins.iter().position(|p| p.name == name).unwrap();
        assert!(graph.query(idx("en"), Some(idx("q"))).pins.is_empty());
        assert!(!graph.query(idx("clk"), Some(idx("q"))).pins.is_empty());
        println!("offline trace verified");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("mixed.sv");
    std::fs::write(
        &file,
        r#"
module mixed(input logic clk, en, d, other, output logic q, output wire direct);
  wire pre = en & d;
  real voltage;
  wire [1:0] value;
  always_comb voltage = pre ? 3.3 : 0.0;
  assign value[0] = voltage > 2.5;
  assign value[1] = other;
  always_ff @(posedge clk) q <= value[0];
  assign direct = value[1];
  initial begin $display("test"); $shm_open("trace"); end
  assert property (@(posedge clk) en |=> q);
endmodule"#,
    )
    .unwrap();
    let net = TopImport::open(&file).unwrap().compile("mixed").unwrap();
    assert!(net.warnings.iter().any(|w| w.contains("Real-valued")));
    check_mixed(&net.project("mixed").unwrap());
    let p = net.outline("mixed", &mut vec![]).unwrap();
    check_mixed(&p);
    let saved = tempfile::tempdir().unwrap();
    p.save(saved.path()).unwrap();
    drop((net, p));
    dir.close().unwrap();
    assert!(!file.exists());
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "rtl::tests::mixed_partial_bus_isolated_after_save",
            "--nocapture",
        ])
        .current_dir(saved.path())
        .env(FLAG, "1")
        .env("PATH", "")
        .env("LOCALAPPDATA", saved.path())
        .env("BEYONDRTL_YOSYS", saved.path().join("absent-yosys"))
        .env(
            "BEYONDRTL_SLANG_PYTHON",
            saved.path().join("absent-python"),
        )
        .output()
        .unwrap();
    assert!(
        out.status.success()
            && String::from_utf8_lossy(&out.stdout).contains("offline trace verified"),
        "{out:?}"
    );
}

fn check_mixed(p: &Project) {
    let g = crate::trace::Graph::build(p);
    let pin = |name: &str| g.pins.iter().position(|p| p.name == name).unwrap();
    for a in ["clk", "en", "d", "other"] {
        let r = g.query(pin(a), None);
        assert_eq!(r.pins.contains(&pin("q")), a != "other", "{a}");
        assert_eq!(r.pins.contains(&pin("direct")), a == "other", "{a}");
    }
}

#[test]
fn ff_data_keeps_lanes_but_enable_clock_reset_fan_out() {
    let n: Netlist = serde_json::from_value(serde_json::json!({"modules":{"top":{
        "ports":{"lo":{"direction":"input","bits":[2]},"hi":{"direction":"input","bits":[3]},
            "clk":{"direction":"input","bits":[4]},"rst":{"direction":"input","bits":[5]},
            "en":{"direction":"input","bits":[6]},"y0":{"direction":"output","bits":[10]},
            "y1":{"direction":"output","bits":[11]}},
        "cells":{
            "inv":{"type":"$not","port_directions":{"A":"input","Y":"output"},
                "connections":{"A":[2,3],"Y":[8,9]}},
            "ff":{"type":"$adffe","port_directions":{"CLK":"input","ARST":"input","EN":"input","D":"input","Q":"output"},
                "connections":{"CLK":[4],"ARST":[5],"EN":[6],"D":[8,9],"Q":[10,11]}}
        }
    }}})).unwrap();
    let p = n.project("top").unwrap();
    let mut p: Project = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
    let path = |sheet: &Project, from: &str, to: &str| {
        let g = crate::trace::Graph::build(sheet);
        let pin = |s: &str| g.pins.iter().position(|p| p.name == s).unwrap();
        !g.query(pin(from), Some(pin(to))).pins.is_empty()
    };
    let compact = n.outline("top", &mut vec![]).unwrap();
    let compact = Project::decode(&serde_json::to_vec(&compact).unwrap()).unwrap();
    let cg = crate::trace::Graph::build(&compact);
    assert_eq!(
        cg.stages
            .values()
            .map(|s| s.label())
            .collect::<BTreeSet<_>>(),
        BTreeSet::from(["FF clock", "FF data", "FF reset", "FF enable"])
    );
    for a in ["lo", "hi", "clk", "rst", "en"] {
        for y in ["y0", "y1"] {
            assert_eq!(path(&compact, a, y), path(&p, a, y));
        }
        assert_eq!(path(&p, a, "y0"), a != "hi", "{a}");
        assert_eq!(path(&p, a, "y1"), a != "lo", "{a}");
    }
    let graph = crate::trace::Graph::build(&p);
    for (name, role) in [
        ("D", "data"),
        ("CLK", "clock"),
        ("ARST", "reset"),
        ("EN", "enable"),
    ] {
        let n = graph.pins.iter().position(|pin| pin.name == name).unwrap();
        assert_eq!(graph.input_roles.get(&n), Some(&role));
        assert!(graph.down[n]
            .iter()
            .all(|&i| graph.edges[i].kind.evidence() == "confirmed"));
    }
    let ff = p
        .definitions
        .values_mut()
        .find(|d| d.kind == Kind::Sequential)
        .unwrap();
    ff.ports
        .iter_mut()
        .find(|p| p.name == "D")
        .unwrap()
        .rtl_span = None;
    assert!(path(&p, "lo", "y1"));
    let widened = crate::trace::Graph::build(&p);
    assert!(widened
        .edges
        .iter()
        .any(|e| widened.pins[e.a].name == "D" && e.kind.evidence() == "conservative"));
    assert!(widened
        .uncertain_fanin
        .iter()
        .any(|&n| widened.pins[n].name == "y1"));
    p.connections.retain(|w| {
        w.from.port
            != p.definitions
                .values()
                .flat_map(|d| d.ports.iter())
                .find(|q| q.name == "lo")
                .unwrap()
                .id
    });
    assert!(!path(&p, "lo", "y0"));
}

#[test]
#[ignore = "requires pyslang and Yosys read_slang"]
fn parameterized_generate_interface_and_real_functions() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/slang");
    for (file, top) in [
        ("fabric", "fabric"),
        ("function_real", "top"),
        ("loops", "t"),
        ("grid", "grid"),
    ] {
        let net = TopImport::open(&root.join(format!("{file}.sv")))
            .unwrap()
            .compile(top)
            .unwrap_or_else(|e| panic!("{file}: {e}"));
        let p = net.project(top).unwrap_or_else(|e| panic!("{file}: {e}"));
        for (key, child) in &p.modules {
            verify_module(&net, key, child);
        }
        assert!(verify_module(&net, top, &p) > 0);
        let g = crate::trace::Graph::build(&p);
        if file == "function_real" {
            for name in ["code", "en"] {
                let start = g.pins.iter().position(|p| p.name == name).unwrap();
                assert!(g
                    .query(start, None)
                    .pins
                    .iter()
                    .any(|&n| g.pins[n].name == "y"));
            }
        }
        if file == "loops" {
            assert_eq!(
                p.instances
                    .values()
                    .filter(|i| i.name.starts_with("u_SIW_analog"))
                    .count(),
                4
            );
        }
        if file == "grid" {
            assert!(net.warnings.iter().any(|w| w.contains("flattened preview")));
            assert_eq!(
                p.instances
                    .values()
                    .filter(|i| p.definitions[&i.definition]
                        .rtl_type
                        .as_deref()
                        .is_some_and(|k| k.starts_with("SIW_analog_")))
                    .count(),
                6
            );
            let m = &net.modules["grid"];
            for (tap, bit) in [15, 6, 29].into_iter().enumerate() {
                // The three selected lanes have INV=1. Follow the inverter
                // rather than assuming that the sampled net aliases the input.
                let drivers: Vec<_> = m
                    .cells
                    .values()
                    .filter(|c| c.ty == "$not")
                    .flat_map(|c| c.connections["Y"].iter().zip(&c.connections["A"]))
                    .filter(|(y, _)| **y == m.ports["tap"].bits[tap])
                    .map(|(_, a)| a)
                    .collect();
                assert_eq!(drivers, [&m.ports["data"].bits[bit]]);
            }
        }
    }
}

#[test]
#[ignore = "optional local OpenC906 netlist (SIW_C906_JSON)"]
fn c906_projection() {
    let Some(path) = std::env::var_os("SIW_C906_JSON") else {
        return;
    };
    let net = Netlist::read(Path::new(&path)).unwrap();
    let now = std::time::Instant::now();
    let p = net.project("openC906").unwrap();
    assert_eq!(p.modules.len(), 2024);
    let sinks: usize = std::iter::once(("openC906", &p))
        .chain(p.modules.iter().map(|(k, m)| (k.as_str(), m)))
        .map(|(k, m)| verify_module(&net, k, m))
        .sum();
    println!(
        "OpenC906: {} sheets, {sinks} sink bits, {:?}",
        p.modules.len() + 1,
        now.elapsed()
    );
}

#[test]
#[ignore = "requires pyslang and Yosys read_slang"]
fn qualified_package_type_across_files() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source.sv");
    std::fs::write(
        dir.path().join("types.sv"),
        "package bus; typedef logic [7:0] data_t; endpackage",
    )
    .unwrap();
    std::fs::write(
        &file,
        "module top(input bus::data_t a, output bus::data_t y); assign y=a; endmodule",
    )
    .unwrap();
    let n = TopImport::open(&file).unwrap().compile("top").unwrap();
    assert_eq!(verify_module(&n, "top", &n.project("top").unwrap()), 8);
}

#[test]
#[ignore = "requires pyslang"]
fn ambiguous_cells_and_driver_conflicts_stop_trace() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source.sv");
    for body in [
        "wire [3:0] w; assign w[1:0]=a; missing u(.p(w));",
        "wire w; missing u(.p(w)); missing v(.p(w)); assign y=w;",
        "missing u(.p(a)); missing v(.p(y));",
    ] {
        std::fs::write(
            &file,
            format!("module top(input [3:0] a,output [3:0] y); {body} endmodule"),
        )
        .unwrap();
        let n = TopImport::open(&file).unwrap().compile("top").unwrap();
        assert!(n.stopped.contains("missing"));
        n.outline("top", &mut vec![]).unwrap();
    }
    std::fs::write(
        &file,
        "module top(input [3:0] a,output [3:0] y);assign y=a; assign y[1:0]=a[3:2];endmodule",
    )
    .unwrap();
    let (p, w) = TopImport::open(&file).unwrap().design("top").unwrap();
    assert!(w.iter().any(|m| m.contains("overlapping drivers")), "{w:?}");
    let p = Project::decode(&p.snapshot_bytes().unwrap()).unwrap();
    let g = crate::trace::Graph::build(&p);
    let pin = |s: &str| g.labels.iter().position(|v| v == s).unwrap_or_else(|| panic!("{s} {:?}",g.labels));
    assert_eq!(g.failed.len(), 1);
    for (slice, connected) in [("1:0",false),("3:2",true)] {
        let a = pin(&format!("top/$inputs.a[{slice}]"));
        let y = pin(&format!("top/$outputs.y[{slice}]"));
        assert_eq!(g.query(a, None).pins.contains(&y), connected);
    }
}

#[test]
#[ignore = "requires pyslang and Yosys read_slang"]
fn mixed_regression_through_import_and_trace() {
    check_mixed_cases(include_str!("../../tests/fixtures/slang/mixed.json"));
}

#[test]
#[ignore = "requires pyslang and Yosys read_slang"]
fn opaque_leaf_does_not_absorb_parent_logic() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source.sv");
    std::fs::write(
        &file,
        r#"
module sensor(input a, b, output y);
  real v;
  task sample(input logic x); v = x ? 2.5 : 0.0; endtask
  always_comb sample(a);
  assign y = v > 1.0;
endmodule
module top(input a, b, clk, enable, outside, output logic q, output direct);
  wire pre = a & enable;
  wire value;
  sensor u_sensor(pre,b,value);
  always_ff @(posedge clk) q <= value;
  assign direct = ~outside;
endmodule
"#,
    )
    .unwrap();
    let net = TopImport::open(&file).unwrap().compile("top").unwrap();
    assert!(net
        .warnings
        .iter()
        .any(|w| w.contains("Analog blackbox top.u_sensor.y")));
    let p = net.project("top").unwrap();
    assert_eq!(p.modules.len(), 1);
    let saved = tempfile::tempdir().unwrap();
    p.save(saved.path()).unwrap();
    drop((p, net));
    dir.close().unwrap();
    let p = Project::load(saved.path()).unwrap();
    let g = crate::trace::Graph::build(&p);
    let pin = |s: &str| {
        *g.interface_pins
            .iter()
            .find(|&&i| g.pins[i].name == s)
            .unwrap()
    };
    for name in ["a", "enable", "b", "clk", "outside"] {
        let result = g.query(pin(name), None);
        assert_eq!(result.pins.contains(&pin("q")), name != "outside", "{name}");
        assert_eq!(
            result.pins.contains(&pin("direct")),
            name == "outside",
            "{name}"
        );
    }
}

#[test]
#[ignore = "requires pyslang and Yosys read_slang"]
fn mixed_real_hierarchy() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source.sv");
    std::fs::write(&file, "module top(input real voltage,input shortreal offset,input realtime ref_time,input logic en,output real out,output logic flag);
        real link; child u(voltage,offset,link); assign out=link; assign flag=(out>ref_time)&&en; endmodule
        module child(input real v,input shortreal a,output real x); assign x=v+a; endmodule").unwrap();
    let bytes = {
        let n = TopImport::open(&file).unwrap().compile("top").unwrap();
        serde_json::to_vec(&n.project("top").unwrap()).unwrap()
    };
    drop(dir);
    let mut p = Project::decode(&bytes).unwrap();
    for (name, label) in [
        ("voltage", "real"),
        ("offset", "shortreal"),
        ("ref_time", "realtime"),
        ("x", "real"),
        ("out", "real"),
    ] {
        let port = p
            .definitions
            .values()
            .flat_map(|d| &d.ports)
            .find(|q| q.name == name)
            .unwrap();
        assert_eq!(port.width, 1);
        assert_eq!(port.type_label(), label);
    }
    let to = p
        .connections
        .iter()
        .find(|w| p.port(w.from).unwrap().real_type.is_some())
        .unwrap()
        .to;
    assert!(p.set_source_range(to, 0, 0).is_err());
    let g = crate::trace::Graph::build(&p);
    let pin = |name: &str| {
        g.interface_pins
            .iter()
            .copied()
            .find(|&i| g.pins[i].block.len() == 1 && g.pins[i].name == name)
            .unwrap()
    };
    for name in ["voltage", "offset", "ref_time", "en"] {
        let reached = g.query(pin(name), None);
        assert!(reached.pins.contains(&pin("flag")), "{name}");
        assert_eq!(
            reached.pins.contains(&pin("out")),
            matches!(name, "voltage" | "offset"),
            "{name}"
        );
    }
}

fn check_real_array_trace(p: &Project) {
    let g = crate::trace::Graph::build(p);
    let pin = |name: &str| {
        g.interface_pins
            .iter()
            .copied()
            .find(|&i| g.pins[i].block.len() == 1 && g.pins[i].name == name)
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    for i in 0..24 {
        let name = format!("AINS[{i}]");
        let reached = g.query(pin(&name), None);
        assert_eq!(reached.pins.contains(&pin("flag")), i == 21, "{name}");
        assert_eq!(reached.pins.contains(&pin("other")), i == 2, "{name}");
        let port = p
            .definitions
            .values()
            .flat_map(|d| &d.ports)
            .find(|q| q.name == name)
            .unwrap();
        assert_eq!(port.width, 1);
        assert_eq!(port.type_label(), "real");
    }
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn compilation_units_keep_header_and_private_types() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("chip.sv");
    std::fs::write(
        dir.path().join("types.svh"),
        r#"`ifndef PAD_TYPES
`define PAD_TYPES
typedef struct packed {logic a; logic b;} s_pad2tm;
typedef struct packed {logic x; logic y;} s_tm2pad;
`endif
"#,
    )
    .unwrap();
    std::fs::write(
        &file,
        r#"`include "types.svh"
typedef logic [7:0] data_t;
module chip(input data_t data, input real a, output logic y, output logic z);
io u(data[1:0],y);
assign z=a>0.0;
endmodule"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("io.sv"),
        r#"`include "types.svh"
typedef logic [1:0] data_t;
module io(input data_t data, output logic y);
s_pad2tm t;
assign t=data;
(* siw_block="select_pad" *) assign y=t.a;
endmodule"#,
    )
    .unwrap();
    let n = TopImport::open(&file).unwrap().compile("chip").unwrap();
    assert!(n.stopped.is_empty(), "{:?}", n.warnings);
    assert_eq!(n.modules["chip"].ports["data"].bits.len(), 8);
    assert_eq!(n.modules["io"].ports["data"].bits.len(), 2);
    assert!(
        n.regions.values().any(|v| v == "select_pad"),
        "{:?}",
        n.warnings
    );
    let p = n.outline("chip", &mut Vec::new()).unwrap();
    let g = crate::trace::Graph::build(&p);
    let pin = |s: &str| {
        g.interface_pins
            .iter()
            .copied()
            .find(|&i| g.pins[i].block.len() == 1 && g.pins[i].name == s)
            .unwrap()
    };
    let r = g.query(pin("a"), None);
    assert!(r.pins.contains(&pin("z")) && !r.pins.contains(&pin("y")));
    let digital = g.query(pin("data[1:0]"), None);
    assert!(digital.pins.contains(&pin("y")) && !digital.pins.contains(&pin("z")));
    let unused = g.query(pin("data[7:2]"), None);
    assert!(!unused.pins.contains(&pin("y")) && !unused.pins.contains(&pin("z")));
}

#[test]
#[ignore = "requires pyslang and Yosys read_slang"]
fn real_array_hierarchy() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("chip.sv");
    std::fs::write(
        &file,
        "module chip(input real AINS [24], output logic flag, output logic other);
  child #(.N(24)) u_atop(.a(AINS), .y(flag));
  scalar u_scalar(AINS[2], other);
endmodule
module child #(parameter N=1)(input real a[N-1:0], output logic y);
  assign y=a[2]>0.0;
endmodule
module scalar(input real v, output logic y); assign y=v<0.0; endmodule",
    )
    .unwrap();
    let n = TopImport::open(&file).unwrap().compile("chip").unwrap();
    assert!(n.stopped.is_empty(), "{:?}", n.warnings);
    let p = n.project("chip").unwrap();
    check_real_array_trace(&p);
    let saved = Project::decode(&serde_json::to_vec(&p).unwrap()).unwrap();
    check_real_array_trace(&saved);
    let dst = tempfile::tempdir().unwrap();
    crate::audit::save(&p, dst.path()).unwrap();
    check_real_array_trace(&crate::project_files::load(dst.path()).unwrap());
}

#[test]
#[ignore = "requires pyslang and Yosys read_slang"]
fn real_array_specializations() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("chip.sv");
    std::fs::write(
        &file,
        "module chip(input shortreal x[4:6], input shortreal z[1],
        output shortreal y[4:6], output shortreal q[1]);
        shortreal link[4:6]; child #(3) u(x,link); assign y=link; child #(1) v(z,q); endmodule
        module child #(parameter N=1)(input shortreal a[N], output shortreal b[N]);
        assign b[0]=a[N-1]; endmodule",
    )
    .unwrap();
    let n = TopImport::open(&file).unwrap().compile("chip").unwrap();
    assert!(n.stopped.is_empty(), "{:?}", n.warnings);
    let p = n.project("chip").unwrap();
    let g = crate::trace::Graph::build(&p);
    let pin = |name: &str| {
        g.interface_pins
            .iter()
            .copied()
            .find(|&i| g.pins[i].block.len() == 1 && g.pins[i].name == name)
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    for (src, dst) in [("x[6]", "y[4]"), ("z[0]", "q[0]")] {
        let port = p
            .definitions
            .values()
            .flat_map(|d| &d.ports)
            .find(|q| q.name == dst)
            .unwrap();
        assert_eq!(port.type_label(), "shortreal");
        assert!(g.query(pin(src), None).pins.contains(&pin(dst)), "{src}");
        assert!(!g.query(pin("x[4]"), None).pins.contains(&pin(dst)));
    }
}

#[test]
#[ignore = "requires pyslang and Yosys read_slang"]
fn mixed_extended_boundaries() {
    check_mixed_cases(include_str!(
        "../../tests/fixtures/slang/mixed_extended.json"
    ));
}

fn check_mixed_cases(data: &str) {
    #[derive(Deserialize)]
    struct Case {
        name: String,
        src: String,
        expected: BTreeSet<String>,
        review: Option<String>,
        #[serde(default)]
        level: String,
    }
    let cases: Vec<Case> = serde_json::from_str(data).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source.sv");
    let mut failures = Vec::new();
    for c in cases {
        std::fs::write(&file, c.src).unwrap();
        let result = TopImport::open(&file).and_then(|top| top.compile("top"));
        if let Some(reason) = c.review {
            let net = result.unwrap_or_else(|e| panic!("{}: {e}",c.name));
            let mut messages = net.warnings.clone();
            let p = net.outline("top", &mut messages).unwrap();
            let p = Project::decode(&p.snapshot_bytes().unwrap()).unwrap();
            let g = crate::trace::Graph::build(&p);
            assert!(messages.iter().any(|m|m.contains(&reason)), "{} {messages:?}",c.name);
            assert_eq!(g.failed.len(),1,"{}",c.name);
            let target = g.labels.iter().position(|v| v == "top/$outputs.y").unwrap();
            for &id in &g.interface_pins {
                if g.labels[id].starts_with("top/$inputs.") {
                    assert!(!g.query(id,None).pins.contains(&target), "{}", c.name);
                }
            }
            continue;
        }
        match result {
            Err(e) => failures.push(format!("{}: {e}", c.name)),
            Ok(n) => {
                if matches!(c.level.as_str(), "blackbox" | "conservative") {
                    let warning = format!("Analog {} top.y", c.level);
                    assert!(
                        n.warnings.iter().any(|w| w.contains(&warning)),
                        "{}: {:?}",
                        c.name,
                        n.warnings
                    );
                }
                let p = n.project("top").unwrap();
                let p = Project::decode(&serde_json::to_vec(&p).unwrap()).unwrap();
                if matches!(
                    c.name.as_str(),
                    "delay_variable" | "delay_clock" | "delay_wire"
                ) {
                    let g = crate::trace::Graph::build(&p);
                    let start = g.pins.iter().position(|pin| pin.name == "en").unwrap();
                    assert!(
                        g.query(start, None)
                            .pins
                            .iter()
                            .any(|&i| g.pins[i].name.starts_with("timing")),
                        "{}",
                        c.name
                    );
                }
                if !c.level.is_empty() {
                    let prefix = format!("SIW_analog_{}_", c.level);
                    assert!(
                        p.definitions.values().any(|d| d
                            .rtl_type
                            .as_deref()
                            .is_some_and(|t| t.starts_with(&prefix))
                            && (c.level != "state" || d.kind == Kind::Sequential)),
                        "{}",
                        c.name
                    );
                }
                let graph = crate::trace::Graph::build(&p);
                if c.name == "opaque" {
                    let pin = |s: &str| graph.pins.iter().position(|p| p.name == s).unwrap();
                    for (source, hit) in [
                        ("offset[0]", true),
                        ("offset[7:1]", false),
                        ("code", false),
                        ("limit", false),
                    ] {
                        assert_eq!(
                            graph.query(pin(source), None).pins.contains(&pin("other")),
                            hit
                        );
                    }
                }
                let target = graph.pins.iter().position(|p| p.name == "y").unwrap();
                let actual: BTreeSet<_> = graph
                    .interface_pins
                    .iter()
                    .filter_map(|&i| {
                        let port = &graph.pins[i];
                        (port.output && !graph.query(i, Some(target)).pins.is_empty())
                            .then(|| port.name.clone())
                    })
                    .collect();
                let outline = n.outline("top", &mut vec![]).unwrap();
                let offline = Project::decode(&serde_json::to_vec(&outline).unwrap()).unwrap();
                let graph = crate::trace::Graph::build(&offline);
                let target = graph
                    .interface_pins
                    .iter()
                    .copied()
                    .find(|&i| !graph.pins[i].output && graph.pins[i].name == "y")
                    .unwrap();
                let compact: BTreeSet<_> = graph
                    .interface_pins
                    .iter()
                    .filter_map(|&i| {
                        let q = &graph.pins[i];
                        (q.output && !graph.query(i, Some(target)).pins.is_empty())
                            .then(|| q.name.clone())
                    })
                    .collect();
                assert_eq!(compact, actual, "contracted {}", c.name);
                if actual != c.expected {
                    failures.push(format!(
                        "{}: {:?} expected {:?}",
                        c.name, actual, c.expected
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
#[ignore = "requires pyslang and Yosys read_slang"]
fn shared_loop_counter_and_reversed_ff_lanes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source.sv");
    std::fs::write(
        &file,
        r#"
module top(input clk, rst_n, en, a, b, output x0, x1, y0, y1);
  integer i;
  wire [1:0] d = {a,b};
  reg [1:0] x,y;
  always @(posedge clk or negedge rst_n)
    if (!rst_n) x <= 0;
    else if (en) for (i=0;i<2;i=i+1) x[i] <= d[i];
  always @(posedge clk)
    for (i=0;i<2;i=i+1) y[i] <= d[1-i];
  assign {x1,x0,y1,y0}={x,y};
endmodule
"#,
    )
    .unwrap();
    let n = TopImport::open(&file).unwrap().compile("top").unwrap();
    let p = n.project("top").unwrap();
    verify_module(&n, "top", &p);
    let g = crate::trace::Graph::build(&p);
    let pin = |name: &str| g.pins.iter().position(|p| p.name == name).unwrap();
    for (input, expected) in [
        ("a", [false, true, true, false]),
        ("b", [true, false, false, true]),
        ("en", [true, true, false, false]),
        ("rst_n", [true, true, false, false]),
        ("clk", [true; 4]),
    ] {
        let all = g.query(pin(input), None);
        for (output, hit) in ["x0", "x1", "y0", "y1"].into_iter().zip(expected) {
            assert_eq!(all.pins.contains(&pin(output)), hit, "{input} -> {output}");
            assert_eq!(
                !g.query(pin(input), Some(pin(output))).pins.is_empty(),
                hit,
                "{input} -> {output}"
            );
        }
    }
}

/// The output order is deliberately reversed relative to the input. Build the
/// graph from the saved representation, not from any private synthesis cache.
#[test]
fn bit_mapping_matrix() {
    use serde_json::json;
    for (ty, data, control, output) in [
        ("$dffsr", "D SET CLR", "CLK", "Q"),
        ("$dffsre", "D SET CLR", "CLK EN", "Q"),
        ("$aldffe", "D AD", "CLK EN ALOAD", "Q"),
        ("$sdffce", "D", "CLK EN SRST", "Q"),
        ("$dlatchsr", "D SET CLR", "EN", "Q"),
        ("$sr", "SET CLR", "", "Q"),
        ("$bwmux", "A B S", "", "Y"),
        ("$mux", "A B", "S", "Y"),
        ("$add", "A B", "", "Y"),
        ("$sub", "A B", "", "Y"),
        ("$mul", "A B", "", "Y"),
        ("$neg", "A", "", "Y"),
        ("$shl", "A", "B", "Y"),
        ("$shr", "A", "B", "Y"),
        ("$sshl", "A", "B", "Y"),
        ("$sshr", "A", "B", "Y"),
    ] {
        let mut ports = json!({});
        let mut dirs = json!({});
        let mut nets = json!({});
        let mut next = 2;
        for key in data.split_whitespace() {
            let bits: Vec<_> = (next..next + 4).collect();
            next += 4;
            for (index, bit) in bits.iter().enumerate() {
                ports[format!("in_{key}_{index}")] = json!({"direction":"input","bits":[bit]});
            }
            dirs[key] = json!("input");
            nets[key] = json!(bits);
        }
        for key in control.split_whitespace() {
            let bits = if key == "B" {
                vec![next, next + 1]
            } else {
                vec![next]
            };
            ports[format!("ctrl_{key}")] = json!({"direction":"input","bits":bits});
            dirs[key] = json!("input");
            nets[key] = json!(bits);
            next += 2;
        }
        dirs[output] = json!("output");
        nets[output] = json!([103, 102, 101, 100]);
        for i in 0..4 {
            ports[format!("out_{i}")] = json!({"direction":"output","bits":[100+i]});
        }
        let net: Netlist = serde_json::from_value(json!({"modules":{"top":{
            "ports":ports,"cells":{"u":{"type":ty,"connections":nets,"port_directions":dirs}}
        }}}))
        .unwrap();
        let p = net.project("top").unwrap();
        let p = Project::decode(&serde_json::to_vec(&p).unwrap()).unwrap();
        let graph = crate::trace::Graph::build(&p);
        let pin = |name: &str| graph.pins.iter().position(|v| v.name == name).unwrap();
        for out in 0..4 {
            let y = pin(&format!("out_{}", 3 - out));
            for key in control.split_whitespace() {
                let a = pin(&format!("ctrl_{key}"));
                assert!(
                    !graph.query(a, Some(y)).pins.is_empty(),
                    "{ty} {key} -> {out}"
                );
            }
            for key in data.split_whitespace() {
                for i in 0..4 {
                    let a = pin(&format!("in_{key}_{i}"));
                    let expected = match ty {
                        "$shr" | "$sshr" => i >= out,
                        "$add" | "$sub" | "$neg" | "$mul" | "$shl" | "$sshl" => i <= out,
                        _ => i == out,
                    };
                    assert_eq!(
                        graph.query(a, None).pins.contains(&y),
                        expected,
                        "{ty} {key}[{i}] -> {out}"
                    );
                    assert_eq!(
                        !graph.query(a, Some(y)).pins.is_empty(),
                        expected,
                        "{ty} {key}[{i}] -> {out}"
                    );
                }
            }
        }
    }
}

#[test]
#[ignore = "needs Slang + Yosys"]
fn gaps_no_phantom_edges() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("top.sv");
    std::fs::write(&f,"module child(input clk,test_mode,output error);assign error=test_mode;endmodule
 module top(input a,clk,output y,output bad);wire enable;assign y=a&enable;child u(.clk(clk),.test_mode(),.error());endmodule").unwrap();
    let n = TopImport::open(&f).unwrap().compile("top").unwrap();
    let p = n.project("top").unwrap();
    let p = Project::decode(&serde_json::to_vec(&p).unwrap()).unwrap();
    let gaps: Vec<_> = p
        .definitions
        .values()
        .flat_map(|d| &d.ports)
        .filter_map(|q| q.rtl_gap.as_deref())
        .collect();
    assert!(
        gaps.contains(&"enable")
            && gaps.contains(&"bad")
            && gaps.iter().filter(|s| **s == "Open").count() == 2,
        "{gaps:?}"
    );
    let g = crate::trace::Graph::build(&p);
    let pin = |s: &str| g.pins.iter().position(|p| p.name == s).unwrap();
    assert!(g.query(pin("a"), None).pins.contains(&pin("y")));
    assert!(g.uncertain_fanin.contains(&pin("y")));
    assert_eq!(g.neighbors(pin("B"), false).count(), 0);
}

#[test]
#[ignore = "needs Slang + Yosys"]
fn fixed_supplies() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("top.sv");
    let source="module top(input a,output [1:0] y); supply0 GND; supply1 VDD; assign y={VDD,GND}; endmodule";
    std::fs::write(&f, source).unwrap();
    let n = TopImport::open(&f).unwrap().compile("top").unwrap();
    let p = n.project("top").unwrap();
    assert_eq!(p.connections.len(), 2);
    for w in &p.connections {
        assert_eq!(
            p.port(w.from).unwrap().name,
            format!("1'b{}", p.port(w.to).unwrap().rtl_span.as_ref().unwrap().1)
        );
    }
    std::fs::write(&f, source.replace("endmodule", "assign GND=a; endmodule")).unwrap();
    let (p, w) = TopImport::open(&f).unwrap().design("top").unwrap();
    assert!(w.iter().any(|m| m.contains("Conflicting supply")));
    assert_eq!(crate::trace::Graph::build(&p).failed.len(), 1);
}

#[test]
#[ignore = "needs Slang + Yosys"]
fn damaged_child_is_local() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("top.sv");
    let bad = dir.path().join("bad.sv");
    std::fs::write(
        &f,
        "module top(input a,output y,z);bad u(a,y); assign z=~a; endmodule",
    )
    .unwrap();
    std::fs::write(&bad, "module bad(input a,output y); assign y=; endmodule").unwrap();
    std::fs::write(dir.path().join("unused.sv"), "module unused(!!").unwrap();
    let n = TopImport::open(&f).unwrap().compile("top").unwrap();
    assert!(n.warnings.iter().any(|w| w.contains("bad.sv:1")));
    assert!(n.warnings.iter().any(|w| w.contains("unused.sv:1")));
    let p = n.project("top").unwrap();
    let g = crate::trace::Graph::build(&p);
    assert!(!g
        .edges
        .iter()
        .any(|e| e.kind == crate::trace::Relation::BlackBox));
    assert!(g
        .edges
        .iter()
        .any(|e| e.kind == crate::trace::Relation::Logic));
    let (top, warnings) = TopImport::open(&bad).unwrap().design("bad").unwrap();
    assert!(warnings.iter().any(|m| m.contains("entire top bad")));
    assert_eq!(crate::trace::Graph::build(&top).failed.len(), 1);
    std::fs::write(
        &bad,
        "module bad(a,y); input a; output y; assign y=; endmodule",
    )
    .unwrap();
    let n = TopImport::open(&f).unwrap().compile("top").unwrap();
    assert!(n.warnings.iter().any(|s| s.contains("Black box bad")));
    std::fs::write(&bad, "module bad(input a, output [ y);assign y=a;endmodule").unwrap();
    let (top, warnings) = TopImport::open(&f).unwrap().design("top").unwrap();
    assert!(warnings.iter().any(|m| m.contains("inferred pins from parent")));
    assert_eq!(crate::trace::Graph::build(&top).failed.len(), 1);
}

#[test]
#[ignore = "needs Slang + Yosys"]
fn optimized_review_only() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("top.sv");
    std::fs::write(&f,"module top(input a,b,clk,output y);logic debug_reg; wire probe=a&b; always_ff @(posedge clk) debug_reg<=b;assign y=a;endmodule").unwrap();
    let n = TopImport::open(&f).unwrap().compile("top").unwrap();
    let p = n.project("top").unwrap();
    drop(dir);
    let p = Project::decode(&serde_json::to_vec(&p).unwrap()).unwrap();
    let g = crate::trace::Graph::build(&p);
    for (name, kind) in [("debug_reg", Kind::Sequential), ("probe", Kind::Combi)] {
        let (&id, i) = p.instances.iter().find(|(_, i)| i.name == name).unwrap();
        let d = &p.definitions[&i.definition];
        assert!(d.removed() && d.kind == kind);
        assert!(!g.names.contains_key(&vec![id]));
    }
}

#[test]
#[ignore = "needs Slang + Yosys"]
fn background_ranges_and_partial_bus() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("top.sv");
    std::fs::write(
        &f,
        "module child #(parameter W=4)(input [4:W+3] d,output [W-1:0] q);assign q=d;endmodule
 module top(input [4:7] a,input [15:8] b,output [3:0] x,output [7:0] y,output [1:0] broken);
 child u(a,x); child #(.W(8)) v(b,y); assign broken[0]=a[4]; endmodule",
    )
    .unwrap();
    let job = progress::Job::spawn(move || TopImport::open(&f)?.compile("top")?.project("top"));
    let p = job.join().unwrap().unwrap();
    drop(dir);
    let p = Project::decode(&serde_json::to_vec(&p).unwrap()).unwrap();
    let report = crate::diagnostics::design(&p);
    assert!(report
        .incomplete
        .iter()
        .any(|i| i.code == "undriven" && i.message.contains("broken[1]")));
    let g = crate::trace::Graph::build(&p);
    let pin = |s: &str| g.pins.iter().position(|p| p.name == s).unwrap();
    assert_eq!(g.pins[pin("b")].rtl_range, Some([15, 8]));
    for (from, to, other) in [("a[4]", "x", "y"), ("b", "y", "x")] {
        let r = g.query(pin(from), None);
        assert!(r.pins.contains(&pin(to)) && !r.pins.contains(&pin(other)));
    }
}

#[test]
#[ignore = "needs Slang + Yosys"]
fn confirmed_path_and_uncertain_fanin_coexist_offline() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("top.sv");
    std::fs::write(&f, "module top(input a,b,output y);wire tmp; unknown u(.x(b),.z(tmp)); assign y=a & tmp;endmodule").unwrap();
    let p = TopImport::open(&f)
        .unwrap()
        .compile("top")
        .unwrap()
        .project("top")
        .unwrap();
    drop(dir);
    let p = Project::decode(&serde_json::to_vec(&p).unwrap()).unwrap();
    let g = crate::trace::Graph::build(&p);
    let pin = |s: &str| g.pins.iter().position(|p| p.name == s).unwrap();
    let y = pin("y");
    let known = g.query(pin("a"), Some(y));
    assert!(!known.edges.is_empty());
    assert!(known
        .edges
        .iter()
        .all(|&e| g.edges[e].kind.evidence() == "confirmed"));
    let possible = g.query(pin("b"), Some(y));
    assert!(possible
        .edges
        .iter()
        .any(|&e| g.edges[e].kind.evidence() == "black_box"));
    assert!(g.uncertain_fanin.contains(&y));
    assert!(!g.uncertain_fanin.contains(&pin("a")));
}

#[test]
fn partial_retention_compares_names_and_ranges_not_local_net_ids() {
    let snapshot = |q: &str, bits: &str| -> Netlist {
        let data = r#"{"modules":{"top":{"ports":{},"cells":{"r":{"type":"$dff",
           "port_directions":{"Q":"output"},"connections":{"Q":Q_BITS}}},
           "netnames":{"state":{"offset":4,"upto":1,"bits":NET_BITS}}}}}"#;
        serde_json::from_str(&data.replace("Q_BITS", q).replace("NET_BITS", bits)).unwrap()
    };
    let mut after = snapshot("[24,25]", "[24,25,26,27]");
    retention::compare(&mut after, snapshot("[4,5,6,7]", "[4,5,6,7]"));
    let p = after.project("top").unwrap();
    assert!(p
        .instances
        .values()
        .any(|i| i.name == "state[4:5]" && p.definitions[&i.definition].removed()));
}

#[test]
#[ignore = "optional fresh OpenC906 RTL via SIW_C906_RTL"]
fn c906_original_rtl() {
    let Some(path) = std::env::var_os("SIW_C906_RTL") else {
        return;
    };
    let start = std::time::Instant::now();
    let input = TopImport::open(Path::new(&path)).unwrap();
    println!("Discovery {:?}", start.elapsed());
    let n = input.compile("openC906").unwrap();
    println!(
        "Synthesis {:?}, {} warnings: {:?}",
        start.elapsed(),
        n.warnings.len(),
        n.warnings.iter().take(5).collect::<Vec<_>>()
    );
    let p = n.project("openC906").unwrap();
    let sheets = std::iter::once(&p).chain(p.modules.values());
    let mut removed = 0;
    let mut pruned = 0;
    for s in sheets {
        removed += s
            .instances
            .values()
            .filter(|i| s.definitions[&i.definition].removed())
            .count();
        pruned += s
            .definitions
            .values()
            .flat_map(|d| &d.ports)
            .filter(|q| q.rtl_pruned)
            .count();
    }
    println!(
        "Projected {:?}, {} sheets, {removed} review markers, {pruned} pruned input fragments",
        start.elapsed(),
        p.modules.len() + 1
    );
    assert_eq!(p.modules.len(), 2024);
    let sinks: usize = std::iter::once(("openC906", &p))
        .chain(p.modules.iter().map(|(k, v)| (k.as_str(), v)))
        .map(|(k, m)| verify_module(&n, k, m))
        .sum();
    println!("Verified {sinks} scalar sinks {:?}", start.elapsed());
    assert!(sinks > 1_000_000);

    let dir = tempfile::tempdir().unwrap();
    // Avoid one filesystem write per JSON token in this large test fixture.
    let json = dir.path().join("project.json");
    std::fs::write(&json, serde_json::to_vec(&p).unwrap()).unwrap();
    drop(p);
    let p = Project::load(dir.path()).unwrap();
    println!("Reloaded project {:?}", start.elapsed());
    let graph = crate::trace::Graph::build(&p);
    println!(
        "Graph {} pins {} edges {:?}",
        graph.pins.len(),
        graph.edges.len(),
        start.elapsed()
    );
    let pin = |name: &str| {
        graph
            .labels
            .iter()
            .position(|s| s == name)
            .unwrap_or_else(|| panic!("Missing {name}"))
    };
    let src = pin("openC906/$inputs.pad_biu_arready");
    let via = pin("openC906/x_aq_biu_top/x_aq_biu_read_channel.pad_biu_arready");
    let dst = pin("openC906/x_aq_biu_top/x_aq_biu_read_channel.arready");
    let result = graph.query(src, Some(dst));
    assert!(result.pins.contains(&via) && result.pins.contains(&dst));
    // Independent channel input. There is no edge entering this top-level source.
    assert!(graph
        .query(src, Some(pin("openC906/$inputs.pad_biu_rvalid")))
        .pins
        .is_empty());
    println!(
        "Trace {} -> {} via {} pins {:?}",
        graph.labels[src],
        graph.labels[dst],
        result.pins.len(),
        start.elapsed()
    );
    drop((graph, p));
    check_outline(n);
}

#[test]
#[ignore = "needs Slang + Yosys"]
fn review_preserves_missing_fanin_without_private_names() {
    for body in [
    "module top(input a,output y);wire private_enable;assign y=a & private_enable;endmodule",
    "module top(input a,output y);child u(.a(a),.b(),.y(y));endmodule module child(input a,b,output y);assign y=a&b;endmodule",
    "module top(input a,output y);wire [1:0] private_enable;assign private_enable[0]=a;assign y=a&private_enable[1];endmodule"
 ]{
    let d=tempfile::tempdir().unwrap();
    let f=d.path().join("top.sv");
    std::fs::write(&f,body).unwrap();
    let p=TopImport::open(&f).unwrap().compile("top").unwrap().project("top").unwrap();
    let review=crate::audit::project(&p).unwrap();
    let data=serde_json::to_string(&review).unwrap();
    assert!(!data.contains("private_enable"));
    let saved=Project::decode(data.as_bytes()).unwrap();
    for s in [&p,&saved]{
      let g=crate::trace::Graph::build(s);
      let pin=|name:&str|g.pins.iter().position(|p|p.block.len()==1 && p.name==name).unwrap();
      let y=pin("y");
      let r=g.query(pin("a"),Some(y));
      assert!(!r.edges.is_empty() && r.edges.iter().all(|&i|!g.edges[i].kind.uncertain()));
      assert!(g.uncertain_fanin.contains(&y));
      assert!(!g.uncertain_fanin.contains(&pin("a")));
    }
 }
}

#[test]
#[ignore = "needs Slang + Yosys"]
fn semantic_child_failure_and_removed_ff() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("top.sv");
    let body="module top(input a,b,clk,unused,output y,z);child u(a,b,clk,unused,y);bad v(b,z);endmodule
 module bad(input a,output y);assign y=a & undeclared;endmodule
 module child(input a,b,clk,unused,output y);logic debug_reg;always_ff @(posedge clk) debug_reg<=~b;assign y=a;endmodule";
    std::fs::write(&f, body).unwrap();
    let n = TopImport::open(&f).unwrap().compile("top").unwrap();
    assert!(n
        .warnings
        .iter()
        .any(|w| w.contains("Black box bad") && w.contains("UndeclaredIdentifier")));
    let p = n.project("top").unwrap();
    for pr in [&p, &crate::audit::project(&p).unwrap()] {
        let saved = Project::decode(&serde_json::to_vec(pr).unwrap()).unwrap();
        let g = crate::trace::Graph::build(&saved);
        let pin = |name: &str| {
            g.pins
                .iter()
                .position(|p| p.block.len() == 1 && p.name == name)
                .unwrap()
        };
        for (a, b, hit) in [
            ("a", "y", true),
            ("b", "y", false),
            ("clk", "y", false),
            ("unused", "y", false),
            ("b", "z", false),
        ] {
            assert_eq!(
                g.query(pin(a), Some(pin(b))).pins.contains(&pin(b)),
                hit,
                "{a} -> {b}"
            );
        }
    }
    for broken in ["module top(input a,output y);assign y=a&undeclared;endmodule",
 "module top(input a,output y);bad u(a,y);endmodule module bad(input [undeclared:0] a,output y);assign y=a;endmodule"]{
    std::fs::write(&f,broken).unwrap();
    let (p, messages) = TopImport::open(&f).unwrap().design("top").unwrap();
    assert_eq!(crate::trace::Graph::build(&p).failed.len(), 1, "{messages:?}");
    assert!(messages.iter().any(|m|m.contains("UndeclaredIdentifier")));
 }
}

#[test]
#[ignore = "needs Slang + Yosys"]
fn removed_ff_bus_and_nested_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("top.sv");
    std::fs::write(&f,"module top(input a,b,spare,clk,output y);wrap w(a,b,spare,clk,y);endmodule
 module wrap(input a,b,spare,clk,output y);child u(a,{spare,b},clk,y);endmodule
 module child(input a,input [1:0] d,input clk,output y);logic debug_reg;always_ff @(posedge clk) debug_reg<=d[0];assign y=a;endmodule").unwrap();
    let p = TopImport::open(&f)
        .unwrap()
        .compile("top")
        .unwrap()
        .project("top")
        .unwrap();
    let g = crate::trace::Graph::build(&p);
    let pin = |name: &str| {
        g.pins
            .iter()
            .position(|p| p.block.len() == 1 && p.name == name)
            .unwrap()
    };
    for (input, hit) in [("a", true), ("spare", false), ("b", false), ("clk", false)] {
        assert_eq!(
            g.query(pin(input), Some(pin("y"))).pins.contains(&pin("y")),
            hit,
            "{input}"
        );
    }
}

#[test]
#[ignore = "needs Slang + Yosys"]
fn empty_rtl_sheet_is_distinct_from_an_explicit_black_box() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("top.sv");
    std::fs::write(
        &f,
        "module top(input a,output x,y);
        empty u(a,x); opaque v(a,y); endmodule
        module empty(input a,output x); endmodule
        (* blackbox *) module opaque(input a,output x); endmodule",
    )
    .unwrap();
    let p = TopImport::open(&f)
        .unwrap()
        .compile("top")
        .unwrap()
        .project("top")
        .unwrap();
    let g = crate::trace::Graph::build(&p);
    let pin = |port: &str| {
        g.pins
            .iter()
            .position(|p| p.block.len() == 1 && p.name == port)
            .unwrap()
    };
    assert!(g.query(pin("a"), Some(pin("x"))).pins.is_empty());
    let opaque = g.query(pin("a"), Some(pin("y")));
    assert!(opaque
        .edges
        .iter()
        .any(|&i| g.edges[i].kind == crate::trace::Relation::BlackBox));
}
#[test]
#[ignore = "needs Slang + Yosys"]
fn attribute_ranges_and_connections() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("top.sv");
    std::fs::write(
        &f,
        r#"module sub(input a,output y);assign y=a;endmodule
 module top((* siw_group="ctrl" *) input a, input b, output y,z,q);
 (* siw_group="lines" *) wire x;
 (* siw_block="left" *) assign x=a&b; (* siw_block="right" *) assign z=a|b;
 sub u((* siw_group="local" *) .a(x),.y(y));
 (* siw_block="" *) assign q=a^b;
 endmodule"#,
    )
    .unwrap();
    let n = TopImport::open(&f).unwrap().compile("top").unwrap();
    let tags = &n.tags["top"];
    assert_eq!(tags.signals["a"], "ctrl");
    assert_eq!(tags.signals["x"], "lines");
    assert_eq!(tags.connections["u"]["a"], "local");
    let tags_by_type: BTreeMap<_, _> = n.modules["top"]
        .cells
        .values()
        .map(|c| {
            let key = n.title(&c.ty);
            let owner = n.regions.get(key);
            let ty = if owner.is_some() {
                n.modules[&c.ty].cells.values().next().unwrap().ty.as_str()
            } else {
                c.ty.as_str()
            };
            (ty, owner.map(String::as_str))
        })
        .collect();
    assert_eq!(tags_by_type["$and"], Some("left"));
    assert_eq!(tags_by_type["$or"], Some("right"));
    assert_eq!(tags_by_type["$xor"], None);
    assert!(n
        .warnings
        .iter()
        .any(|w| w.contains("Invalid or duplicate")));
    let p = n.outline("top", &mut vec![]).unwrap();
    assert_eq!(p.logic_blocks.len(), 3);
    let groups = p
        .groups
        .values()
        .map(|g| g.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(groups.iter().filter(|&&v| v == "ctrl").count(), 3);
    assert!(groups.contains(&"local") && !groups.contains(&"lines"));
    assert!(p.instances.values().any(|i| i.name == "left"));
    // Analysis wrappers are private. Compare public endpoints to the untagged design.
    let raw = std::fs::read_to_string(&f)
        .unwrap()
        .replace("siw_block", "foreign_block");
    std::fs::write(&f, raw).unwrap();
    let plain = TopImport::open(&f)
        .unwrap()
        .compile("top")
        .unwrap()
        .project("top")
        .unwrap();
    assert_eq!(named_pairs(&p), named_pairs(&plain));
}

#[test]
#[ignore = "local OpenC906"]
fn contracted_c906() {
    let Some(file) = std::env::var_os("SIW_C906_JSON") else {
        return;
    };
    let n = Netlist::read(Path::new(&file)).unwrap();
    check_outline(n);
}
fn check_outline(n: Netlist) {
    let now = std::time::Instant::now();
    let p = n.outline("openC906", &mut vec![]).unwrap();
    drop(n);
    let count = std::iter::once(&p)
        .chain(p.modules.values())
        .flat_map(|s| s.logic_blocks.values())
        .map(|b| b.paths.as_ref().unwrap().len())
        .sum::<usize>();
    println!("C906 contracted {count} paths {:?}", now.elapsed());
    let bytes = serde_json::to_vec(&p).unwrap();
    println!("{} bytes", bytes.len());
    drop(p);
    let p = Project::decode(&bytes).unwrap();
    let g = crate::trace::Graph::build(&p);
    let pin = |name: &str| g.labels.iter().position(|s| s == name).unwrap();
    let from = pin("openC906/$inputs.pad_biu_arready");
    let to = pin("openC906/x_aq_biu_top/x_aq_biu_read_channel.arready");
    let r = g.query(from, Some(to));
    assert!(r.pins.contains(&pin(
        "openC906/x_aq_biu_top/x_aq_biu_read_channel.pad_biu_arready"
    )));
    assert!(g
        .query(from, Some(pin("openC906/$inputs.pad_biu_rvalid")))
        .pins
        .is_empty());
    println!(
        "{} pins {} edges {} route {:?}",
        g.pins.len(),
        g.edges.len(),
        r.pins.len(),
        now.elapsed()
    );
}

// Scalar walk stopping at modules and connectors. Includes literal drivers.
fn boundary_pairs(p: &Project) -> BTreeSet<(End, u16, End, u16, bool)> {
    let g = crate::trace::Graph::local(p);
    let mut pairs = BTreeSet::new();
    let end = |i: usize| End {
        instance: g.pins[i].block[0],
        port: g.pins[i].id,
    };
    let public = |i| {
        let id = end(i).instance;
        p.definitions[&p.instances[&id].definition].kind == Kind::Module
            || p.instances[&id].name == "$constants"
    };
    for (i, q) in g
        .pins
        .iter()
        .enumerate()
        .filter(|(i, q)| public(*i) && q.output)
    {
        for bit in 0..q.width {
            let mut todo = vec![(i, bit, false)];
            let mut seen = BTreeSet::new();
            while let Some((n, j, u)) = todo.pop() {
                if !seen.insert((n, j, u)) {
                    continue;
                }
                if public(n) && !g.pins[n].output {
                    pairs.insert((end(i), bit, end(n), j, u));
                    continue;
                }
                for &e in &g.down[n] {
                    let edge = &g.edges[e];
                    if let Some(bits) = edge.transfer.destinations(j, false) {
                        for b in bits {
                            todo.push((edge.b, b, u || edge.kind.uncertain()));
                        }
                    }
                }
            }
        }
    }
    pairs
}
#[test]
fn contracted_uart_equivalence() {
    let n = Netlist::read(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/uart16550/netlist.json"),
    )
    .unwrap();
    let raw = n.project("uart_top").unwrap();
    let compact = n.outline("uart_top", &mut vec![]).unwrap();
    let bytes = serde_json::to_vec(&compact).unwrap();
    println!(
        "UART bytes {} -> {}",
        serde_json::to_vec(&raw).unwrap().len(),
        bytes.len()
    );
    let p = Project::decode(&bytes).unwrap();
    let mut total = 0;
    for (a, b) in
        std::iter::once((&raw, &p)).chain(raw.modules.iter().map(|(k, v)| (v, &p.modules[k])))
    {
        let pairs = boundary_pairs(a);
        total += pairs.len();
        assert_eq!(pairs, boundary_pairs(b), "{}", a.name);
    }
    println!("UART {total} bit pairs with evidence");
    assert!(total > 0);
}

#[test]
#[ignore = "needs Slang + Yosys"]
fn outline_reimport() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("t.sv");
    let load = |op: &str| {
        std::fs::write(
            &file,
            format!(
                r#"module top((* siw_group="bus" *) input [3:0] a, input [3:0] b, output [3:0] y);
            (* siw_block="decode" *) assign y=a {op} b; endmodule"#
            ),
        )
        .unwrap();
        TopImport::open(&file)
            .unwrap()
            .compile("top")
            .unwrap()
            .outline("top", &mut vec![])
            .unwrap()
    };
    let incoming = load("&");
    let mut draft = Project::empty();
    let id = draft.place_logic_block([51., 68.]);
    draft.instances.get_mut(&id).unwrap().name = "decode".into();
    draft
        .notes
        .entry(id)
        .or_default()
        .functions
        .push(vec![crate::notes::Part::Text("design intent".into())].into());
    let merge = |p: &Project, rtl: &Project| {
        let rows = crate::rtl_changes::compare(p, rtl, "test");
        assert!(!rows.is_empty());
        let plan =
            crate::rtl_changes::prepare(p, rtl, "test", &rows.iter().collect::<Vec<_>>(), false)
                .unwrap();
        assert!(crate::rtl_changes::compare(&plan.project, rtl, "test").is_empty());
        plan.project
    };
    let empty = merge(&Project::empty(), &incoming);
    assert!(empty.logic_blocks.values().any(|g| g.paths.is_some()));
    let first = merge(&draft, &incoming);
    assert_eq!(first.groups.len(), 1);
    let add = load("+");
    let second = merge(&first, &add);
    assert_eq!(second.layout[&id], [51., 68.]);
    assert!(second.notes[&id].functions == draft.notes[&id].functions);
    assert_ne!(
        first.logic_blocks[&id].paths,
        second.logic_blocks[&id].paths
    );
    assert!(Project::decode(&serde_json::to_vec(&second).unwrap()).unwrap() == second);
}

#[test]
#[ignore = "needs Slang + Yosys"]
fn slang_boundaries_before_optimization() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("top.sv");
    let source = r#"module top(input [7:0] addr, input wr,rd,output w,r);
(* siw_block="write" *) assign w=(addr==16)&&wr;
(* siw_block="read" *) assign r=(addr==16)&&rd;endmodule"#;
    std::fs::write(&f, source).unwrap();
    let net = TopImport::open(&f).unwrap().compile("top").unwrap();
    let p = net.outline("top", &mut vec![]).unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), source);
    let saved = tempfile::tempdir().unwrap();
    p.save(saved.path()).unwrap();
    drop((net, p));
    d.close().unwrap();
    let p = Project::load(saved.path()).unwrap();
    assert!(p.modules.is_empty());
    assert_eq!(p.logic_blocks.len(), 2);
    assert_eq!(p.connections.len(), 6);
    assert!(!serde_json::to_string(&p).unwrap().contains("siw_region_"));
    for w in &p.connections {
        let q = p.port(w.to).unwrap();
        assert_eq!(q.width, if q.name == "addr" { 8 } else { 1 });
    }
    let nets: BTreeSet<_> = p
        .connections
        .iter()
        .map(|w| {
            (
                p.instances[&w.from.instance].name.as_str(),
                p.port(w.from).unwrap().name.as_str(),
                p.instances[&w.to.instance].name.as_str(),
                p.port(w.to).unwrap().name.as_str(),
            )
        })
        .collect();
    assert_eq!(
        nets,
        BTreeSet::from([
            ("$inputs", "addr", "write", "addr"),
            ("$inputs", "wr", "write", "wr"),
            ("$inputs", "addr", "read", "addr"),
            ("$inputs", "rd", "read", "rd"),
            ("write", "w", "$outputs", "w"),
            ("read", "r", "$outputs", "r")
        ])
    );
    let g = crate::trace::Graph::build(&p);
    let pin = |s: &str| g.labels.iter().position(|v| v == s).unwrap();
    for (input, output, hit) in [
        ("addr", "w", true),
        ("addr", "r", true),
        ("rd", "w", false),
        ("wr", "r", false),
        ("wr", "w", true),
        ("rd", "r", true),
    ] {
        let from = pin(&format!("top/$inputs.{input}"));
        let to = pin(&format!("top/$outputs.{output}"));
        assert_eq!(g.query(from, Some(to)).pins.contains(&to), hit);
    }
}

fn named_pairs(p: &Project) -> BTreeSet<(String, u16, String, u16, bool)> {
    let label = |e: End| {
        format!(
            "{}.{}",
            p.instances[&e.instance].name,
            p.port(e).unwrap().name
        )
    };
    boundary_pairs(p)
        .into_iter()
        .map(|(a, x, b, y, u)| (label(a), x, label(b), y, u))
        .collect()
}

#[test]
#[ignore = "needs Slang + Yosys"]
fn slang_boundaries_alias_and_constant() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("top.sv");
    std::fs::write(
        &f,
        r#"module top(input [7:0] data, input en, output [7:0] y, output z);
wire [7:0] w;
(* siw_block="pass" *) assign w=data;
(* siw_block="use_data" *) assign y=en?w:0;
(* siw_block="masked" *) assign z=en & 1'b0;
endmodule"#,
    )
    .unwrap();
    let net = TopImport::open(&f).unwrap().compile("top").unwrap();
    let p = net.outline("top", &mut vec![]).unwrap();
    assert_eq!(p.logic_blocks.len(), 3);
    assert!(p
        .connections
        .iter()
        .any(|w| p.instances[&w.from.instance].name == "pass"
            && p.instances[&w.to.instance].name == "use_data"
            && p.port(w.to).unwrap().name == "w"
            && p.port(w.to).unwrap().width == 8));
    assert!(p.connections.iter().any(
        |w| p.instances[&w.to.instance].name == "masked" && p.port(w.to).unwrap().name == "en"
    ));
    let g = crate::trace::Graph::build(&p);
    let pin = |s: &str| g.labels.iter().position(|v| v == s).unwrap();
    for (a, b, hit) in [("data", "y", true), ("en", "y", true), ("en", "z", false)] {
        let to = pin(&format!("top/$outputs.{b}"));
        assert_eq!(
            g.query(pin(&format!("top/$inputs.{a}")), Some(to))
                .pins
                .contains(&to),
            hit
        );
    }
}

#[test]
#[ignore = "needs Slang + Yosys"]
fn slang_boundaries_modport_input() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("top.sv");
    std::fs::write(
        &f,
        r#"interface link; logic a; modport mp(input a);endinterface
module leaf(link.mp p,output y);
(* siw_block="decode" *) assign y=~p.a;
endmodule
module top(input a,output y);link t();assign t.a=a;leaf u(t,y);endmodule"#,
    )
    .unwrap();
    let net = TopImport::open(&f).unwrap().compile("top").unwrap();
    let p = net.outline("top", &mut vec![]).unwrap();
    assert!(p
        .modules
        .values()
        .any(|m| m.instances.values().any(|i| i.name == "decode")));
    let g = crate::trace::Graph::build(&p);
    let pin = |s: &str| g.labels.iter().position(|v| v == s).unwrap();
    let to = pin("top/$outputs.y");
    assert!(g.query(pin("top/$inputs.a"), Some(to)).pins.contains(&to));
}

#[test]
#[ignore = "needs Slang + Yosys"]
fn slang_boundaries_distinct_alias_inputs() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("top.sv");
    std::fs::write(
        &f,
        r#"module top(input a, output y);
wire left, right;
assign left=a;
assign right=a;
(* siw_block="compare" *) assign y=left & right;
endmodule"#,
    )
    .unwrap();
    let net = TopImport::open(&f).unwrap().compile("top").unwrap();
    let p = net.outline("top", &mut vec![]).unwrap();
    let inputs: BTreeSet<_> = p
        .connections
        .iter()
        .filter(|w| p.instances[&w.to.instance].name == "compare")
        .map(|w| p.port(w.to).unwrap().name.as_str())
        .collect();
    assert_eq!(inputs, BTreeSet::from(["left", "right"]));
}

#[test]
#[ignore = "needs Slang + Yosys"]
fn slang_partial_bus_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("top.sv");
    let saved = tempfile::tempdir().unwrap();
    let source = r#"module top(input a, input [3:0] d, mask, input clk, output [1:0] y, output [7:0] data, output logic [1:0] q);
assign y[0]=a;
(* siw_block="decode" *) assign y[1]=~y[0];
(* siw_block="low" *) assign data[3:0]=d;
(* siw_block="high" *) assign data[7:4]=data[3:0]&mask;
assign q[0]=a;
(* siw_block="counter" *) always_ff @(posedge clk) q[1]<=q[1]^q[0];
endmodule"#;
    std::fs::write(&file, source).unwrap();
    let load = || {
        TopImport::open(&file)
            .unwrap()
            .compile("top")
            .unwrap()
            .outline("top", &mut vec![])
            .unwrap()
    };
    let p = load();
    p.save(saved.path()).unwrap();
    drop(p);
    std::fs::write(&file, source.replace("siw_block", "other")).unwrap();
    let reference = load();
    dir.close().unwrap();
    let p = Project::load(saved.path()).unwrap();
    let inputs = |host: &str| {
        p.connections
            .iter()
            .filter(|w| p.instances[&w.to.instance].name == host)
            .map(|w| {
                (
                    p.instances[&w.from.instance].name.as_str(),
                    p.port(w.to).unwrap().name.as_str(),
                    w.width,
                )
            })
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(inputs("decode"), BTreeSet::from([("$inputs", "y[0]", 1)]));
    assert_eq!(
        inputs("high"),
        BTreeSet::from([("low", "data[3:0]", 4), ("$inputs", "mask", 4)])
    );
    assert_eq!(
        inputs("counter"),
        BTreeSet::from([("$inputs", "q[0]", 1), ("$inputs", "clk", 1)])
    );
    let pairs = named_pairs(&p);
    assert!(
        pairs
            .iter()
            .any(|(a, _, y, _, _)| a == "$inputs.a" && y == "$outputs.y[1]"),
        "{pairs:?}"
    );
    let counter = p
        .instances
        .iter()
        .find(|(_, i)| i.name == "counter")
        .unwrap()
        .0;
    let paths = p.logic_blocks[counter].paths.as_ref().unwrap();
    assert!(paths
        .iter()
        .any(|path| path.stage == crate::logic_block::Stage::Data));
    assert!(paths
        .iter()
        .any(|path| path.stage == crate::logic_block::Stage::Clock));
    assert_eq!(pairs, named_pairs(&reference));
}

#[test]
#[ignore = "needs Slang + Yosys"]
fn slang_partial_bus_selects() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("top.sv");
    let load = |source: &str| {
        std::fs::write(&file, source).unwrap();
        TopImport::open(&file)
            .unwrap()
            .compile("top")
            .and_then(|n| n.outline("top", &mut vec![]))
    };
    let source = r#"module top(input [1:0] a, input clk, input idx, output [4:7] asc, output [3:0] gen_bus, output [2:0] split, output logic [2:0] dyn);
assign asc[6:7]=a;
(* siw_block="ascending" *) assign asc[4 +: 2]=~asc[7 -: 2];
assign gen_bus[1:0]=a;
for(genvar j=0;j<2;j++) begin:g
 (* siw_block="generated" *) assign gen_bus[j+2]=~gen_bus[j];
end
assign split[0]=a[0];
assign split[2]=a[1];
(* siw_block="disjoint" *) assign split[1]=split[2]^split[0];
assign dyn[1:0]=a;
(* siw_block="indexed" *) always_ff @(posedge clk) dyn[2]<=dyn[idx];
endmodule"#;
    let p = load(source).unwrap();
    let labels = |host: &str| {
        p.connections
            .iter()
            .filter(|w| p.instances[&w.to.instance].name == host)
            .map(|w| p.port(w.to).unwrap().name.as_str())
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(labels("ascending"), BTreeSet::from(["asc[6]", "asc[7]"]));
    assert_eq!(
        labels("generated"),
        BTreeSet::from(["gen_bus[0]", "gen_bus[1]"])
    );
    assert_eq!(labels("disjoint"), BTreeSet::from(["split[0]", "split[2]"]));
    assert!(labels("indexed").contains("idx"));
    let reference = load(&source.replace("siw_block", "other")).unwrap();
    assert_eq!(named_pairs(&p), named_pairs(&reference));
    let dynamic = r#"module top(input clk, d, input [1:0] i, output logic [3:0] y);
(* siw_block="store" *) always_ff @(posedge clk) y[i]<=d;
endmodule"#;
    std::fs::write(&file, dynamic).unwrap();
    let (p, warnings) = TopImport::open(&file).unwrap().design("top").unwrap();
    assert!(warnings.iter().any(|m| m.contains("store") && m.contains("dynamic write to y")));
    let reference = load(&dynamic.replace("siw_block", "other")).unwrap();
    assert_eq!(named_pairs(&p), named_pairs(&reference));
}

#[test]
#[ignore = "needs Slang + Yosys"]
fn permanent_design_ids_preserve_renames() {
    use crate::rtl_changes::{compare, prepare};
    let dir = tempfile::tempdir().unwrap();
    let mut draft = Project::empty();
    let a = draft.place_logic_block([12., 15.]);
    let b = draft.place_logic_block([500., 20.]);
    draft.instances.get_mut(&a).unwrap().name = "decode".into();
    draft.instances.get_mut(&b).unwrap().name = "write".into();
    let g = draft.create_group(a, b).unwrap();
    draft.groups.get_mut(&g).unwrap().name = "ctrl".into();
    draft
        .notes
        .entry(b)
        .or_default()
        .functions
        .push(vec![crate::notes::Part::Text("intent".into())].into());
    let aid = draft.logic_blocks[&a].siw_id.clone().unwrap();
    let bid = draft.logic_blocks[&b].siw_id.clone().unwrap();
    let gid = draft.groups[&g].siw_id.clone().unwrap();
    let file = dir.path().join("top.sv");
    let load = |name: &str, group: &str| {
        std::fs::write(
            &file,
            format!(
                r#"module top(input a,b,c,output y);
 (* siw_group="{group}", siw_group_id="{gid}" *) wire en,valid;
 (* siw_block="decode", siw_block_id="{aid}" *) assign en=a & b;
 (* siw_block="decode", siw_block_id="{aid}" *) assign valid=a | c;
 (* siw_block="{name}", siw_block_id="{bid}" *) assign y=en ^ valid;
 endmodule"#
            ),
        )
        .unwrap();
        TopImport::open(&file)
            .unwrap()
            .compile("top")
            .unwrap()
            .outline("top", &mut vec![])
            .unwrap()
    };
    let merge = |p: &Project, rtl: &Project| {
        let rows = compare(p, rtl, "t");
        let plan = prepare(p, rtl, "t", &rows.iter().collect::<Vec<_>>(), false).unwrap();
        assert!(compare(&plan.project, rtl, "t").is_empty());
        plan.project
    };
    let initial = load("write", "ctrl");
    let mut first = merge(&draft, &initial);
    assert_eq!(first.groups.len(), 1);
    assert_eq!(
        first
            .connections
            .iter()
            .filter(|w| w.group == Some(g))
            .count(),
        2
    );
    first.groups.get_mut(&g).unwrap().collapsed = false;
    let renamed = load("store", "command");
    let changes = compare(&first, &renamed, "t");
    assert_eq!(changes.len(), 2);
    assert!(changes.iter().all(|c| c.status() == "RTL changed"));
    let second = merge(&first, &renamed);
    assert_eq!(second.instances[&b].name, "store");
    assert_eq!(second.groups[&g].name, "command");
    assert!(!second.groups[&g].collapsed);
    assert!(first.connections == second.connections);
    assert!(first.notes == second.notes);
    assert_eq!(first.layout, second.layout);
    assert!(first.logic_blocks == second.logic_blocks);
    let saved = tempfile::tempdir().unwrap();
    second.save(saved.path()).unwrap();
    let mut local = Project::load(saved.path()).unwrap();
    local.instances.get_mut(&b).unwrap().name = "store_local".into();
    local.groups.get_mut(&g).unwrap().name = "command_local".into();
    let changes = compare(&local, &renamed, "t");
    assert_eq!(changes.len(), 2);
    assert!(changes.iter().all(|c| c.status() == "Project changed"));
    let kept = prepare(
        &local,
        &renamed,
        "t",
        &changes.iter().collect::<Vec<_>>(),
        true,
    )
    .unwrap()
    .project;
    assert!(compare(&kept, &renamed, "t").iter().all(|c| c.reviewed));
    assert_eq!(kept.groups[&g].name, "command_local");
    assert_eq!(kept.instances[&b].name, "store_local");
    // Before IDs were introduced these objects had only local numeric keys.
    let mut legacy = first.clone();
    for x in legacy.logic_blocks.values_mut() {
        x.siw_id = None;
    }
    legacy.groups.get_mut(&g).unwrap().siw_id = None;
    let linked = prepare(&legacy, &initial, "t", &[], false).unwrap().project;
    assert_eq!(linked.groups[&g].siw_id, Some(gid.clone()));
    assert_eq!(linked.logic_blocks[&b].siw_id, Some(bid.clone()));
    assert_eq!(compare(&linked, &renamed, "t").len(), 2);
    let mut duplicate = first.clone();
    duplicate.logic_blocks.get_mut(&b).unwrap().siw_id = Some(aid.clone());
    assert!(duplicate.validate().unwrap_err().contains("siw_id"));
    let mut changed = first.clone();
    changed.logic_blocks.get_mut(&b).unwrap().siw_id = Some("other".into());
    let rows = compare(&changed, &initial, "t");
    assert!(prepare(
        &changed,
        &initial,
        "t",
        &rows.iter().collect::<Vec<_>>(),
        false
    )
    .is_err());
    let mut changed = first.clone();
    changed.groups.get_mut(&g).unwrap().siw_id = Some("other".into());
    let rows = compare(&changed, &initial, "t");
    assert!(prepare(
        &changed,
        &initial,
        "t",
        &rows.iter().collect::<Vec<_>>(),
        false
    )
    .is_err());
    let fresh = merge(&Project::empty(), &initial);
    assert_eq!(compare(&fresh, &renamed, "t").len(), 2);
}

#[test]
#[ignore = "needs Slang + Yosys"]
fn generated_missing_cell_inline_expression_and_unicode_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("공유 폴더/설계");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("설정.svh"), "`define N 2\n").unwrap();
    let file = dir.join("최상위.sv");
    std::fs::write(
        &file,
        r#"`include "설정.svh"
module top(input a,b, input [1:0] d, output [1:0] y);
generate for(genvar i=0;i<`N;i++)begin:outer
  if (i<2) begin:inner
    absent u(.E(a || b),.D(d[i]),.Y(y[i]));
  end
end endgenerate
endmodule"#,
    )
    .unwrap();
    let import = TopImport::open(&file).unwrap();
    // Compilation must no longer need to read the original source folder.
    drop(tmp);
    let (p, w) = import.design("top").unwrap();
    assert!(w.iter().any(|m| m.contains("absent")));
    assert_eq!(
        p.instances
            .values()
            .filter(|i| p.definitions[&i.definition].rtl_type.as_deref() == Some("absent"))
            .count(),
        2
    );
    let p = Project::decode(&p.snapshot_bytes().unwrap()).unwrap();
    let g = crate::trace::Graph::build(&p);
    assert!(g.stopped.is_empty(), "{w:?}");
    for n in ["a", "b"] {
        let from = g
            .labels
            .iter()
            .position(|v| v == &format!("top/$inputs.{n}"))
            .unwrap();
        let r = g.query(from, None);
        assert_eq!(
            r.pins
                .iter()
                .filter(|&&i| g.labels[i].starts_with("top/$outputs.y"))
                .count(),
            2,
            "{:?} {w:?}",
            g.labels
        );
    }
}
#[test]
#[ignore = "needs Slang + Yosys"]
fn blocked_black_boxes_keep_wires_and_persist_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("top.sv");
    std::fs::write(
        &file,
        "module top(input a,b,output y,z);wire open_net;
        unknown u(.A(a),.B(b),.Y(y));
        failed v(.A(a),.B(open_net),.Y(z));endmodule",
    )
    .unwrap();
    let (p, w) = TopImport::open(&file).unwrap().design("top").unwrap();
    assert!(w.iter().any(|m| m.contains("disabled")), "{w:?}");
    let p = Project::decode(&p.snapshot_bytes().unwrap()).unwrap();
    for (inputs, outputs, hit) in [(3, 2, true), (2, 2, false), (3, 1, false)] {
        let g =
            crate::trace::Graph::with_limits(&p, crate::trace_settings::Limits { inputs, outputs });
        let pin = |s: &str| {
            g.labels
                .iter()
                .position(|v| v == s)
                .unwrap_or_else(|| panic!("{s} {:?}", g.labels))
        };
        let reach = |a, b| g.query(pin(a), Some(pin(b))).pins.contains(&pin(b));
        assert!(reach("top/$inputs.a", "top/u.A"));
        assert_eq!(reach("top/u.A", "top/u.Y"), hit);
        assert!(reach("top/u.Y", "top/$outputs.y"));
        assert!(!reach("top/v.A", "top/v.Y"));
        assert!(reach("top/v.Y", "top/$outputs.z"));
        assert_eq!(g.stopped.len(), if hit { 1 } else { 2 });
    }
}
#[test]
#[ignore = "needs Slang + Yosys"]
fn digital_inout_across_hierarchy() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("top.sv");
    std::fs::write(
        &file,
        "module top(inout wire pad,input d,oe,output y);io u(pad,d,oe,y);endmodule
    module io(inout wire p,input d,e,output y);assign p=e?d:1'bz;assign y=p;endmodule",
    )
    .unwrap();
    let (p, _) = TopImport::open(&file).unwrap().design("top").unwrap();
    let p = Project::decode(&p.snapshot_bytes().unwrap()).unwrap();
    let g = crate::trace::Graph::build(&p);
    let pin = |s: &str| {
        g.labels
            .iter()
            .position(|v| v == s)
            .unwrap_or_else(|| panic!("{s} {:?}", g.labels))
    };
    let reach = |a, b| g.query(pin(a), Some(pin(b))).pins.contains(&pin(b));
    assert!(reach("top/$inputs.pad (input)", "top/$outputs.y"));
    assert!(reach("top/$inputs.d", "top/$outputs.pad (output)"));
    assert!(reach("top/$inputs.oe", "top/$outputs.pad (output)"));
    assert!(!reach(
        "top/$inputs.pad (input)",
        "top/$outputs.pad (output)"
    ));
}

#[test]
#[ignore = "needs Slang + Yosys"]
fn black_box_default_cutoff_and_downstream_load() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("top.sv");
    for size in [31, 32] {
        let ins = (0..size)
            .map(|i| format!(".D{i}(d[{i}])"))
            .collect::<Vec<_>>()
            .join(",");
        std::fs::write(
            &file,
            format!(
                "module top(input [{size}-1:0] d,output y);
            wire w; libcell u({ins},.Y(w)); consumer v(.a(w),.y(y));endmodule
            module consumer(input a,output y); assign y=~a; endmodule"
            ),
        )
        .unwrap();
        let (p, _) = TopImport::open(&file).unwrap().design("top").unwrap();
        let p = Project::decode(&p.snapshot_bytes().unwrap()).unwrap();
        let g = crate::trace::Graph::with_limits(&p, Default::default());
        let pin = |s: &str| {
            g.labels
                .iter()
                .position(|v| v == s)
                .unwrap_or_else(|| panic!("{s} {:?}", g.labels))
        };
        let reach = |a, b| g.query(pin(a), Some(pin(b))).pins.contains(&pin(b));
        assert_eq!(reach("top/u.D0", "top/u.Y"), size < 32);
        assert!(reach("top/u.Y", "top/v.a"));
        assert!(reach("top/u.Y", "top/$outputs.y"));
    }
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn shared_inout_preserves_direct_links_without_internal_trace() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pins.sv");
    for body in [
        "module io(inout p,input d,output y);assign y=p;assign p=d?1'b1:1'bz;endmodule",
        "(* blackbox *) module io(inout p,input d,output y);endmodule",
    ] {
        std::fs::write(&file,format!("module top(input d,output y,z,q); wire [1:0] w; io a(w[0],d,y);io b(w[0],d,z);assign q=w[0];endmodule {body}")).unwrap();
        let (p, _) = TopImport::open(&file).unwrap().design("top").unwrap();
        let p = Project::decode(&p.snapshot_bytes().unwrap()).unwrap();
        let g = crate::trace::Graph::build(&p);
        let pin = |s: &str| {
            g.labels
                .iter()
                .position(|v| v == s)
                .unwrap_or_else(|| panic!("{s} {:?}", g.labels))
        };
        let reach = |a, b| g.query(pin(a), Some(pin(b))).pins.contains(&pin(b));
        assert!(reach("top/a.p", "top/b.p"));
        assert!(reach("top/b.p", "top/a.p"));
        assert!(reach("top/b.p", "top/$outputs.q"));
        assert!(!reach("top/a.p", "top/$outputs.z"));
        assert!(!reach("top/$inputs.d", "top/$outputs.q"));
    }
    for body in [
        "io a(w[0],w[0]);",
        "for(genvar i=0;i<2;i++)begin:G io a(w[i],w[i]);end",
        "io a(w[0],w[0]);assign w[0]=d;assign q=w[0];",
    ] {
        std::fs::write(&file,format!("module top(input d,output q);wire [1:0] w;{body} endmodule module io(inout p,r);endmodule")).unwrap();
        let (p, _) = TopImport::open(&file).unwrap().design("top").unwrap();
        let g = crate::trace::Graph::build(&p);
        assert!(g.shared_io.len() >= 2);
        if body.contains("assign") {
            let src = g.labels.iter().position(|v| v == "top/$inputs.d").unwrap();
            assert!(g
                .query(src, None)
                .pins
                .iter()
                .any(|&i| g.labels[i] == "top/$outputs.q"));
        }
    }
    std::fs::write(&file,"module top(input a,b); wire [1:0] w;io x(w[0]);io y(w[0]);assign w[1]=a;assign w[1]=b;endmodule module io(inout p);endmodule").unwrap();
    let (p, w) = TopImport::open(&file).unwrap().design("top").unwrap();
    assert!(w.iter().any(|m| m.contains("overlapping drivers") && m.contains("1..1")), "{w:?}");
    let g = crate::trace::Graph::build(&p);
    assert_eq!(g.failed.len(), 1);
    assert!(!g.shared_io.is_empty());
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn shared_pad_preserves_slices_and_no_echo() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("top.sv");
    std::fs::write(&file,"module top(inout wire [1:0] pad,output y); io a(pad[1]); io b(pad[1]);io c(pad[0]);assign y=pad[1];endmodule module io(inout p);endmodule").unwrap();
    let (p, _) = TopImport::open(&file).unwrap().design("top").unwrap();
    let g = crate::trace::Graph::build(&p);
    let pin = |s: &str| {
        g.labels
            .iter()
            .position(|v| v == s)
            .unwrap_or_else(|| panic!("{s} {:?}", g.labels))
    };
    let src = pin("top/$inputs.pad (input)[1]");
    let result = g.query(src, None);
    assert!(!result.pins.contains(&pin("top/$outputs.pad (output)[1]")));
    assert!(result.pins.contains(&pin("top/a.p")));
    assert!(result.pins.contains(&pin("top/b.p")));
    assert!(result.pins.contains(&pin("top/$outputs.y")));
    assert!(!result.pins.contains(&pin("top/c.p (input)")));
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn project_log_survives_rtl_worker_and_keeps_blackbox_warning() {
    let tmp = tempfile::tempdir().unwrap();
    crate::project_files::create(tmp.path(), &Project::empty()).unwrap();
    let file = tmp.path().join("rtl/top.sv");
    std::fs::write(
        &file,
        "module top(input a,output y);missing u(.A(a),.Y(y));endmodule",
    )
    .unwrap();
    let log = crate::session_log::Log::open(tmp.path()).unwrap();
    let path = log.path().unwrap();
    let job = progress::Job::logged(log, true, move || TopImport::open(&file)?.design("top"));
    job.join().unwrap().unwrap();
    let text = std::fs::read_to_string(path).unwrap();
    assert!(
        text.contains("BLACKBOX") && text.contains("Final validation") && text.contains("YOSYS"),
        "{text}"
    );
}

#[test]
#[ignore = "needs Slang + Yosys"]
fn diagnostics_partial_and_initial() {
    let tmp = tempfile::tempdir().unwrap();
    let folder=tmp.path().join("진단");
    std::fs::create_dir(&folder).unwrap();
    let f = folder.join("top.v");
    for init in [
        "initial begin ok_count <= 7'd0; end",
        "initial ok_count = 0;",
        "",
    ] {
        let decl = if init.is_empty() { " = 7'd0" } else { "" };
        std::fs::write(
            &f,
            format!(
                "module top(input clk, ENs, output reg [6:0] ok_count{decl});
 {init}
 always @(negedge clk or negedge ENs) begin
 if (~ENs) ok_count <= 0; else if(ok_count==127) ok_count<=127;else ok_count<=ok_count+1;
 end endmodule"
            ),
        )
        .unwrap();
        let (p, _) = TopImport::open(&f).unwrap().design("top").unwrap();
        let g = crate::trace::Graph::build(&p);
        for name in ["clk", "ENs"] {
            let n = g
                .labels
                .iter()
                .position(|v| *v == format!("top/$inputs.{name}"))
                .unwrap();
            assert!(g
                .query(n, None)
                .pins
                .iter()
                .any(|&i| g.labels[i] == "top/$outputs.ok_count"));
        }
    }
    std::fs::write(
        &f,
        "module top(input a,b,output y,z); bad u(a,b,y);assign z=a;endmodule
 module bad(input a,b,output reg q);
 always @(posedge a) q<=b;
 always @(posedge b) q<=a;
 endmodule",
    )
    .unwrap();
    let (p, w) = TopImport::open(&f).unwrap().design("top").unwrap();
    let p = Project::decode(&p.snapshot_bytes().unwrap()).unwrap();
    let r = crate::diagnostics::design(&p);
    assert!(p.import_diagnostics.iter().any(|s|s.contains("at top.v:3, top.v:4")), "{w:?}");
    assert!(
        r.valid
            && r.analysis
                .iter()
                .any(|x| x.instance_path == "top/u/SIW_failed_bad_q_cut" && x.message.contains("overlapping drivers")),
        "{w:?} {:?}",
        r.analysis
    );
    let g = crate::trace::Graph::build(&p);
    let n = g.labels.iter().position(|v| v == "top/$inputs.a").unwrap();
    let pins = g.query(n, None).pins;
    assert!(pins.iter().any(|&i| g.labels[i] == "top/$outputs.z"));
    assert!(!pins.iter().any(|&i| g.labels[i] == "top/$outputs.y"));
    let y = g.labels.iter().position(|v| v == "top/$outputs.y").unwrap();
    let z = g.labels.iter().position(|v| v == "top/$outputs.z").unwrap();
    let b = g.labels.iter().position(|v| v == "top/$inputs.b").unwrap();
    assert_eq!(
        g.outcome(&g.query(n, Some(y))),
        "Inconclusive · Trace blocked"
    );
    assert_eq!(g.outcome(&g.query(b, Some(z))), "No path found");
    std::fs::write(
        &f,
        "module top(input a,b,output reg q,output z);
 always @(posedge a) q<=b;
 always @(posedge b) q<=a;
 assign z=a;
 endmodule",
    )
    .unwrap();
    let (p, w) = TopImport::open(&f).unwrap().design("top").unwrap();
    let g = crate::trace::Graph::build(&p);
    assert_eq!(g.failed.len(), 1, "{w:?}");
    let n = g.labels.iter().position(|v| v == "top/$inputs.a").unwrap();
    let z = g.labels.iter().position(|v| v == "top/$outputs.z").unwrap();
    assert!(g.query(n, Some(z)).pins.contains(&z));
    std::fs::write(
        &f,
        "module top(input a,output y,z); bad u(a,y);assign z=a;endmodule
 module bad(input a,output reg q);
 initial q <= a;
 endmodule",
    )
    .unwrap();
    let (p, w) = TopImport::open(&f).unwrap().design("top").unwrap();
    assert_eq!(crate::trace::Graph::build(&p).failed.len(), 1, "{w:?}");
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn shared_inout_array_lanes() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("top.sv");
    for (decl, bit) in [
        ("wire [1:0][3:0] w", "w[1][2]"),
        ("wire [0:1][3:0] w", "w[0][2]"),
        ("wire [3:0] w[2]", "w[1][2]"),
        ("wire w[2]", "w[0]"),
        ("wire [3:0] w[3:2]", "w[3][0]"),
    ] {
        let rtl = format!("module top(output y); {decl}; io x({bit}),z({bit}),t({bit}); assign y={bit}; endmodule module io(inout wire p);endmodule");
        std::fs::write(&f, &rtl).unwrap();
        let (p, w) = TopImport::open(&f)
            .unwrap()
            .design("top")
            .unwrap_or_else(|e| panic!("{rtl}: {e}"));
        let p = Project::decode(&p.snapshot_bytes().unwrap()).unwrap();
        let g = crate::trace::Graph::build(&p);
        assert!(g.failed.is_empty(), "{rtl} {w:?}");
        let pin = |s: &str| {
            g.labels
                .iter()
                .position(|v| v == s)
                .unwrap_or_else(|| panic!("{s} {:?}", g.labels))
        };
        let pins = g.query(pin("top/x.p"), None).pins;
        for target in ["top/z.p", "top/t.p", "top/$outputs.y"] {
            assert!(pins.contains(&pin(target)), "{rtl} {w:?}");
        }
    }
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn overlap_outputs_preserve_unaffected_logic() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("top.sv");
    let rtl = "module top(input a,b,output y,z); io x(a,y),q(b,y);assign z=a;endmodule module io(input i,output o);assign o=i;endmodule";
    std::fs::write(&f, rtl).unwrap();
    let (p, w) = TopImport::open(&f).unwrap().design("top").unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), rtl);
    let p = Project::decode(&p.snapshot_bytes().unwrap()).unwrap();
    let g = crate::trace::Graph::build(&p);
    assert_eq!(g.failed.len(), 1, "{w:?}");
    let pin = |s: &str| g.labels.iter().position(|v| v == s).unwrap();
    let pins = g.query(pin("top/$inputs.a"), None).pins;
    assert!(pins.contains(&pin("top/$outputs.z")));
    assert!(!pins.contains(&pin("top/$outputs.y")));
    assert!(crate::diagnostics::design(&p)
        .analysis
        .iter()
        .any(|x| x.code == "analysis_failed" && x.message.contains("overlapping drivers")));
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn overlap_unisolatable_top_keeps_only_verified_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("top.sv");
    let rtl = "module top(input a,b,output y); for(genvar i=0;i<2;i++) begin:G assign y=i?a:b;end endmodule";
    std::fs::write(&f, rtl).unwrap();
    let (p, w) = TopImport::open(&f).unwrap().design("top").unwrap();
    assert!(w.iter().any(|s| s.contains("entire top")), "{w:?}");
    let p = Project::decode(&p.snapshot_bytes().unwrap()).unwrap();
    let g = crate::trace::Graph::build(&p);
    assert_eq!(g.failed.len(), 1);
    let pin = |s: &str| {
        g.labels
            .iter()
            .position(|v| v == s)
            .unwrap_or_else(|| panic!("{:?}", g.labels))
    };
    assert!(!g
        .query(pin("top/$inputs.a"), None)
        .pins
        .contains(&pin("top/$outputs.y")));
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn overlap_same_file_and_tristate_pads() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("top.sv");
    let rtl = "module top(input a,b,output y,z);wire w;io x(w),q(w);
        assign w=a?1'b0:1'bz;assign w=b?1'b1:1'bz;assign z=a;
        bad u(a,b,y);endmodule
        module bad(input a,b,output y); assign y=a;assign y=b;endmodule
        module io(inout p);endmodule";
    std::fs::write(&f, rtl).unwrap();
    let (p, w) = TopImport::open(&f).unwrap().design("top").unwrap();
    let g = crate::trace::Graph::build(&p);
    assert_eq!(g.failed.len(), 2, "{w:?}");
    assert!(!g.shared_io.is_empty());
    let pin = |s: &str| g.labels.iter().position(|v| v == s).unwrap();
    assert!(g
        .query(pin("top/$inputs.a"), None)
        .pins
        .contains(&pin("top/$outputs.z")));
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn recovery_oscillator_shared_macros_and_feedback() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("top.v");
    let rtl = r#"`define C16_reference_ok_cnt 16
`define C3_reference_ok_cnt 3
module top(input ehosc_clk_delay,int_enh,ext_enh,pass,
           output reg ehosc_ok_flag,output reg [7:0] ehosc_ok_cnt,output y,z);
always @(negedge(ehosc_clk_delay))
begin
    if ((int_enh==1'b0) && (ext_enh==1'b0)) begin
        ehosc_ok_flag = 1'b0;
        ehosc_ok_cnt = 0;
    end else if (int_enh) begin
        if (ehosc_ok_cnt >= `C16_reference_ok_cnt) begin
            ehosc_ok_flag = 1'b1;
            ehosc_ok_cnt = `C16_reference_ok_cnt;
        end else begin
            ehosc_ok_flag = 1'b0;
            ehosc_ok_cnt = ehosc_ok_cnt + 1;
        end
    end else begin
        if (ehosc_ok_cnt >= `C3_reference_ok_cnt) begin
            ehosc_ok_flag = 1'b1;
            ehosc_ok_cnt = `C3_reference_ok_cnt;
        end else begin
            ehosc_ok_flag = 1'b0;
            ehosc_ok_cnt = ehosc_ok_cnt + 1;
        end
    end
end
always @(int_enh or ext_enh)
begin
    if ((int_enh==1'b0) && (ext_enh==1'b0)) begin
        ehosc_ok_flag = 1'b0;
        ehosc_ok_cnt = 0;
    end
end
assign y = pass & ehosc_ok_flag;
assign z = int_enh;
endmodule"#;
    std::fs::write(&f, rtl).unwrap();
    let (p, w) = TopImport::open(&f).unwrap().design("top").unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), rtl);
    let p = Project::decode(&p.snapshot_bytes().unwrap()).unwrap();
    assert!(
        p.import_diagnostics
            .iter()
            .any(|m| m.contains("ehosc_ok_flag")
                && m.contains("ehosc_ok_cnt")
                && m.contains("2 processes")),
        "{w:?}"
    );
    let g = crate::trace::Graph::build(&p);
    assert_eq!(g.failed.len(), 1, "{w:?}");
    let pin = |s: &str| g.labels.iter().position(|v| v == s).unwrap();
    let en = pin("top/$inputs.int_enh");
    let y = pin("top/$outputs.y");
    assert!(g.query(en, None).pins.contains(&pin("top/$outputs.z")));
    assert!(g.query(pin("top/$inputs.pass"), None).pins.contains(&y));
    assert!(!g.query(en, None).pins.contains(&y));
    assert_eq!(
        g.outcome(&g.query(en, Some(y))),
        "Inconclusive · Trace blocked"
    );
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn recovery_groups_and_independent_statements() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("top.sv");
    std::fs::write(
        &f,
        "module top(input a,b,c,output reg x,y,z,q);
always @(posedge a) begin x<=b; y<=c; end
always @(posedge b) begin y<=a; z<=c; end
always @(posedge c) z<=a;
always @(posedge a) q<=b;
always @(posedge b) q<=c;
endmodule",
    )
    .unwrap();
    let (p, w) = TopImport::open(&f).unwrap().design("top").unwrap();
    let g = crate::trace::Graph::build(&p);
    assert_eq!(g.failed.len(), 2, "{w:?}");
    assert!(w.iter().any(|m| m.contains("3 processes")), "{w:?}");
    let pin = |s: &str| g.labels.iter().position(|v| v == s).unwrap();
    let pins = g.query(pin("top/$inputs.b"), None).pins;
    assert!(pins.contains(&pin("top/$outputs.x")));
    for name in ["y", "z", "q"] {
        assert!(!pins.contains(&pin(&format!("top/$outputs.{name}"))));
    }
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn recovery_yosys_rhs_keeps_clock_and_sibling() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("top.sv");
    std::fs::write(
        &f,
        "module top(input clk,b,output reg x,y);
always @(posedge clk) begin
    x <= $sin(b);
    y <= b;
end
endmodule",
    )
    .unwrap();
    let (p, w) = TopImport::open(&f).unwrap().design("top").unwrap();
    let g = crate::trace::Graph::build(&p);
    assert_eq!(g.failed.len(), 1, "{w:?}");
    let pin = |s: &str| g.labels.iter().position(|v| v == s).unwrap();
    let clk = pin("top/$inputs.clk");
    let x = pin("top/$outputs.x");
    let b = pin("top/$inputs.b");
    assert!(g.query(clk, None).pins.contains(&x));
    assert!(g.query(b, None).pins.contains(&pin("top/$outputs.y")));
    assert!(!g.query(b, None).pins.contains(&x));
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn recovery_generated_writers_and_blocking_dependency() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("top.sv");
    std::fs::write(
        &f,
        "module top(input a,b,output reg x,y,z,output pass);
for(genvar i=0;i<2;i++) begin:G
    always @(posedge a) x<=i?b:a;
end
always @(posedge a) begin y=b; z=y; end
always @(posedge b) y=a;
assign pass=b;
endmodule",
    )
    .unwrap();
    let (p, w) = TopImport::open(&f).unwrap().design("top").unwrap();
    let g = crate::trace::Graph::build(&p);
    assert_eq!(g.failed.len(), 2, "{w:?}");
    let pin = |s: &str| g.labels.iter().position(|v| v == s).unwrap();
    let b = pin("top/$inputs.b");
    assert!(g.query(b, None).pins.contains(&pin("top/$outputs.pass")));
    for name in ["x", "y", "z"] {
        let dest = pin(&format!("top/$outputs.{name}"));
        assert_eq!(
            g.outcome(&g.query(b, Some(dest))),
            "Inconclusive · Trace blocked"
        );
    }
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn recovery_observer_preserves_assignment() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("top.sv");
    std::fs::write(
        &f,
        "module top(input clk,b,output reg x);
always @(posedge clk) begin
    $shm_probe(b);
    x <= b;
end
endmodule",
    )
    .unwrap();
    let (p, w) = TopImport::open(&f).unwrap().design("top").unwrap();
    assert!(w.iter().any(|m| m.contains("$shm_probe")), "{w:?}");
    let g = crate::trace::Graph::build(&p);
    let pin = |s: &str| g.labels.iter().position(|v| v == s).unwrap();
    assert!(g
        .query(pin("top/$inputs.b"), None)
        .pins
        .contains(&pin("top/$outputs.x")));
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn recursive_header_inference_across_logic_and_parent_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("top.sv");
    let leaf = dir.path().join("ehosc.sv");
    let broken = "module EHOSC(input [7:0] I,output [ O);assign O=I;endmodule";
    std::fs::write(&leaf, broken).unwrap();
    for (link, expected) in [(".I(d),.O(q)", "EHOSC"), (".*", "controller")] {
        let source = format!(
            "module top(input clk,input [7:0] a,output [7:0] y,z);
controller u(clk,a,y);
assign z=~a;
endmodule
module controller(input clk,input [7:0] a,output logic [7:0] y);
logic [7:0] d,q;
always @(posedge clk) d<=a;
EHOSC osc({link});
assign y=q ^ a;
endmodule"
        );
        std::fs::write(&file, &source).unwrap();
        let (p, w) = TopImport::open(&file).unwrap().design("top").unwrap();
        assert_eq!(std::fs::read_to_string(&leaf).unwrap(), broken);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), source);
        let p = Project::decode(&p.snapshot_bytes().unwrap()).unwrap();
        let summary = ImportSummary::new(&p);
        assert_eq!(summary.status, "Partial");
        assert_eq!(summary.failed, 1, "{w:?}");
        let sheet = p.modules.get("controller").unwrap_or(&p);
        let def = sheet
            .definitions
            .values()
            .find(|d| d.rtl_type.as_deref() == Some(expected))
            .unwrap_or_else(|| panic!("{w:?}"));
        assert!(def.trace_blocked);
        if link != ".*" {
            assert!(def
                .ports
                .iter()
                .any(|p| p.name == "I" && !p.output && p.width == 8));
            assert!(def
                .ports
                .iter()
                .any(|p| p.name == "O" && p.output && p.width == 8));
            assert!(w.iter().any(|s| s.contains("inferred pins from parent")));
        }
        let g = crate::trace::Graph::build(&p);
        let pin = |s: &str| g.labels.iter().position(|v| v == s).unwrap();
        assert!(g
            .query(pin("top/$inputs.a"), None)
            .pins
            .contains(&pin("top/$outputs.z")));
    }
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn recursive_slang_and_two_successive_yosys_failures() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("top.sv");
    std::fs::write(
        &file,
        "module top(input clk,a,b,output reg x,y,output p,q,r,output reg m);
broken u(a,p); semantic v(a,q);
always @(posedge clk) x <= $sin(a);
always @(posedge clk) y <= $cos(b);
always @(posedge a) m<=b;
always @(posedge b) m<=a;
assign r=~a;
endmodule
module broken(input a,output y);assign y=;endmodule
module semantic(input a,output y);assign y=not_declared;endmodule",
    )
    .unwrap();
    let (p, w) = TopImport::open(&file).unwrap().design("top").unwrap();
    let p = Project::decode(&p.snapshot_bytes().unwrap()).unwrap();
    assert_eq!(ImportSummary::new(&p).failed, 5, "{w:?}");
    let g = crate::trace::Graph::build(&p);
    let pin = |s: &str| g.labels.iter().position(|v| v == s).unwrap();
    assert!(g
        .query(pin("top/$inputs.a"), None)
        .pins
        .contains(&pin("top/$outputs.r")));
    let pins = g.query(pin("top/$inputs.clk"), None).pins;
    assert!(pins.contains(&pin("top/$outputs.x")) && pins.contains(&pin("top/$outputs.y")));
    assert!(
        crate::diagnostics::design(&p)
            .analysis
            .iter()
            .filter(|x| x.code == "analysis_failed")
            .count()
            >= 5
    );
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn recursive_locationless_loop_isolated_by_hierarchy() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("top.sv");
    std::fs::write(
        &file,
        "module top(input a,b,output y,z);
good u(a,z);bad v(b,y);endmodule
module good(input a,output y); assign y=~a;endmodule
module bad(input a,output y); assign y=y^a;endmodule",
    )
    .unwrap();
    let (p, w) = TopImport::open(&file).unwrap().design("top").unwrap();
    assert!(p.modules.contains_key("good"), "{w:?}");
    assert!(
        w.iter()
            .any(|m| m.contains("Black box bad:") && m.contains("logic loop")),
        "{w:?}"
    );
    assert_eq!(ImportSummary::new(&p).failed, 1);
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn recursive_top_damaged_header_keeps_verified_ports_only() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("top.sv");
    std::fs::write(
        &file,
        "module top(input [7:0] a, output [ y);assign y=a;endmodule",
    )
    .unwrap();
    let (p, w) = TopImport::open(&file).unwrap().design("top").unwrap();
    assert!(w.iter().any(|m| m.contains("Partial interface")), "{w:?}");
    let g = crate::trace::Graph::build(&p);
    assert_eq!(g.failed.len(), 1);
    assert!(g.labels.iter().any(|s| s == "top/$inputs.a"));
    assert!(!g.labels.iter().any(|s| s == "top/$outputs.y"));
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn recursive_locationless_independent_failures_keep_healthy_siblings() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("top.sv");
    std::fs::write(
        &file,
        "module top(input a,b,output y,z,s,t);
good_a u(a,s);good_b v(b,t);bad_a x(a,y);bad_b w(b,z);endmodule
module good_a(input a,output y);assign y=~a;endmodule
module bad_a(input a,output y);assign y=y^a;endmodule
module good_b(input b,output z);assign z=~b;endmodule
module bad_b(input b,output z);assign z=z^b;endmodule",
    )
    .unwrap();
    let (p, w) = TopImport::open(&file).unwrap().design("top").unwrap();
    assert!(
        p.modules.contains_key("good_a") && p.modules.contains_key("good_b"),
        "{w:?}"
    );
    let summary = ImportSummary::new(&p);
    assert_eq!(
        (
            summary.failed,
            summary.complete_sheets,
            summary.partial_sheets
        ),
        (2, 2, 1),
        "{w:?}"
    );
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn recursive_truncated_child_and_incompatible_port_names() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("top.sv");
    let child = dir.path().join("child.sv");
    std::fs::write(
        &file,
        "module top(input a,output y,z);child u(.I(a),.O(y));assign z=a;endmodule",
    )
    .unwrap();
    for source in [
        "module child(input a,output y);assign y=",
        "module child(input a,output y);assign y=a;endmodule",
    ] {
        std::fs::write(&child, source).unwrap();
        let (p, w) = TopImport::open(&file).unwrap().design("top").unwrap();
        assert!(
            w.iter()
                .any(|m| m.contains("Black box child:") && m.contains("inferred pins")),
            "{w:?}"
        );
        let g = crate::trace::Graph::build(&p);
        let pin = |s: &str| g.labels.iter().position(|v| v == s).unwrap();
        let a = pin("top/$inputs.a");
        assert!(g.query(a, None).pins.contains(&pin("top/$outputs.z")));
        assert_eq!(
            g.outcome(&g.query(a, Some(pin("top/$outputs.y")))),
            "Inconclusive · Trace blocked"
        );
    }
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn recursive_batch_keeps_healthy_sheets() {
    use std::fmt::Write;
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("chip.sv");
    let mut rtl = String::from("module chip(input a,output [511:0] y);\n");
    for i in 0..512 {
        writeln!(rtl, "unit{i} u{i}(.I(a),.O(y[{i}]));").unwrap();
    }
    rtl.push_str("endmodule\n");
    for i in 0..512 {
        let body = match i % 32 {
            0 => "input I,output [ O);assign O=I;",
            1 => "input I,output O);assign O=;",
            2 => "input I,output O);assign O=unknown_name;",
            3 => "input I,output reg O);always @(posedge I) O<=1;always @(negedge I) O<=0;",
            _ => "input I,output O);assign O=~I;",
        };
        writeln!(rtl, "module unit{i}({body}endmodule").unwrap();
    }
    std::fs::write(&f, &rtl).unwrap();
    let (p, w) = TopImport::open(&f).unwrap().design("chip").unwrap();
    let saved = Project::decode(&p.snapshot_bytes().unwrap()).unwrap();
    let summary = ImportSummary::new(&saved);
    assert_eq!(summary.failed, 64, "{:?}", w.first());
    assert_eq!(summary.complete_sheets, 448);
    assert_eq!(summary.partial_sheets, 17);
    assert_eq!(std::fs::read_to_string(f).unwrap(), rtl);
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn conditional_gpio_keeps_hierarchy_and_review_trace() {
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path().join("chip.sv");
    let guard = "`ifdef POWER_AWARE\nwire spare;\n`endif\n";
    std::fs::write(
        &top,
        format!("module chip(inout wire AY,PAD,input en,output ok);
            iotop u_io(AY,PAD,en); assign ok=en;
            {guard}endmodule"),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("iotop.sv"),
        format!("module iotop(inout wire AY,PAD,input en);
            gpio u_GPIO0(AY,PAD,en);
            {guard}endmodule"),
    )
    .unwrap();
    let pad = dir.path().join("gpio.v");
    let body = "module gpio(inout wire AY,PAD,input en);
        tranif1 (AY,PAD,en);
        nmos (AY,1'bx,~en);";
    std::fs::write(&pad, format!("{body}\n{guard}endmodule")).unwrap();
    let (project, warnings) = TopImport::open(&top).unwrap().design("chip").unwrap();
    assert!(project.modules.contains_key("iotop"), "{warnings:?}");
    let findings = crate::diagnostics::design(&project).analysis;
    assert!(findings.iter().any(|m| m.code == "analysis_failed"
        && m.instance_path.ends_with("u_GPIO0")
        && m.message.contains("overlapping drivers")));
    let dst = tempfile::tempdir().unwrap();
    crate::audit::save(&project, dst.path()).unwrap();
    let saved = crate::project_files::load(dst.path()).unwrap();
    for p in [&project, &saved] {
        let summary = ImportSummary::new(p);
        assert_eq!((summary.status, summary.failed), ("Partial", 1));
        let g = crate::trace::Graph::build(p);
        let pin = |s: &str| g.labels.iter().position(|v| v == s).unwrap();
        assert_eq!(
            g.outcome(&g.query(pin("chip/$inputs.en"), Some(pin("chip/$outputs.ok")))),
            "Path found"
        );
        assert_eq!(g.failed.len(), 1);
    }
    let json = std::fs::read_to_string(dst.path().join("project.json")).unwrap();
    assert!(!json.contains("gpio.v") && !json.contains("overlapping drivers"));
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn leading_include_preserves_independent_trace() {
    for (header, body) in [
        (
            "package defs; endpackage",
            "always_comb y=a; always_comb y=b;",
        ),
        (
            "                              module bad(input a,output y); assign y = ; endmodule",
            "bad u(a,y);",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("top.sv");
        std::fs::write(dir.path().join("defs.svh"), header).unwrap();
        let rtl = format!(
            "`include \"defs.svh\"\nmodule top(input a,b,output logic y,output ok); assign ok=a; {body} endmodule"
        );
        std::fs::write(&file, rtl).unwrap();
        let (project, _) = TopImport::open(&file).unwrap().design("top").unwrap();
        let graph = crate::trace::Graph::build(&project);
        let pin = |s: &str| graph.labels.iter().position(|v| v == s).unwrap();
        let input = pin("top/$inputs.a");
        for (output, outcome) in [
            ("top/$outputs.ok", "Path found"),
            ("top/$outputs.y", "Inconclusive · Trace blocked"),
        ] {
            assert_eq!(
                graph.outcome(&graph.query(input, Some(pin(output)))),
                outcome,
                "{body}"
            );
        }
    }
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn review_copy_keeps_blocked_paths_without_private_rtl() {
    for (case, src) in [
        (
            "multi",
            "module top(input a,b,output y,z);reg secret_count;
            always @(posedge a) secret_count<=b;
            always @(posedge b) secret_count<=a;
            assign y=secret_count;assign z=a;endmodule",
        ),
        (
            "inferred",
            "module top(input a,b,output y,z);bad u(.I(a),.O(y));assign z=a;endmodule
            module bad(input I,output [ O);assign O=I;endmodule",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("private_source.sv");
        std::fs::write(&f, src).unwrap();
        let (source, _) = TopImport::open(&f).unwrap().design("top").unwrap();
        let dst = tempfile::tempdir().unwrap();
        crate::audit::save(&source, dst.path()).unwrap();
        let data = std::fs::read_to_string(dst.path().join("project.json")).unwrap();
        for token in [
            "secret_count",
            "SIW_failed",
            "private_source.sv",
            "import_diagnostics",
            "rtl_span",
        ] {
            assert!(!data.contains(token), "{case}: {token}");
        }
        let saved = crate::project_files::load(dst.path()).unwrap();
        let mut legacy = saved.clone();
        for d in legacy.definitions.values_mut() {
            d.review_boundary = None;
        }
        let legacy = Project::decode(&legacy.snapshot_bytes().unwrap()).unwrap();
        assert_eq!(ImportSummary::new(&legacy).failed, 1);
        assert_eq!(crate::trace::Graph::build(&legacy).failed.len(), 1);
        for copy in [&saved, &crate::audit::project(&saved).unwrap()] {
            let g = crate::trace::Graph::build(copy);
            let pin = |s: &str| g.labels.iter().position(|v| v == s).unwrap();
            let a = pin("top/$inputs.a");
            assert_eq!(
                g.outcome(&g.query(a, Some(pin("top/$outputs.y")))),
                "Inconclusive · Trace blocked"
            );
            assert_eq!(
                g.outcome(&g.query(a, Some(pin("top/$outputs.z")))),
                "Path found"
            );
            let summary = ImportSummary::new(copy);
            assert_eq!((summary.status, summary.failed), ("Partial", 1));
            let issues = crate::diagnostics::design(copy).analysis;
            assert!(issues.iter().any(|m| m.code == "analysis_failed"
                && m.message.contains("Inferred pins") == (case == "inferred")));
        }
    }
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn review_copy_keeps_shared_pads_and_opaque_boundaries() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("top.sv");
    std::fs::write(
        &f,
        "module top(input d,output y,z,q);wire w;io a(w,d,y);io b(w,d,z);assign q=w;endmodule
        (* blackbox *) module io(inout p,input d,output y);endmodule",
    )
    .unwrap();
    let (src, _) = TopImport::open(&f).unwrap().design("top").unwrap();
    let limited = crate::audit::project_with_limits(
        &src,
        crate::trace_settings::Limits {
            inputs: 1,
            outputs: 1,
        },
    )
    .unwrap();
    let limited = Project::decode(&limited.snapshot_bytes().unwrap()).unwrap();
    let summary = ImportSummary::new(&limited);
    assert_eq!((summary.trace_blocked, summary.failed), (2, 0));
    assert_eq!(
        crate::trace::Graph::with_limits(&limited, Default::default())
            .stopped
            .len(),
        2
    );
    let copy = crate::audit::project(&src).unwrap();
    let saved = Project::decode(&copy.snapshot_bytes().unwrap()).unwrap();
    let g = crate::trace::Graph::build(&saved);
    assert_eq!(g.shared_io.len(), 2);
    assert_eq!(ImportSummary::new(&saved).black_boxes, 2);
    let pin = |s: &str| g.labels.iter().position(|v| v == s).unwrap();
    let b = pin("top/b.p");
    assert!(g.query(pin("top/a.p"), Some(b)).pins.contains(&b));
    assert!(!g
        .query(pin("top/$inputs.d"), None)
        .pins
        .contains(&pin("top/$outputs.q")));
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn bottom_up_preserves_healthy_specializations() {
    for fault in [
        "assign y=unknown_name;",
        "assign y=a; assign y=~a;",
        "assign y=y^a;",
        "assign y=$sin(a);",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("top.sv");
        let rtl = format!(
            "module top(input a,output y,z);
leaf #(0) healthy(a,y); leaf #(1) faulty(a,z); endmodule
module leaf #(parameter BAD=0)(input a,output y);
if(BAD) begin: bad {fault} end
else begin: good assign y=~a; end
endmodule"
        );
        std::fs::write(&file, &rtl).unwrap();
        let (p, notes) = TopImport::open(&file).unwrap().design("top").unwrap();
        assert!(notes.iter().any(|s| s.contains("top.faulty")), "{notes:?}");
        let p = Project::decode(&p.snapshot_bytes().unwrap()).unwrap();
        assert!(p.modules.contains_key("leaf") || p.modules.contains_key("leaf$top.healthy"), "{notes:?}");
        let g = crate::trace::Graph::build(&p);
        let pin = |s: &str| g.labels.iter().position(|v| v == s).unwrap();
        let r = g.query(pin("top/$inputs.a"), None);
        assert!(r.pins.contains(&pin("top/$outputs.y")), "{notes:?}");
        assert!(!r.pins.contains(&pin("top/$outputs.z")));
        assert_eq!(ImportSummary::new(&p).failed, 1);
        assert_eq!(std::fs::read_to_string(file).unwrap(), rtl);
    }
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn bottom_up_loop_never_masks_parent_based_on_sibling_name() {
    for sibling in ["B", "Z"] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("top.sv");
        std::fs::write(
            &file,
            format!(
                "module top(input a,b,output y,z);
Middle u(a,y); {sibling} v(b,z); endmodule
module Middle(input a,output y); leaf u(a,y); endmodule
module {sibling}(input a,output y); if (0) begin: off leaf unused(a,y); end
else begin: on assign y=~a; end endmodule
module leaf(input a,output y); assign y=y^a; endmodule"
            ),
        )
        .unwrap();
        let (p, notes) = TopImport::open(&file).unwrap().design("top").unwrap();
        assert!(
            p.modules.contains_key("Middle") && p.modules.contains_key(sibling),
            "{notes:?}"
        );
        assert!(
            notes.iter().any(|m| m.contains("Black box leaf:")),
            "{notes:?}"
        );
        assert_eq!(ImportSummary::new(&p).failed, 1);
    }
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn bottom_up_single_parameterized_child_keeps_healthy_assignment() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("top.sv");
    std::fs::write(
        &file,
        "module top(input clk,b,output x,y);
leaf #(1) u(clk,b,x,y);endmodule
module leaf #(parameter N=0)(input clk,b,output reg x,y);
always @(posedge clk) begin
 x <= $sin(b);
 y <= b;
end
endmodule",
    )
    .unwrap();
    let (p, warnings) = TopImport::open(&file).unwrap().design("top").unwrap();
    assert!(p.modules.contains_key("leaf"), "{warnings:?}");
    let g = crate::trace::Graph::build(&p);
    let pin = |s: &str| g.labels.iter().position(|v| v == s).unwrap();
    let result = g.query(pin("top/$inputs.b"), None);
    assert!(result.pins.contains(&pin("top/$outputs.y")));
    assert!(!result.pins.contains(&pin("top/$outputs.x")));
    assert_eq!(ImportSummary::new(&p).failed, 1);
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn generated_gpio_isolates_only_failed_configuration() {
    for fault in [
        "assign y=y^a;",
        "assign y=$sin(a);",
        "assign y=missing;",
        "assign y=a; assign y=~a;",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("top.sv");
        let rtl = format!(
            "module top(input a,output y0,y1,y2,y3);
wire [3:0] y; assign {{y3,y2,y1,y0}}=y;
for(genvar i=0;i<4;i++) begin:g
    gpio #(.ID(i)) u(a,y[i]);
end
endmodule
module gpio #(parameter ID=0)(input a,output y);
if(ID==2) begin: bad
{fault}
end else begin: good
assign y=~a;
end
endmodule"
        );
        std::fs::write(&file, &rtl).unwrap();
        let (p, w) = TopImport::open(&file).unwrap().design("top").unwrap();
        let p = Project::decode(&p.snapshot_bytes().unwrap()).unwrap();
        assert_eq!(ImportSummary::new(&p).failed, 1, "{fault} {w:?}");
        assert!(w.iter().any(|s| s.contains("top.g[2].u")), "{w:?}");
        let g = crate::trace::Graph::build(&p);
        let pin = |s: &str| g.labels.iter().position(|v| v == s).unwrap();
        let r = g.query(pin("top/$inputs.a"), None);
        for i in 0..4 {
            assert_eq!(
                r.pins.contains(&pin(&format!("top/$outputs.y{i}"))),
                i != 2,
                "{fault} {i} {w:?}"
            );
        }
        assert_eq!(std::fs::read_to_string(file).unwrap(), rtl);
    }
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn generated_gpio_preserves_widths_and_reuses_equal_settings() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("top.sv");
    std::fs::write(
        &file,
        "module top(input [5:0] a, output [5:0] y);
for(genvar i=0;i<2;i++) begin:g
    gpio #(.W(1)) small_gpio(a[i*3],y[i*3]);
    gpio #(.W(2)) wide_gpio(a[i*3+1+:2],y[i*3+1+:2]);
end
endmodule
module gpio #(parameter W=1)(input [W-1:0] a,output [W-1:0] y);
assign y=~a;
endmodule",
    )
    .unwrap();
    let n = TopImport::open(&file).unwrap().compile("top").unwrap();
    assert!(n.stopped.is_empty(), "{:?}", n.warnings);
    for i in 0..2 {
        for (cell, width) in [("small_gpio", 1), ("wide_gpio", 2)] {
            let key = format!("gpio$top.g[{i}].{cell}");
            let m = &n.modules[&key];
            assert_eq!(m.ports["a"].bits.len(), width);
            assert_eq!(m.ports["y"].bits.len(), width);
            assert_eq!(n.modules["top"].cells[&format!("g[{i}].{cell}")].ty, key);
        }
    }
    assert!(
        !n.warnings
            .iter()
            .any(|w| w.contains("Resizing cell port") || w.contains("has no driver.")),
        "{:?}",
        n.warnings
    );
}
