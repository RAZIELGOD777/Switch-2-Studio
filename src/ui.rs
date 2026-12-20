#[path = "shell.rs"]
mod shell;
use crate::config::{
    detect_ghidra_installations, get_analyze_headless_path, StudioSettings,
};
use crate::ghidra_bridge::{
    launch_ghidra_gui, run_ghidra_pipeline, PipelineConfig, PipelineEvent, PipelineResult,
};
use crate::native::{self, Game, Job, Options, Renderer};
use crate::nso_parser::{
    convert_to_elf64, scan_exefs_folder, ExeFSScanResult, SwitchBinaryInfo,
};
use crate::project_manager::{
    load_project, save_project_manifest, LoadedProject,
};
use crate::syntax::{highlight_aarch64, highlight_c_code};
use egui::{
    Align, Color32, CornerRadius, FontId, Frame, Layout, Margin, RichText, ScrollArea, Stroke,
    Vec2,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

// Switch Obsidian Dark Palette
const BG_ROOT: Color32 = Color32::from_rgb(0x0C, 0x0C, 0x10);
const BG_SIDEBAR: Color32 = Color32::from_rgb(0x12, 0x12, 0x18);
const BG_CARD: Color32 = Color32::from_rgb(0x18, 0x18, 0x20);
const BG_INPUT: Color32 = Color32::from_rgb(0x10, 0x10, 0x16);
const BG_CODE: Color32 = Color32::from_rgb(0x0A, 0x0A, 0x0E);
const BORDER: Color32 = Color32::from_rgb(0x2A, 0x2A, 0x36);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xEE, 0xF2, 0xF9);
const TEXT_SECONDARY: Color32 = Color32::from_rgb(0x94, 0xA3, 0xB8);
const TEXT_MUTED: Color32 = Color32::from_rgb(0x64, 0x74, 0x8B);
const ACCENT_CYAN: Color32 = Color32::from_rgb(0x1E, 0xB4, 0xFF);
const ACCENT_RED: Color32 = Color32::from_rgb(0xFF, 0x4B, 0x6E);
const ACCENT_GREEN: Color32 = Color32::from_rgb(0x22, 0xC5, 0x5E);
const ACCENT_AMBER: Color32 = Color32::from_rgb(0xF5, 0x9E, 0x0B);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Setup,
    Decompiler,
    Inspector,
    StringsSymbols,
    Pipeline,
    Native,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CodeTab {
    DecompiledC,
    Disasm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StringsTab {
    Strings,
    Symbols,
}

fn fmt_bytes(n: u64) -> String {
    if n < 1024 {
        format!("{} B", n)
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{:.2} MB", n as f64 / (1024.0 * 1024.0))
    }
}

fn card_frame() -> Frame {
    Frame::new()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(Margin::same(18))
        .shadow(egui::epaint::Shadow { offset: [0, 6], blur: 22, spread: 0, color: Color32::from_black_alpha(110) })
}

/// a horizontal colour gradient (Joy-Con blue to red by default)
fn paint_gradient(p: &egui::Painter, r: egui::Rect, a: Color32, b: Color32) {
    use egui::epaint::{Mesh, Vertex, WHITE_UV};
    let mut m = Mesh::default();
    for (pos, c) in [(r.left_top(), a), (r.right_top(), b), (r.right_bottom(), b), (r.left_bottom(), a)] {
        m.vertices.push(Vertex { pos, uv: WHITE_UV, color: c });
    }
    m.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    p.add(egui::Shape::mesh(m));
}

/// text in the bold face
fn bold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text.into()).size(size).family(egui::FontFamily::Name("bold".into()))
}

fn code_frame() -> Frame {
    Frame::new()
        .fill(BG_CODE)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(12))
}

pub struct SwitchStudioApp {
    pub settings: StudioSettings,
    page: Page,

    // Setup / Import state
    scan_result: Option<ExeFSScanResult>,
    selected_bin_idx: Option<usize>,
    project_name_input: String,
    status_toast: Option<(String, bool)>,

    // Active loaded project & Decompiler IDE state
    current_project: Option<LoadedProject>,
    selected_func_idx: Option<usize>,
    func_search: String,
    only_decompiled: bool,
    code_tab: CodeTab,
    cached_c: String,
    cached_asm: String,
    note_draft: String,

    // Strings & Symbols state
    strings_tab: StringsTab,
    str_search: String,

    // Pipeline state
    pipeline_running: bool,
    pipeline_progress: f32,
    pipeline_stage: String,
    pipeline_logs: Vec<String>,
    pipeline_rx: Option<Receiver<PipelineEvent>>,
    cancel_flag: Arc<AtomicBool>,

    // Native build (Switch2Recomp)
    native_game: Option<Result<Game, String>>,
    native_ready: bool,
    native_options: Options,
    /// the background work and the dump it unpacks, if it does
    job: Option<(shell::Doing, Arc<Job>)>,
    job_dump: Option<PathBuf>,

    // the library in the sidebar
    library: Vec<shell::LibGame>,
    lib_sel: Option<PathBuf>,
    lib_scanned: Option<std::time::Instant>,
    lib_filter: String,
    meta: crate::meta::Shared,
    meta_wanted: bool,
    icons: std::collections::HashMap<PathBuf, Option<egui::TextureHandle>>,
    shot_frames: u32,
}

