#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod audit;
mod app_paths;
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
mod session_log;
mod trace_settings;

#[cfg(feature = "software")]
fn software_renderer() -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::egui_wgpu::WgpuSetupCreateNew;
    use std::sync::Arc;

    let mut setup = WgpuSetupCreateNew::default();
    setup.instance_descriptor.backends = wgpu::Backends::DX12;
    setup.native_adapter_selector = Some(Arc::new(|adapters, surface| {
        adapters
            .iter()
            .find(|adapter| {
                adapter.get_info().device_type == wgpu::DeviceType::Cpu
                    && surface.is_none_or(|s| adapter.is_surface_supported(s))
            })
            .cloned()
            .ok_or_else(|| {
                "No Windows Direct3D 12 software adapter (WARP) supports this window.".into()
            })
    }));
    eframe::egui_wgpu::WgpuConfiguration {
        wgpu_setup: setup.into(),
        ..Default::default()
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|v| v == "--font-license") {
        print!("{}", include_str!("../assets/fonts/OFL.txt"));
        return Ok(());
    }
    if matches!(
        args.first().and_then(|v| v.to_str()),
        Some(
            "analyze"
                | "diff"
                | "search"
                | "references"
                | "registers"
                | "issues"
                | "validate"
                | "inspect"
                | "connections"
                | "trace"
                | "--help"
                | "-h"
        )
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
                println!("{}", serde_json::json!({"error":e}));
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
                .outline(args[2].to_str().ok_or("Invalid module name")?, &mut vec![])?;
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
    let (folder, defines) = match rtl::defines::launch_args(&args) {
        Ok(settings) => settings,
        Err(e) => {
            eprintln!("{e}");
            rfd::MessageDialog::new()
                .set_title("Invalid launch options")
                .set_description(e)
                .show();
            std::process::exit(2);
        }
    };
    let options = eframe::NativeOptions {
        #[cfg(feature = "software")]
        renderer: eframe::Renderer::Wgpu,
        #[cfg(feature = "software")]
        wgpu_options: software_renderer(),
        viewport: eframe::egui::ViewportBuilder::default()
            .with_icon(icons::app_icon())
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([920.0, 620.0]),
        ..Default::default()
    };
    eframe::run_native(
        "BeyondRTL",
        options,
        Box::new(move |cc| {
            #[cfg(feature = "software")]
            if let Some(state) = &cc.wgpu_render_state {
                eprintln!(
                    "BeyondRTL software renderer: {:?}",
                    state.adapter.get_info()
                );
            }
            let mut app = editor::Editor::new(cc);
            app.launch_defines = defines;
            let launch = match trace_settings::Settings::last_path() {
                Some(file) => trace_settings::Settings::load().startup(&file, folder),
                None => folder,
            };
            if let Some(path) = launch {
                app.open_project(path);
            }
            Ok(Box::new(app))
        }),
    )
}
