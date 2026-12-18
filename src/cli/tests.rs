use super::*;
use crate::model::{End, Kind};
fn call(cmd: &str, f: &std::path::Path, args: &[&str]) -> Result<Value, String> {
    let mut argv = vec![OsString::from(cmd), f.as_os_str().to_owned()];
    argv.extend(args.iter().map(OsString::from));
    run(&argv)
}
#[test]
fn saved_ids_notes_and_empty_groups() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("analysis.json");
    let mut p = Project::empty();
    let b = p.place_logic_block([0.; 2]);
    let m = p.place(Kind::Module, [10.; 2]);
    let group = p.create_group(b, m).unwrap();
    let mut entry = crate::notes::NoteEntry::default();
    entry.title = "Overflow handling".into();
    entry.body = vec![
        Part::Reference {
            target: Target::LocalInstance(b),
            label: "decode".into(),
        },
        Part::Pending("later".into()),
    ];
    p.notes.entry(m).or_default().functions.push(entry);
    std::fs::write(&file, p.snapshot_bytes().unwrap()).unwrap();
    let inspect_id = |s: &str| call("inspect", &file, &["--id", s]).unwrap();
    let row = inspect_id(p.groups[&group].siw_id.as_ref().unwrap());
    assert_eq!(row["abstract"], true);
    assert_eq!(row["member_count"], 0);
    assert_eq!(
        inspect_id(p.logic_blocks[&b].siw_id.as_ref().unwrap())["key"],
        key(&[b])
    );
    let refs = call("references", &file, &[&key(&[b])]).unwrap();
    let search = call("search", &file, &["OVERFLOW", "--type", "note"]).unwrap();
    assert_eq!(refs["results"], search["results"]);
    assert_eq!(refs["results"][0]["detail"]["owner"], key(&[m]));
    assert_eq!(
        call("issues", &file, &[]).unwrap()["notes"][0]["pending"][0],
        "later"
    );
    let v = call("inspect", &file, &["--limit", "1", "--offset", "1"]).unwrap();
    assert_eq!(v["pages"]["children"]["total"], 2);
    assert_eq!(v["children"].as_array().unwrap().len(), 1);
    assert!(call("inspect", &file, &["--unknown"]).is_err());
}
#[test]
fn directional_and_bit_queries_use_saved_ranges() {
    let mut p = Project::empty();
    let mut make = |output, width, range| {
        let i = p.place(Kind::Module, [0.; 2]);
        let port = p.add_port(i, output);
        let d = p.definitions.get_mut(&p.instances[&i].definition).unwrap();
        let q = d.ports.iter_mut().find(|q| q.id == port).unwrap();
        q.width = width;
        q.rtl_range = Some(range);
        End { instance: i, port }
    };
    let src = make(true, 8, [0, 7]);
    let dst = make(false, 4, [7, 4]);
    p.connect(src, dst).unwrap();
    p.set_source_range(dst, 7, 4).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    p.save(tmp.path()).unwrap();
    let k = |e: End| format!("{}#{}", key(&[e.instance]), e.port);
    let (from, to) = (k(src), k(dst));
    let trace = |x: &str, y: &str| {
        call(
            "trace",
            tmp.path(),
            &[&from, &to, "--from-bits", x, "--to-bits", y, "--reachable"],
        )
    };
    assert_eq!(trace("0", "7").unwrap()["reachable"], true);
    assert_eq!(trace("0", "4").unwrap()["reachable"], false);
    assert_eq!(trace("4:7", "7:4").unwrap()["reachable"], false);
    assert!(trace("8", "4").is_err());
    let v = call("connections", tmp.path(), &[&to, "--driver"]).unwrap();
    assert!(v.get("outgoing").is_none());
    assert_eq!(v["incoming"][0]["from"]["key"], from);
}
#[test]
#[ignore = "requires installed RTL tools"]
fn raw_analysis_diff_readonly_and_rename() {
    let tmp = tempfile::tempdir().unwrap();
    let rtl = tmp.path().join("top.sv");
    let out = tmp.path().join("fresh.json");
    let write = |name: &str| {
        std::fs::write(
            &rtl,
            format!(
                r#"module top(input logic a,b,output logic y);
 (* siw_block="{name}", siw_block_id="decode_01" *) assign y=a & b;
 endmodule"#
            ),
        )
        .unwrap()
    };
    write("first");
    let analyze = || {
        call(
            "analyze",
            &rtl,
            &["--top", "top", "--output", out.to_str().unwrap()],
        )
    };
    analyze().unwrap();
    let before = std::fs::read(&out).unwrap();
    let diff = || call("diff", &out, &["--rtl", rtl.to_str().unwrap(), "--details"]).unwrap();
    assert_eq!(diff()["summary"]["total"], 0);
    write("second");
    let cached = call("diff", &out, &["--analysis", out.to_str().unwrap()]).unwrap();
    assert_eq!(cached["rtl_reanalyzed"], false);
    assert_eq!(cached["summary"]["total"], 0);
    let v = diff();
    assert_eq!(v["summary"]["renamed"], 1, "{v}");
    assert_eq!(v["changes"][0]["renamed"], true);
    assert!(analyze().is_err());
    assert_eq!(before, std::fs::read(&out).unwrap());
    assert!(!tmp.path().join(".github").exists());
}
#[test]
fn inspect_direct_and_transitive_queries_share_saved_occurrence_keys() {
    let p = Project::example();
    let folder = tempfile::tempdir().unwrap();
    crate::project_files::create(folder.path(), &p).unwrap();
    let g = Graph::build(&p);
    let w = &p.connections[0];
    let src = g.ids[&(vec![w.from.instance], w.from.port)];
    let dst = g.ids[&(vec![w.to.instance], w.to.port)];
    let run_cmd = |cmd: &str, args: &[&str]| {
        let mut argv = vec![OsString::from(cmd), folder.path().as_os_str().to_owned()];
        argv.extend(args.iter().map(OsString::from));
        run(&argv)
    };
    let root = run_cmd("inspect", &[]).unwrap();
    assert!(!root["children"].as_array().unwrap().is_empty());
    let block = run_cmd("inspect", &[&key(&[w.from.instance])]).unwrap();
    assert!(!block["function_notes"].as_array().unwrap().is_empty());
    let src_key = pin(&g, src)["key"].as_str().unwrap().to_owned();
    assert!(!run_cmd("connections", &[&src_key]).unwrap()["outgoing"]
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(
        run_cmd("trace", &[&src_key, &g.labels[dst]]).unwrap()["reachable"],
        true
    );
    assert!(run_cmd("connections", &["missing"]).is_err());
}

#[test]
fn reused_sheet_requires_scope_and_keeps_note_ownership() {
    let mut p = Project::empty();
    let mut inner = Project::empty();
    inner.name = "unit".into();
    let b = inner.place_logic_block([0.; 2]);
    let id = inner.logic_blocks[&b].siw_id.clone().unwrap();
    let m = p.place(Kind::Module, [0.; 2]);
    let def = p.instances[&m].definition;
    p.definitions.get_mut(&def).unwrap().rtl_type = Some("unit".into());
    p.modules.insert("unit".into(), inner);
    let other = p.instantiate(def, [100.; 2]);
    for (i, tag) in [(m, "RX"), (other, "TX")] {
        let n = p.notes.entry(i).or_default();
        n.functions.push(
            vec![Part::Reference {
                target: Target::Child(b),
                label: tag.into(),
            }]
            .into(),
        );
        n.children
            .entry(b)
            .or_default()
            .functions
            .push(vec![Part::Text(tag.into())].into());
    }
    let tmp = tempfile::tempdir().unwrap();
    p.save(tmp.path()).unwrap();
    assert!(call("inspect", tmp.path(), &["--id", &id]).is_err());
    let row = call(
        "inspect",
        tmp.path(),
        &["--id", &id, "--scope", &key(&[other])],
    )
    .unwrap();
    assert_eq!(row["function_notes"][0]["body"][0]["Text"], "TX");
    let refs = call("references", tmp.path(), &[&key(&[m, b])]).unwrap();
    assert_eq!(refs["pages"]["results"]["total"], 1);
    assert_eq!(refs["results"][0]["detail"]["owner"], key(&[m]));
}
#[test]
fn changed_register_reports_affected_note_without_mutation() {
    let mut p = Project::empty();
    let m = p.place(Kind::Module, [0.; 2]);
    let file = std::path::PathBuf::from("rdl/sample.rdl");
    let mut rows: Vec<crate::rdl::Item> = serde_json::from_value(
        json!([{"path":"top.ctrl.a","kind":"Field","address":0,"msb":7,"lsb":7,"access":"rw"}]),
    )
    .unwrap();
    p.rdl.update(file.clone(), rows.clone()).unwrap();
    let id = *p.rdl.sources[0].items.keys().next().unwrap();
    p.notes.entry(m).or_default().checks.push(
        vec![Part::Reference {
            target: Target::Rdl(id),
            label: "field".into(),
        }]
        .into(),
    );
    let before = p.clone();
    rows[0].msb = Some(6);
    rows[0].lsb = Some(6);
    let result = catalog::rdl_diff(
        &p,
        file,
        rows,
        &Args::parse(&[
            "diff".into(),
            ".".into(),
            "--rdl".into(),
            "test".into(),
            "--details".into(),
        ])
        .unwrap(),
    )
    .unwrap();
    assert_eq!(result["summary"]["total"], 1);
    assert_eq!(result["pages"]["affected_notes"]["total"], 1);
    assert!(p == before);
}

#[test]
fn blocked_is_not_a_negative_trace_result() {
    let mut p = Project::empty();
    p.name = "top".into();
    let id = p.place(Kind::Module, [10., 10.]);
    p.instances.get_mut(&id).unwrap().name = "broken".into();
    p.add_port(id, false);
    p.add_port(id, true);
    let d = p.definitions.get_mut(&p.instances[&id].definition).unwrap();
    d.rtl_type = Some("bad".into());
    d.trace_blocked = true;
    d.ports[0].name = "a".into();
    d.ports[1].name = "y".into();
    p.import_diagnostics.push("Black box bad: test.sv:4".into());
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("project.json");
    std::fs::write(&file, p.snapshot_bytes().unwrap()).unwrap();
    for cmd in ["issues", "validate"] {
        let r = call(cmd, &file, &[]).unwrap();
        assert_eq!(r["valid"], true);
        assert_eq!(r["analysis"][0]["trace"], "Blocked");
    }
    let r = call(
        "trace",
        &file,
        &["top/broken.a", "top/broken.y", "--reachable"],
    )
    .unwrap();
    assert!(r["reachable"].is_null());
    assert_eq!(r["blocked"][0], "top/broken");
}

#[test]
#[ignore = "requires installed RTL tools"]
fn import_reports_blocked_trace_after_reload() {
    let tmp = tempfile::tempdir().unwrap();
    let rtl = tmp.path().join("top.sv");
    let out = tmp.path().join("saved.json");
    std::fs::write(
        &rtl,
        "module top(input a,b, output q);assign q=a;assign q=b;endmodule",
    )
    .unwrap();
    let imported = call("analyze", &rtl, &["--output", out.to_str().unwrap()]).unwrap();
    assert_eq!(imported["import_summary"]["trace_blocked"], 1);
    assert_eq!(imported["import_summary"]["failed"], 1);
    let saved = call("issues", &out, &[]).unwrap();
    assert_eq!(imported["analysis"], saved["analysis"]);
    assert!(saved["analysis"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["code"] == "analysis_failed" && r["trace"] == "Blocked"));
}