impl SwitchStudioApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        Self::apply_theme(&cc.egui_ctx);
        let settings = StudioSettings::load();
        let mut app = Self {
            settings,
            page: Page::Decompiler,
            scan_result: None,
            selected_bin_idx: None,
            project_name_input: String::new(),
            status_toast: None,
            current_project: None,
            selected_func_idx: None,
            func_search: String::new(),
            only_decompiled: false,
            code_tab: CodeTab::DecompiledC,
            cached_c: String::new(),
            cached_asm: String::new(),
            note_draft: String::new(),
            strings_tab: StringsTab::Strings,
            str_search: String::new(),
            pipeline_running: false,
            pipeline_progress: 0.0,
            pipeline_stage: "Idle — Ready to analyze a Switch 2 game.".to_string(),
            pipeline_logs: Vec::new(),
            pipeline_rx: None,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            native_game: None,
            native_ready: false,
            native_options: Options::default(),
            job: None,
            job_dump: None,
            library: Vec::new(),
            lib_sel: None,
            lib_scanned: None,
            lib_filter: String::new(),
            meta: Default::default(),
            meta_wanted: true,
            icons: Default::default(),
            shot_frames: 0,
        };
        // a game or folder given on the command line ("Open with"): load it straight away
        if let Some(p) = std::env::args().skip(1).find(|a| !a.starts_with("--")) {
            app.import_path(PathBuf::from(p));
        } else {
            app.scan_library(true);
            if let Some(k) = app.library.first().map(|g| g.key()) {
                app.select_game(k);
            }
        }
        // for pictures in tests
        match std::env::var("SWITCH2STUDIO_PAGE").as_deref() {
            Ok("native") => app.page = Page::Native,
            Ok("modules") => app.page = Page::Setup,
            Ok("settings") => app.page = Page::Settings,
            _ => {}
        }
        app
    }

    fn apply_theme(ctx: &egui::Context) {
        // a real bold face for titles, buttons and numbers (egui's own font has no bold): the system's
        // Noto Sans Bold when it is there, otherwise the normal font under the same name
        let mut fonts = egui::FontDefinitions::default();
        let bold_file = ["/usr/share/fonts/noto/NotoSans-Bold.ttf", "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
                         "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", crate::plat::WIN_BOLD]
            .iter()
            .find_map(|p| std::fs::read(p).ok());
        let mut fam: Vec<String> = Vec::new();
        if let Some(data) = bold_file {
            fonts.font_data.insert("bold".into(), std::sync::Arc::new(egui::FontData::from_owned(data)));
            fam.push("bold".into());
        }
        fam.extend(fonts.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default());
        fonts.families.insert(egui::FontFamily::Name("bold".into()), fam);
        // symbols the text fonts lack (① ▾ → 🐧 …), tried last
        for (name, file) in [("sym-dejavu", "/usr/share/fonts/TTF/DejaVuSans.ttf"), ("sym-dejavu2", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
                             ("sym-noto2", "/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf"), ("sym-noto", "/usr/share/fonts/noto/NotoSansSymbols-Regular.ttf"),
                             ("sym-win", crate::plat::WIN_SYMBOLS)] {
            if let Ok(data) = std::fs::read(file) {
                fonts.font_data.insert(name.into(), std::sync::Arc::new(egui::FontData::from_owned(data)));
                for f in [egui::FontFamily::Proportional, egui::FontFamily::Name("bold".into()), egui::FontFamily::Monospace] {
                    fonts.families.entry(f).or_default().push(name.into());
                }
            }
        }
        ctx.set_fonts(fonts);

        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = BG_ROOT;
        visuals.window_fill = BG_CARD;
        visuals.extreme_bg_color = BG_INPUT;
        visuals.faint_bg_color = BG_SIDEBAR;
        visuals.widgets.noninteractive.bg_fill = BG_CARD;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(0x1B, 0x25, 0x38);
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(0x24, 0x31, 0x4A);
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT_CYAN);
        visuals.widgets.active.bg_fill = Color32::from_rgb(0x16, 0x23, 0x38);
        visuals.widgets.active.bg_stroke = Stroke::new(1.5_f32, ACCENT_CYAN);
        visuals.selection.bg_fill = Color32::from_rgb(0x18, 0x30, 0x4E);
        visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT_CYAN);
        for w in [&mut visuals.widgets.inactive, &mut visuals.widgets.hovered, &mut visuals.widgets.active, &mut visuals.widgets.noninteractive] {
            w.corner_radius = CornerRadius::same(10);
        }
        visuals.widgets.hovered.expansion = 1.5;
        visuals.window_corner_radius = CornerRadius::same(16);
        ctx.set_theme(egui::Theme::Dark); // not the system's light mode: the design is dark only
        ctx.set_visuals(visuals);
        ctx.style_mut(|st| {
            use egui::{FontId, TextStyle};
            st.text_styles.insert(TextStyle::Body, FontId::proportional(15.0));
            st.text_styles.insert(TextStyle::Button, FontId::proportional(15.0));
            st.text_styles.insert(TextStyle::Small, FontId::proportional(12.0));
            st.text_styles.insert(TextStyle::Heading, FontId::proportional(26.0));
            st.text_styles.insert(TextStyle::Monospace, FontId::monospace(13.5));
            st.spacing.item_spacing = Vec2::new(10.0, 8.0);
            st.spacing.button_padding = Vec2::new(14.0, 7.0);
            st.spacing.interact_size.y = 30.0;
        });
    }

    fn selected_binary(&self) -> Option<&SwitchBinaryInfo> {
        let scan = self.scan_result.as_ref()?;
        let idx = self.selected_bin_idx?;
        scan.binaries.get(idx)
    }

    fn load_input_path(&mut self, path: PathBuf) {
        let res = scan_exefs_folder(&path);
        {
            let game = Game::new(&path, Path::new(&self.settings.projects_dir));
            self.native_ready = game.as_ref().is_ok_and(|g| g.ready());
            self.native_game = Some(game);
        }
        if !res.binaries.is_empty() {
            self.selected_bin_idx = Some(0);
            let first = &res.binaries[0];
            let base = res
                .npdm
                .as_ref()
                .filter(|n| !n.title_name.is_empty())
                .map(|n| n.title_name.clone())
                .unwrap_or_else(|| {
                    Path::new(&first.path)
                        .parent()
                        .and_then(|p| p.file_name())
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "Switch2".to_string())
                });
            let clean: String = format!("{}_{}", base, first.filename)
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            self.project_name_input = clean;
            self.status_toast = Some((
                format!("Loaded {} Switch 2 executable(s)", res.binaries.len()),
                false,
            ));
        } else {
            self.selected_bin_idx = None;
            let msg = if res.errors.is_empty() {
                "No valid Switch 2 binaries (NSO0/NRO0/ELF) found.".to_string()
            } else {
                res.errors.join("\n")
            };
            self.status_toast = Some((msg, true));
        }
        self.scan_result = Some(res);
    }

    fn start_decompilation(&mut self) {
        let Some(bin) = self.selected_binary().cloned() else {
            return;
        };
        if get_analyze_headless_path(&self.settings.ghidra_dir).is_none() {
            self.status_toast = Some((
                "Ghidra not configured! Set Ghidra Install Directory in Settings.".to_string(),
                true,
            ));
            self.page = Page::Settings;
            return;
        }

        let proj_name: String = self
            .project_name_input
            .trim()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let proj_name = if proj_name.is_empty() {
            "switch_project".to_string()
        } else {
            proj_name
        };

        let proj_dir = PathBuf::from(&self.settings.projects_dir).join(&proj_name);
        let base_addr = u64::from_str_radix(
            self.settings
                .switch_base_address
                .trim()
                .trim_start_matches("0x")
                .trim_start_matches("0X"),
            16,
        )
        .unwrap_or(0x7100000000);

        let cfg = PipelineConfig {
            binary_path: PathBuf::from(&bin.path),
            project_dir: proj_dir,
            project_name: proj_name,
            ghidra_dir: self.settings.ghidra_dir.clone(),
            base_address: base_addr,
            max_functions: self.settings.max_decompile_functions,
            timeout_sec: self.settings.decompile_timeout_sec,
            export_disasm: self.settings.export_disassembly,
            export_recomp_scaffold: self.settings.export_recomp_scaffold,
            java_max_memory: self.settings.java_max_memory.clone(),
        };

        let (tx, rx) = mpsc::channel();
        self.cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel_clone = self.cancel_flag.clone();

        self.pipeline_running = true;
        self.pipeline_progress = 0.05;
        self.pipeline_stage = "Starting Ghidra Headless pipeline...".to_string();
        self.pipeline_logs.clear();
        self.pipeline_rx = Some(rx);
        self.page = Page::Pipeline;

        std::thread::spawn(move || {
            let res = run_ghidra_pipeline(cfg, Some(tx.clone()), cancel_clone);
            let _ = tx.send(PipelineEvent::Finished(res));
        });
    }

    fn poll_pipeline(&mut self, ctx: &egui::Context) {
        if !self.pipeline_running {
            return;
        }
        ctx.request_repaint();
        let mut finished: Option<PipelineResult> = None;

        if let Some(ref rx) = self.pipeline_rx {
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    PipelineEvent::Log(line) => {
                        self.pipeline_logs.push(line);
                        if self.pipeline_logs.len() > 2500 {
                            self.pipeline_logs.drain(0..500);
                        }
                    }
                    PipelineEvent::Stage(text, pct) => {
                        self.pipeline_stage = text;
                        self.pipeline_progress = pct;
                    }
                    PipelineEvent::Finished(res) => {
                        finished = Some(res);
                    }
                }
            }
        }

        if let Some(res) = finished {
            self.pipeline_running = false;
            self.pipeline_rx = None;
            if res.success {
                let npdm = self.scan_result.as_ref().and_then(|s| s.npdm.clone());
                let src_bin = self
                    .selected_binary()
                    .map(|b| b.path.clone())
                    .unwrap_or_default();
                let name = res
                    .project_dir
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Switch2Project".to_string());
                let _ = save_project_manifest(
                    &res.project_dir,
                    &name,
                    &src_bin,
                    res.elf_path
                        .as_deref()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default()
                        .as_str(),
                    res.ghidra_project_file
                        .as_deref()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default()
                        .as_str(),
                    res.binary_info.clone(),
                    npdm,
                );
                self.settings.add_recent_project(&res.project_dir);
                let _ = self.settings.save();
                self.open_project(&res.project_dir);
                self.page = Page::Decompiler;
                self.status_toast = Some(("Decompilation finished successfully!".to_string(), false));
            } else {
                self.pipeline_stage = format!("Failed: {}", res.error_message);
                self.status_toast = Some((res.error_message, true));
            }
        }
    }

    fn open_project(&mut self, dir: &Path) {
        let proj = load_project(dir);
        self.selected_func_idx = None;
        self.cached_c.clear();
        self.cached_asm.clear();
        self.note_draft.clear();
        let has_funcs = !proj.functions.is_empty();
        self.current_project = Some(proj);
        if has_funcs {
            self.select_function(0);
        }
    }

    fn select_function(&mut self, idx: usize) {
        if let Some(ref proj) = self.current_project {
            if let Some(f) = proj.functions.get(idx) {
                self.selected_func_idx = Some(idx);
                self.cached_c = proj.read_decompiled_c(f);
                self.cached_asm = proj.read_disasm(f);
                self.note_draft = proj.notes.get(&f.address).cloned().unwrap_or_default();
            }
        }
    }

    fn render_setup_page(&mut self, ui: &mut egui::Ui) {
        // Two-column bottom: Detected Modules + Recent Projects
        ui.columns(2, |cols| {
            // Left: Detected Switch Executables
            card_frame().show(&mut cols[0], |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Detected Switch 2 Executables").size(15.0).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let badge = if let Some(ref scan) = self.scan_result {
                            if let Some(ref npdm) = scan.npdm {
                                format!("{} [{}]", npdm.title_name, npdm.title_id)
                            } else {
                                format!("{} binary(ies)", scan.binaries.len())
                            }
                        } else {
                            "No binary loaded".to_string()
                        };
                        ui.label(RichText::new(badge).size(11.5).strong().color(ACCENT_CYAN));
                    });
                });
                ui.add_space(8.0);

                let mut newly_selected = None;
                ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    if let Some(ref scan) = self.scan_result {
                        for (idx, b) in scan.binaries.iter().enumerate() {
                            let selected = self.selected_bin_idx == Some(idx);
                            let label = format!(
                                "{}  |  {} ({})  |  {}  |  BuildID: {}",
                                b.filename,
                                b.format_type,
                                b.arch,
                                fmt_bytes(b.file_size),
                                if b.build_id.is_empty() {
                                    "—"
                                } else {
                                    &b.build_id[..b.build_id.len().min(16)]
                                }
                            );
                            if ui.selectable_label(selected, label).clicked() {
                                newly_selected = Some(idx);
                            }
                        }
                    } else {
                        ui.label(
                            RichText::new("Select or drop an ExeFS folder to list modules.")
                                .color(TEXT_MUTED),
                        );
                    }
                });
                if let Some(idx) = newly_selected {
                    self.selected_bin_idx = Some(idx);
                }

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Project:").color(TEXT_SECONDARY));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.project_name_input)
                            .hint_text("e.g. LinksAwakening_main")
                            .desired_width(190.0),
                    );
                    let enabled = self.selected_binary().is_some() && !self.pipeline_running;
                    let cta = egui::Button::new(
                        RichText::new("Analyze & Decompile")
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(if enabled { ACCENT_RED } else { Color32::from_rgb(0x27, 0x32, 0x44) })
                    .corner_radius(CornerRadius::same(9))
                    .min_size(Vec2::new(160.0, 34.0));
                    if ui.add_enabled(enabled, cta).clicked() {
                        self.start_decompilation();
                    }
                });
            });

            // Right: Recent Projects
            card_frame().show(&mut cols[1], |ui| {
                ui.label(RichText::new("Recent Projects").size(15.0).strong());
                ui.add_space(8.0);
                let mut to_open: Option<PathBuf> = None;
                ScrollArea::vertical().max_height(265.0).show(ui, |ui| {
                    let recents = self.settings.recent_projects.clone();
                    let mut any = false;
                    for p_str in recents {
                        let p = PathBuf::from(&p_str);
                        if p.join("project.json").is_file() {
                            any = true;
                            let name = p
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| p_str.clone());
                            if ui
                                .button(
                                    RichText::new(format!("📁  {}\n     {}", name, p_str))
                                        .size(12.0),
                                )
                                .clicked()
                            {
                                to_open = Some(p);
                            }
                            ui.add_space(4.0);
                        }
                    }
                    if !any {
                        ui.label(
                            RichText::new("Decompiled projects will appear here for quick access.")
                                .color(TEXT_MUTED),
                        );
                    }
                });
                if let Some(p) = to_open {
                    self.open_project(&p);
                    self.page = Page::Decompiler;
                }
            });
        });
    }

    fn render_decompiler_page(&mut self, ui: &mut egui::Ui) {
        let avail = ui.available_size();
        ui.horizontal_top(|ui| {
            // Left: Function list
            ui.allocate_ui_with_layout(
                Vec2::new(265.0, avail.y - 8.0),
                Layout::top_down(Align::Min),
                |ui| {
                    card_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                        ui.label(RichText::new("Functions").size(14.0).strong());
                        ui.add_space(6.0);
                        ui.add(
                            egui::TextEdit::singleline(&mut self.func_search)
                                .hint_text("Filter name or 0x addr...")
                                .desired_width(ui.available_width()),
                        );
                        ui.checkbox(&mut self.only_decompiled, "Decompiled only");
                        ui.add_space(4.0);

                        let mut clicked_idx = None;
                        let q = self.func_search.trim().to_lowercase();
                        ScrollArea::vertical()
                            .id_salt("func_list_scroll")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                if let Some(ref proj) = self.current_project {
                                    let mut shown = 0usize;
                                    for (idx, f) in proj.functions.iter().enumerate() {
                                        if self.only_decompiled && !f.decompiled {
                                            continue;
                                        }
                                        if !q.is_empty()
                                            && !f.name.to_lowercase().contains(&q)
                                            && !f.address.to_lowercase().contains(&q)
                                        {
                                            continue;
                                        }
                                        let selected = self.selected_func_idx == Some(idx);
                                        let dot = if f.decompiled { "•" } else { "○" };
                                        let label = format!("{} {} [{}]", dot, f.name, f.address);
                                        if ui.selectable_label(selected, label).clicked() {
                                            clicked_idx = Some(idx);
                                        }
                                        shown += 1;
                                        if shown >= 3000 {
                                            break;
                                        }
                                    }
                                } else {
                                    ui.label(
                                        RichText::new("No project loaded yet.").color(TEXT_MUTED),
                                    );
                                }
                            });
                        if let Some(i) = clicked_idx {
                            self.select_function(i);
                        }
                    });
                },
            );

            ui.add_space(8.0);

            // Center: Syntax-Highlighted C & AArch64 Disassembly
            let center_w = (avail.x - 265.0 - 250.0 - 24.0).max(320.0);
            ui.allocate_ui_with_layout(
                Vec2::new(center_w, avail.y - 8.0),
                Layout::top_down(Align::Min),
                |ui| {
                    card_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let header_txt = self
                                .current_project
                                .as_ref()
                                .and_then(|p| self.selected_func_idx.and_then(|i| p.functions.get(i)))
                                .map(|f| format!("{}  @  {}", f.name, f.address))
                                .unwrap_or_else(|| "Select a function to inspect".to_string());
                            ui.label(RichText::new(header_txt).size(14.0).strong().color(ACCENT_CYAN));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.button("Open Folder").clicked() {
                                    if let Some(ref p) = self.current_project {
                                        crate::plat::open(&p.project_dir);
                                    }
                                }
                                if ui.button("Save .c").clicked() {
                                    if let Some(file) = rfd::FileDialog::new()
                                        .set_file_name("function.c")
                                        .save_file()
                                    {
                                        if std::fs::write(&file, &self.cached_c).is_ok() {
                                            self.status_toast = Some((
                                                format!("Saved {}", file.display()),
                                                false,
                                            ));
                                        }
                                    }
                                }
                                if ui.button("Copy C").clicked() {
                                    ui.ctx().copy_text(self.cached_c.clone());
                                    self.status_toast =
                                        Some(("Copied decompiled C to clipboard".to_string(), false));
                                }
                            });
                        });

                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.selectable_value(
                                &mut self.code_tab,
                                CodeTab::DecompiledC,
                                "Decompiled C (Ghidra)",
                            );
                            ui.selectable_value(
                                &mut self.code_tab,
                                CodeTab::Disasm,
                                "AArch64 Disassembly",
                            );
                        });
                        ui.add_space(6.0);

                        code_frame().show(ui, |ui| {
                            ScrollArea::both()
                                .id_salt("code_viewer_scroll")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    let job = match self.code_tab {
                                        CodeTab::DecompiledC => highlight_c_code(&self.cached_c),
                                        CodeTab::Disasm => highlight_aarch64(&self.cached_asm),
                                    };
                                    ui.add(egui::Label::new(job).selectable(true));
                                });
                        });
                    });
                },
            );

            ui.add_space(8.0);

            // Right: Function Details & Notes
            ui.allocate_ui_with_layout(
                Vec2::new(240.0, avail.y - 8.0),
                Layout::top_down(Align::Min),
                |ui| {
                    card_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                        ui.label(RichText::new("Function Details").size(14.0).strong());
                        ui.add_space(6.0);
                        if let Some(f) = self
                            .current_project
                            .as_ref()
                            .and_then(|p| self.selected_func_idx.and_then(|i| p.functions.get(i)))
                        {
                            ui.label(RichText::new(format!("Address: {}", f.address)).size(12.0).color(TEXT_SECONDARY));
                            ui.label(RichText::new(format!("Size: {} bytes", f.size)).size(12.0).color(TEXT_SECONDARY));
                            ui.label(RichText::new(format!("Calling Conv: {}", f.calling_convention)).size(12.0).color(TEXT_SECONDARY));
                            ui.label(RichText::new(format!("Callers: {}  |  Callees: {}", f.callers, f.callees)).size(12.0).color(TEXT_SECONDARY));
                            ui.add_space(4.0);
                            ui.label(RichText::new(&f.signature).font(FontId::monospace(11.0)).color(ACCENT_CYAN));
                        } else {
                            ui.label(RichText::new("No function selected.").color(TEXT_MUTED));
                        }

                        ui.add_space(12.0);
                        ui.label(RichText::new("Reverse Engineering Notes").size(13.5).strong());
                        ui.add_space(4.0);
                        ui.add(
                            egui::TextEdit::multiline(&mut self.note_draft)
                                .desired_rows(10)
                                .desired_width(ui.available_width())
                                .hint_text("Write notes for this function..."),
                        );
                        ui.add_space(8.0);
                        let save_btn = egui::Button::new(RichText::new("Save Note").strong().color(Color32::WHITE))
                            .fill(Color32::from_rgb(0x02, 0x84, 0xC7))
                            .corner_radius(CornerRadius::same(8))
                            .min_size(Vec2::new(ui.available_width(), 32.0));
                        if ui.add(save_btn).clicked() {
                            if let (Some(ref mut proj), Some(idx)) =
                                (&mut self.current_project, self.selected_func_idx)
                            {
                                if let Some(f) = proj.functions.get(idx) {
                                    let addr = f.address.clone();
                                    let name = f.name.clone();
                                    proj.notes.insert(addr, self.note_draft.clone());
                                    if proj.save_notes().is_ok() {
                                        self.status_toast =
                                            Some((format!("Saved note for {}", name), false));
                                    }
                                }
                            }
                        }
                    });
                },
            );
        });
    }

    fn render_inspector_page(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Switch 2 Binary & ExeFS Inspector").size(20.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let enabled = self.selected_binary().is_some();
                let btn = egui::Button::new(
                    RichText::new("Convert Selected NSO/NRO → AArch64 ELF64")
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(if enabled {
                    Color32::from_rgb(0x02, 0x84, 0xC7)
                } else {
                    Color32::from_rgb(0x27, 0x32, 0x44)
                })
                .corner_radius(CornerRadius::same(8));
                if ui.add_enabled(enabled, btn).clicked() {
                    if let Some(bin) = self.selected_binary().cloned() {
                        if let Some(out) = rfd::FileDialog::new()
                            .set_file_name(format!("{}.elf", bin.filename))
                            .save_file()
                        {
                            let base = u64::from_str_radix(
                                self.settings
                                    .switch_base_address
                                    .trim()
                                    .trim_start_matches("0x")
                                    .trim_start_matches("0X"),
                                16,
                            )
                            .unwrap_or(0x7100000000);
                            match convert_to_elf64(Path::new(&bin.path), &out, base) {
                                Ok((p, _)) => {
                                    self.status_toast = Some((
                                        format!("Exported AArch64 ELF64 to {}", p.display()),
                                        false,
                                    ));
                                }
                                Err(e) => self.status_toast = Some((e, true)),
                            }
                        }
                    }
                }
            });
        });

        ui.add_space(10.0);

        if let Some(bin) = self.selected_binary().cloned() {
            card_frame().show(ui, |ui| {
                ui.label(
                    RichText::new(format!(
                        "Binary: {}  ({} / {})   |   Build ID: {}   |   BSS: {}",
                        bin.path,
                        bin.format_type,
                        bin.arch,
                        if bin.build_id.is_empty() { "N/A" } else { &bin.build_id },
                        fmt_bytes(bin.bss_size as u64)
                    ))
                    .color(TEXT_SECONDARY),
                );
                if let Some(ref npdm) = self.scan_result.as_ref().and_then(|s| s.npdm.as_ref()) {
                    ui.label(
                        RichText::new(format!(
                            "NPDM Title: {}   |   Title ID: {}   |   {}",
                            npdm.title_name,
                            npdm.title_id,
                            if npdm.is_64bit { "64-bit" } else { "32-bit" }
                        ))
                        .color(ACCENT_CYAN),
                    );
                }

                ui.add_space(12.0);
                egui::Grid::new("segment_grid")
                    .striped(true)
                    .spacing([24.0, 8.0])
                    .show(ui, |ui| {
                        for h in ["Segment", "File Offset", "Memory Offset", "Compressed", "Decompressed", "Flags"] {
                            ui.label(RichText::new(h).strong().color(ACCENT_CYAN));
                        }
                        ui.end_row();

                        for s in &bin.segments {
                            ui.label(&s.name);
                            ui.label(format!("0x{:X}", s.file_offset));
                            ui.label(format!("0x{:X}", s.memory_offset));
                            ui.label(fmt_bytes(s.compressed_size as u64));
                            ui.label(fmt_bytes(s.decompressed_size as u64));
                            let mut f_txt = if s.is_compressed { "LZ4" } else { "Raw" }.to_string();
                            if s.has_hash {
                                f_txt.push_str(" + SHA256");
                            }
                            ui.label(f_txt);
                            ui.end_row();
                        }
                    });
            });
        } else {
            card_frame().show(ui, |ui| {
                ui.label(
                    RichText::new("Load a Switch 2 game, ExeFS folder or NSO/NRO/ELF file in Setup & Import to inspect its segments.")
                        .color(TEXT_MUTED),
                );
            });
        }
    }

    fn render_strings_page(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Strings & Symbols Explorer").size(20.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.str_search)
                        .hint_text("Search strings or symbols...")
                        .desired_width(280.0),
                );
            });
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.strings_tab, StringsTab::Strings, "Defined Strings");
            ui.selectable_value(&mut self.strings_tab, StringsTab::Symbols, "Symbols");
        });
        ui.add_space(8.0);

        let q = self.str_search.trim().to_lowercase();
        card_frame().show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("strings_symbols_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if let Some(ref proj) = self.current_project {
                        match self.strings_tab {
                            StringsTab::Strings => {
                                egui::Grid::new("str_grid").striped(true).spacing([16.0, 6.0]).show(ui, |ui| {
                                    ui.label(RichText::new("Address").strong().color(ACCENT_CYAN));
                                    ui.label(RichText::new("Len").strong().color(ACCENT_CYAN));
                                    ui.label(RichText::new("Value").strong().color(ACCENT_CYAN));
                                    ui.end_row();
                                    let mut shown = 0;
                                    for s in &proj.strings {
                                        if !q.is_empty()
                                            && !s.value.to_lowercase().contains(&q)
                                            && !s.address.to_lowercase().contains(&q)
                                        {
                                            continue;
                                        }
                                        ui.label(RichText::new(&s.address).monospace().color(TEXT_MUTED));
                                        ui.label(s.length.to_string());
                                        ui.label(RichText::new(&s.value).monospace());
                                        ui.end_row();
                                        shown += 1;
                                        if shown >= 1500 {
                                            break;
                                        }
                                    }
                                });
                            }
                            StringsTab::Symbols => {
                                egui::Grid::new("sym_grid").striped(true).spacing([16.0, 6.0]).show(ui, |ui| {
                                    ui.label(RichText::new("Address").strong().color(ACCENT_CYAN));
                                    ui.label(RichText::new("Name").strong().color(ACCENT_CYAN));
                                    ui.label(RichText::new("Type").strong().color(ACCENT_CYAN));
                                    ui.label(RichText::new("Source").strong().color(ACCENT_CYAN));
                                    ui.end_row();
                                    let mut shown = 0;
                                    for sym in &proj.symbols {
                                        if !q.is_empty()
                                            && !sym.name.to_lowercase().contains(&q)
                                            && !sym.address.to_lowercase().contains(&q)
                                        {
                                            continue;
                                        }
                                        ui.label(RichText::new(&sym.address).monospace().color(TEXT_MUTED));
                                        ui.label(RichText::new(&sym.name).monospace());
                                        ui.label(&sym.sym_type);
                                        ui.label(&sym.source);
                                        ui.end_row();
                                        shown += 1;
                                        if shown >= 1500 {
                                            break;
                                        }
                                    }
                                });
                            }
                        }
                    } else {
                        ui.label(RichText::new("Open or decompile a project to browse strings and symbols.").color(TEXT_MUTED));
                    }
                });
        });
    }

    fn render_pipeline_page(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Ghidra Headless Pipeline & Console").size(20.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(self.pipeline_running, egui::Button::new("Cancel Run"))
                    .clicked()
                {
                    self.cancel_flag.store(true, Ordering::Relaxed);
                    self.pipeline_stage = "Cancelling Ghidra Headless...".to_string();
                }
            });
        });
        ui.add_space(6.0);
        ui.label(RichText::new(&self.pipeline_stage).color(TEXT_SECONDARY));
        ui.add_space(6.0);
        ui.add(
            egui::ProgressBar::new(self.pipeline_progress)
                .show_percentage()
                .animate(self.pipeline_running),
        );
        ui.add_space(10.0);

        code_frame().show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("pipeline_log_scroll")
                .stick_to_bottom(true)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if self.pipeline_logs.is_empty() {
                        ui.label(
                            RichText::new("Ghidra analyzeHeadless output will stream here in real time...")
                                .monospace()
                                .color(TEXT_MUTED),
                        );
                    } else {
                        for line in &self.pipeline_logs {
                            ui.label(
                                RichText::new(line)
                                    .font(FontId::monospace(11.5))
                                    .color(Color32::from_rgb(0xCB, 0xD5, 0xE1)),
                            );
                        }
                    }
                });
        });
    }

    /// For tests. SWITCH2STUDIO_SHOT=<file.ppm>: a picture of the window, then quit.
    /// SWITCH2STUDIO_PRESS="play|decompile|import <dump>" first presses that button (a quick build; what follows "play"
    /// are game options) and waits for the end of the work, saying what the window says
    fn shot(&mut self, ctx: &egui::Context) {
        let Ok(out) = std::env::var("SWITCH2STUDIO_SHOT") else { return };
        ctx.request_repaint();
        if self.busy() {
            return;
        }
        self.shot_frames += 1;
        if self.shot_frames == 60 {
            if let Ok(press) = std::env::var("SWITCH2STUDIO_PRESS") {
                let (what, rest) = press.split_once(' ').unwrap_or((&press, ""));
                match what {
                    "play" => {
                        self.native_options.quick = true;
                        self.native_options.extra = rest.split_whitespace().map(str::to_owned).collect();
                        self.start_native(true, true);
                    }
                    "decompile" => self.decompile_selected(),
                    _ => self.import_path(PathBuf::from(rest)),
                }
            }
        }
        if self.shot_frames == 120 {
            if let Some((m, _)) = &self.status_toast {
                println!("{m}");
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
        }
        let img = ctx.input(|i| i.events.iter().find_map(|e| if let egui::Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None }));
        if let Some(img) = img {
            let mut b = format!("P6\n{} {}\n255\n", img.size[0], img.size[1]).into_bytes();
            b.extend(img.pixels.iter().flat_map(|p| [p.r(), p.g(), p.b()]));
            let _ = std::fs::write(out, b);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn render_native_page(&mut self, ui: &mut egui::Ui) {
        let busy = self.busy();
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add_enabled_ui(!busy, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Renderer:");
                    egui::ComboBox::from_id_salt("native_renderer").width(170.0).selected_text(self.native_options.renderer.label()).show_ui(ui, |ui| {
                        for r in Renderer::ALL {
                            ui.selectable_value(&mut self.native_options.renderer, r, r.label());
                        }
                    });
                    ui.checkbox(&mut self.native_options.fullscreen, "Full screen");
                    ui.checkbox(&mut self.native_options.quick, "Quick build").on_hover_text("Compiles much sooner, but the game runs slower");
                });
            });
            let tool = native::tool_status().unwrap_or_else(|e| e);
            let data = match &self.native_game {
                Some(Ok(g)) => format!("Game data: {}", g.data_source()),
                Some(Err(e)) => e.clone(),
                None => "The game's code and data are read from its dump when it is built".into(),
            };
            ui.label(RichText::new(data).size(12.5).color(TEXT_SECONDARY));
            ui.label(RichText::new(format!("{tool}  ·  SwitchRecomp by MZ Labs (AGPL v3)")).size(12.5).color(TEXT_MUTED));
        });
        ui.add_space(12.0);
        if let Some(Ok(g)) = &self.native_game {
            let newest = ["build.log", "play.log"]
                .iter()
                .map(|n| g.out.join(n))
                .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
                .max();
            if let Some((_, p)) = newest {
                code_frame().show(ui, |ui| {
                    ScrollArea::vertical().id_salt("native_log").stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                        ui.label(RichText::new(native::tail(&p, 60)).font(FontId::monospace(11.5)).color(Color32::from_rgb(0xCB, 0xD5, 0xE1)));
                    });
                });
            }
        }
    }

    fn render_settings_page(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Studio & Ghidra Settings").size(20.0).strong());
        ui.add_space(12.0);

        card_frame().show(ui, |ui| {
            egui::Grid::new("settings_grid")
                .num_columns(2)
                .spacing([20.0, 12.0])
                .show(ui, |ui| {
                    ui.label("Ghidra Install Directory:");
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.settings.ghidra_dir).desired_width(360.0));
                        if ui.button("Browse...").clicked() {
                            if let Some(d) = rfd::FileDialog::new().pick_folder() {
                                self.settings.ghidra_dir = d.to_string_lossy().into_owned();
                            }
                        }
                        if ui.button("Auto-Detect").clicked() {
                            let found = detect_ghidra_installations();
                            if let Some(first) = found.into_iter().next() {
                                self.settings.ghidra_dir = first.clone();
                                self.status_toast = Some((format!("Detected Ghidra at {}", first), false));
                            } else {
                                self.status_toast = Some(("Could not auto-detect Ghidra.".to_string(), true));
                            }
                        }
                    });
                    ui.end_row();

                    ui.label("Projects Workspace Folder:");
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.settings.projects_dir).desired_width(360.0));
                        if ui.button("Browse...").clicked() {
                            if let Some(d) = rfd::FileDialog::new().pick_folder() {
                                self.settings.projects_dir = d.to_string_lossy().into_owned();
                            }
                        }
                    });
                    ui.end_row();

                    ui.label("Switch 2 Keys (prod.keys):");
                    ui.horizontal(|ui| {
                        let found = crate::nx_container::find_keys(&self.settings.keys_path);
                        let hint = found
                            .as_ref()
                            .map(|p| format!("auto: {}", p.display()))
                            .unwrap_or_else(|| "not found: needed for .xci / .nsp".to_string());
                        ui.add(
                            egui::TextEdit::singleline(&mut self.settings.keys_path)
                                .hint_text(hint)
                                .desired_width(360.0),
                        );
                        if ui.button("Browse...").clicked() {
                            if let Some(f) = rfd::FileDialog::new()
                                .set_title("Select prod.keys")
                                .add_filter("Keys", &["keys", "txt"])
                                .pick_file()
                            {
                                self.settings.keys_path = f.to_string_lossy().into_owned();
                            }
                        }
                    });
                    ui.end_row();

                    ui.label("Games Folder (.xci / .nsp):");
                    ui.horizontal(|ui| {
                        let hint = StudioSettings::default().games_folder().display().to_string();
                        ui.add(egui::TextEdit::singleline(&mut self.settings.games_dir).hint_text(hint).desired_width(360.0));
                        if ui.button("Browse...").clicked() {
                            if let Some(d) = rfd::FileDialog::new().pick_folder() {
                                self.settings.games_dir = d.to_string_lossy().into_owned();
                            }
                        }
                    });
                    ui.end_row();

                    ui.label("Max Functions to Decompile (0 = All):");
                    ui.add(egui::DragValue::new(&mut self.settings.max_decompile_functions).range(0..=100000));
                    ui.end_row();

                    ui.label("Decompiler Timeout per Function (sec):");
                    ui.add(egui::DragValue::new(&mut self.settings.decompile_timeout_sec).range(5..=300));
                    ui.end_row();

                    ui.label("Ghidra Java Max Heap (MAXMEM):");
                    egui::ComboBox::from_id_salt("java_mem_combo")
                        .selected_text(&self.settings.java_max_memory)
                        .show_ui(ui, |ui| {
                            for opt in ["2G", "4G", "8G", "12G", "16G"] {
                                ui.selectable_value(&mut self.settings.java_max_memory, opt.to_string(), opt);
                            }
                        });
                    ui.end_row();

                    ui.label("Virtual Base Address:");
                    ui.add(egui::TextEdit::singleline(&mut self.settings.switch_base_address).desired_width(180.0));
                    ui.end_row();

                    ui.label("");
                    ui.checkbox(&mut self.settings.export_disassembly, "Export AArch64 disassembly alongside C code");
                    ui.end_row();

                    ui.label("");
                    ui.checkbox(&mut self.settings.export_recomp_scaffold, "Generate CMake / C recompilation starter scaffold");
                    ui.end_row();
                });

            ui.add_space(16.0);
            let save = egui::Button::new(RichText::new("Save Settings").strong().color(Color32::WHITE))
                .fill(ACCENT_RED)
                .corner_radius(CornerRadius::same(9))
                .min_size(Vec2::new(140.0, 36.0));
            if ui.add(save).clicked() {
                match self.settings.save() {
                    Ok(()) => {
                        self.lib_scanned = None;
                        self.status_toast = Some(("Settings saved.".to_string(), false))
                    }
                    Err(e) => self.status_toast = Some((format!("Save failed: {}", e), true)),
                }
            }
        });
    }
}

