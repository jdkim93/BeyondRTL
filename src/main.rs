#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod canvas;
mod cli;
mod connection_index;
mod diagnostics;
mod disk;
mod editor;
mod followup;
mod hsr;
mod icons;
mod logic_block;
mod model;
mod notes;
mod project_files;
mod project_guides;
mod rdl;
mod review;
mod router;
mod rtl;
mod rtl_changes;
mod theme;
mod trace;

fn main() -> eframe::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|v| v == "--font-license") {
        print!("{}", include_str!("../assets/fonts/OFL.txt"));
        return Ok(());
    }
    if matches!(
        args.first().and_then(|v| v.to_str()),
        Some("validate" | "inspect" | "connections" | "trace" | "--help" | "-h")
    ) {
        if args[0] == "--help" || args[0] == "-h" {
            println!("{}", cli::HELP);
            return Ok(());
        }
        match cli::run(&args) {
            Ok(data) => {
                println!("{}", data);
                if args[0] == "validate" && data["valid"] == false {
                    std::process::exit(1)
                }
            }
            Err(e) => {
                eprintln!("{}", serde_json::json!({"error":e}));
                std::process::exit(1)
            }
        }
        return Ok(());
    }
    if args.first().is_some_and(|arg| arg == "--export-rtl-view") {
        let result = (|| -> Result<(), String> {
            if args.len() != 4 {
                return Err("Expected NETLIST MODULE OUTPUT_DIRECTORY".into());
            }
            let p = rtl::Netlist::read(std::path::Path::new(&args[1]))?
                .project(args[2].to_str().ok_or("Invalid module name")?)?;
            let dir = std::path::Path::new(&args[3]);
            if project_files::data_dir(&dir).join("project.json").exists() {
                return Err("Output already contains project.json".into());
            }
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            p.write_json(dir, true)
        })();
        if let Err(err) = result {
            eprintln!("{err}");
            std::process::exit(1)
        }
        return Ok(());
    }
    let folder = if args.len() == 2 && args[0] == "--open-project" {
        Some(std::path::PathBuf::from(&args[1]))
    } else {
        None
    };
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon/siliconworks.png"))
                    .expect("invalid bundled SiliconWorks icon"),
            )
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([920.0, 620.0]),
        ..Default::default()
    };
    eframe::run_native(
        "SiliconWorks",
        options,
        Box::new(move |cc| {
            let mut app = editor::Editor::new(cc);
            if let Some(path) = folder {
                app.open_project(path);
            }
            Ok(Box::new(app))
        }),
    )
}
