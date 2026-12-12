use super::*;
use crate::model::{End, Kind};
use std::collections::BTreeSet;
use std::path::PathBuf;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/axis_uart")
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
fn ambiguous_active_module_is_rejected_and_inactive_branch_is_ignored() {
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
    let error = TopImport::open(&top)
        .unwrap()
        .compile("chosen")
        .err()
        .unwrap();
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
    assert!(TopImport::open(&file)
        .unwrap()
        .compile("top")
        .err()
        .unwrap()
        .contains("Unknown black box direction"));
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
    let p = net.project("mixed").unwrap();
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
        .env("SILICONWORKS_YOSYS", saved.path().join("absent-yosys"))
        .env(
            "SILICONWORKS_SLANG_PYTHON",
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
    for a in ["lo", "hi", "clk", "rst", "en"] {
        assert_eq!(path(&p, a, "y0"), a != "hi", "{a}");
        assert_eq!(path(&p, a, "y1"), a != "lo", "{a}");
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
fn incomplete_black_box_evidence_and_driver_conflicts_stop_before_synthesis() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source.sv");
    for (body, reason) in [
        (
            "wire [3:0] w; assign w[1:0]=a; missing u(.p(w));",
            "Unknown black box direction",
        ),
        (
            "wire w; missing u(.p(w)); missing v(.p(w)); assign y=w;",
            "Unknown black box direction",
        ),
        ("assign y=a; assign y[1:0]=a[3:2];", "overlapping drivers"),
        (
            "missing u(.p(a)); missing v(.p(y));",
            "Conflicting black box pin",
        ),
    ] {
        std::fs::write(
            &file,
            format!("module top(input [3:0] a,output [3:0] y); {body} endmodule"),
        )
        .unwrap();
        let err = TopImport::open(&file)
            .unwrap()
            .compile("top")
            .err()
            .unwrap();
        assert!(err.contains(reason), "{err}");
    }
}

#[test]
#[ignore = "requires pyslang and Yosys read_slang"]
fn mixed_regression_through_import_and_trace() {
    #[derive(Deserialize)]
    struct Case {
        name: String,
        src: String,
        expected: BTreeSet<String>,
        review: Option<String>,
    }
    let cases: Vec<Case> =
        serde_json::from_str(include_str!("../../tests/fixtures/slang/mixed.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source.sv");
    let mut failures = Vec::new();
    for c in cases {
        std::fs::write(&file, c.src).unwrap();
        let result = TopImport::open(&file)
            .and_then(|top| top.compile("top"))
            .and_then(|n| n.project("top"));
        if let Some(reason) = c.review {
            if !result.err().is_some_and(|e| e.contains(&reason)) {
                failures.push(format!("{}: expected review for {reason}", c.name));
            }
            continue;
        }
        match result {
            Err(e) => failures.push(format!("{}: {e}", c.name)),
            Ok(p) => {
                let graph = crate::trace::Graph::build(&p);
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