impl eframe::App for SwitchStudioApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_pipeline(ctx);
        self.poll_job(ctx);
        self.shot(ctx);

        // Native Drag-and-Drop anywhere on the window
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if let Some(first) = dropped.into_iter().next() {
            self.import_path(first);
        }

        self.render_library_sidebar(ctx);

        // Optional status toast bar at bottom
        if let Some((msg, is_err)) = self.status_toast.clone() {
            egui::TopBottomPanel::bottom("toast_bar")
                .frame(
                    Frame::new()
                        .fill(if is_err {
                            Color32::from_rgb(0x38, 0x14, 0x22)
                        } else {
                            Color32::from_rgb(0x10, 0x26, 0x1E)
                        })
                        .inner_margin(Margin::symmetric(16, 7)),
                )
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(&msg)
                                .strong()
                                .color(if is_err { ACCENT_RED } else { ACCENT_GREEN }),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("×").clicked() {
                                self.status_toast = None;
                            }
                        });
                    });
                });
        }

        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG_ROOT).inner_margin(Margin::same(22)))
            .show(ctx, |ui| {
                if self.page != Page::Settings {
                    self.render_game_card(ui);
                    ui.add_space(14.0);
                    self.render_tabs(ui);
                }
                match self.page {
                Page::Setup => self.render_setup_page(ui),
                Page::Decompiler => self.render_decompiler_page(ui),
                Page::Inspector => self.render_inspector_page(ui),
                Page::StringsSymbols => self.render_strings_page(ui),
                Page::Pipeline => self.render_pipeline_page(ui),
                Page::Native => self.render_native_page(ui),
                Page::Settings => self.render_settings_page(ui),
                }
            });
    }
}
