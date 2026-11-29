use super::*;
use crate::model::{End, Kind};
use std::collections::BTreeSet;
use std::path::PathBuf;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/uart")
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
#[ignore = "requires a Yosys installation"]
fn verilog_files_through_real_frontend() {
    let files = ["uart.v", "uart_rx.v", "uart_tx.v"].map(|n| fixture().join("rtl").join(n));
    verify_uart(&Netlist::verilog(&files).unwrap());
}

#[test]
fn full_uart16550_saved_hierarchy_matches_every_netlist_sink() {
    let dir = fixture().with_file_name("uart16550");
    let n = Netlist::read(&dir.join("netlist.json")).unwrap();
    let root = Project::load(&dir.join("view")).unwrap();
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
fn recursive_folder_import_resolves_headers_and_retains_roots() {
    let temp = tempfile::tempdir().unwrap();
    for dir in ["sub dir", "inc"] {
        std::fs::create_dir(temp.path().join(dir)).unwrap();
    }
    std::fs::write(temp.path().join("inc/width.svh"), "`define DATA_BITS 4\n").unwrap();
    std::fs::write(temp.path().join("sub dir/child.sv"),"`include \"width.svh\"\nmodule child(input [`DATA_BITS-1:0] a, output [3:0] b);assign b=a;endmodule").unwrap();
    std::fs::write(temp.path().join("top.v"),"module top(input [3:0] a,output [3:0] b);child u(a,b);endmodule\nmodule other(input a,output b);assign b=a;endmodule").unwrap();
    let netlist = Netlist::folder(temp.path()).unwrap();
    assert!(netlist.project("other").is_ok());
    let p = netlist.project("top").unwrap();
    assert!(p.modules.contains_key("child"));
    assert!(p.connections.iter().any(|w| w.width == 4));
}

#[test]
#[ignore = "requires Yosys"]
fn full_uart_from_source_folder() {
    let n = Netlist::folder(&fixture().with_file_name("uart16550").join("rtl")).unwrap();
    let p = n.project("uart_top").unwrap();
    assert!(p.modules.len() >= 9);
    assert!(verify_module(&n, "uart_top", &p) > 0);
    for (key, m) in &p.modules {
        verify_module(&n, key, m);
    }
}
