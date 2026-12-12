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
