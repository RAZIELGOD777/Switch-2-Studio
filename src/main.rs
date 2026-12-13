mod config;
mod ghidra_bridge;
mod nso_parser;
mod nx_container;
mod project_manager;
mod syntax;
mod ui;

use crate::config::StudioSettings;
use crate::ui::SwitchStudioApp;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--smoke-test") {
        let settings = StudioSettings::load();
        println!("SWITCH_STUDIO_RUST_OK ghidra={}", settings.ghidra_dir);
        return Ok(());
    }

    // --extract <game.xci|nsp> [out dir]: unpack the game's ExeFS without the window
    if let Some(i) = args.iter().position(|a| a == "--extract") {
        let settings = StudioSettings::load();
        let dump = std::path::PathBuf::from(args.get(i + 1).cloned().unwrap_or_default());
        let out = args.get(i + 2).map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(&settings.projects_dir).join("_extracted"));
        let res = nx_container::find_keys(&settings.keys_path)
            .ok_or_else(|| "prod.keys not found (set it in Settings)".to_string())
            .and_then(|k| nx_container::Keys::load(&k))
            .and_then(|k| nx_container::extract_exefs(&dump, &k, &out));
        match res {
            Ok(x) => {
                println!("title {} -> {}", x.title_id, x.exefs_dir.display());
                println!("files: {}", x.files.join(" "));
                let scan = nso_parser::scan_exefs_folder(x.exefs_dir.parent().unwrap_or(&x.exefs_dir));
                println!("studio sees {} executable(s){}{}", scan.binaries.len(),
                    scan.npdm.as_ref().map(|n| format!(", title {} [{}]", n.title_name, n.title_id)).unwrap_or_default(),
                    if scan.errors.is_empty() { String::new() } else { format!(", errors: {}", scan.errors.join("; ")) });
                std::process::exit(0)
            }
            Err(e) => {
                eprintln!("{}", e);
                std::process::exit(1)
            }
        }
    }

    // --decompile <exefs folder | binary> [functions]: the Decompile button's pipeline, without the window
    if let Some(i) = args.iter().position(|a| a == "--decompile") {
        let mut settings = StudioSettings::load();
        settings.ensure_ghidra_detected();
        let input = std::path::PathBuf::from(args.get(i + 1).cloned().unwrap_or_default());
        let scan = nso_parser::scan_exefs_folder(&input);
        let Some(bin) = scan.binaries.first() else {
            eprintln!("no Switch executables in {}: {}", input.display(), scan.errors.join("; "));
            std::process::exit(1)
        };
        let name = format!("cli_{}", bin.filename);
        let cfg = ghidra_bridge::PipelineConfig {
            binary_path: std::path::PathBuf::from(&bin.path),
            project_dir: std::path::PathBuf::from(&settings.projects_dir).join(&name),
            project_name: name,
            ghidra_dir: settings.ghidra_dir.clone(),
            base_address: 0x7100000000,
            max_functions: args.get(i + 2).and_then(|n| n.parse().ok()).unwrap_or(settings.max_decompile_functions),
            timeout_sec: settings.decompile_timeout_sec,
            export_disasm: settings.export_disassembly,
            export_recomp_scaffold: settings.export_recomp_scaffold,
            java_max_memory: settings.java_max_memory.clone(),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for ev in rx {
                if let ghidra_bridge::PipelineEvent::Stage(s, _) = ev {
                    println!("  {}", s);
                }
            }
        });
        let r = ghidra_bridge::run_ghidra_pipeline(cfg, Some(tx), Default::default());
        if r.success {
            println!("done: {}", r.project_dir.display());
            std::process::exit(0)
        }
        eprintln!("failed: {}", r.error_message);
        std::process::exit(1)
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Switch 2 Studio")
            .with_app_id("switch2-studio")
            .with_inner_size([1380.0, 860.0])
            .with_min_inner_size([1080.0, 700.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Switch 2 Studio",
        options,
        Box::new(|cc| Ok(Box::new(SwitchStudioApp::new(cc)))),
    )
}
