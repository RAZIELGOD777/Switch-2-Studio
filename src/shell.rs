//! The window's layout, after Dreamcast Studio: a game library in the sidebar, a card for the selected game (its
//! steps and every action as buttons), and the studio's pages as tabs under it.

use super::*;
use std::fs;

/// One game in the library: a dump, its extracted ExeFS, or both
#[derive(Clone)]
pub(super) struct LibGame {
    pub name: String,
    pub dump: Option<PathBuf>,
    pub extracted: Option<PathBuf>,
}

impl LibGame {
    pub fn key(&self) -> PathBuf {
        self.dump.clone().or_else(|| self.extracted.clone()).unwrap_or_default()
    }
    /// the title ID at the end of the extracted folder's name
    pub fn title_id(&self) -> Option<String> {
        let n = self.extracted.as_ref()?.file_name()?.to_string_lossy().into_owned();
        split_id(&n).1.map(str::to_owned)
    }
}

/// a background job of this window
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Doing {
    /// unpacking a dump's code; then maybe Ghidra
    Import { decompile: bool },
    Native,
}

/// "Name_0400123412341234" -> the name and the title ID
fn split_id(folder: &str) -> (&str, Option<&str>) {
    match folder.rsplit_once('_') {
        Some((n, id)) if id.len() == 16 && id.bytes().all(|c| c.is_ascii_hexdigit()) => (n, Some(id)),
        _ => (folder, None),
    }
}

/// the name extract_exefs gives a dump's folder, without the title ID
fn clean_stem(dump: &Path) -> String {
    let stem = dump.file_stem().and_then(|s| s.to_str()).unwrap_or("game");
    let c: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    c.trim_matches('_').to_string()
}

fn pretty(name: &str) -> String {
    let n = name.replace('_', " ");
    let n = n.split(" (").next().unwrap_or(&n).trim();
    n.split("  ").next().unwrap_or(n).trim().to_string()
}

/// The library from the dumps and the extracted folders. A folder belongs to the dump it was made from (dump.path), or
/// to the one with its name
fn make_library(dumps: Vec<PathBuf>, extracted: Vec<PathBuf>) -> Vec<LibGame> {
    let mut lib: Vec<LibGame> = dumps
        .into_iter()
        .map(|d| LibGame { name: pretty(&d.file_stem().unwrap_or_default().to_string_lossy()), dump: Some(d), extracted: None })
        .collect();
    for e in extracted {
        let folder = e.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let stem = split_id(&folder).0;
        let from = fs::read_to_string(e.join("dump.path")).ok().map(PathBuf::from).filter(|p| p.is_file());
        let own = lib.iter_mut().find(|g| match (&from, &g.dump) {
            (_, None) => false,
            (Some(f), Some(d)) => d == f || d.canonicalize().is_ok_and(|d| d == *f),
            (None, Some(d)) => clean_stem(d) == stem,
        });
        match own {
            Some(g) if g.extracted.is_none() => g.extracted = Some(e),
            _ => lib.push(LibGame { name: pretty(stem), dump: from, extracted: Some(e) }),
        }
    }
    lib.sort_by_key(|g| g.name.to_lowercase());
    lib
}

fn chip(ui: &mut egui::Ui, num: &str, label: &str, on: bool, running: bool) {
    let (fill, stroke, col) = if running {
        (ACCENT_AMBER.gamma_multiply(0.16), ACCENT_AMBER, ACCENT_AMBER)
    } else if on {
        (ACCENT_GREEN.gamma_multiply(0.14), ACCENT_GREEN.gamma_multiply(0.8), Color32::from_rgb(0x86, 0xEF, 0xAC))
    } else {
        (Color32::TRANSPARENT, BORDER, TEXT_MUTED)
    };
    Frame::new().fill(fill).stroke(Stroke::new(1.0_f32, stroke)).corner_radius(CornerRadius::same(14)).inner_margin(Margin::symmetric(10, 4)).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.horizontal(|ui| {
            ui.label(bold(num, 13.0).color(col));
            ui.label(bold(label, 13.0).color(col));
        });
    });
}

fn action(text: &str, fill: Color32) -> egui::Button<'static> {
    egui::Button::new(bold(text, 14.5).color(Color32::WHITE))
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, fill.gamma_multiply(1.3)))
        .corner_radius(CornerRadius::same(12))
        .min_size(Vec2::new(0.0, 40.0))
}

fn outline(text: &str, tint: Color32) -> egui::Button<'static> {
    egui::Button::new(bold(text, 13.5).color(TEXT_PRIMARY))
        .fill(tint.gamma_multiply(0.10))
        .stroke(Stroke::new(1.0_f32, tint.gamma_multiply(0.7)))
        .corner_radius(CornerRadius::same(12))
        .min_size(Vec2::new(0.0, 36.0))
}

/// a rounded bar from blue to red
fn joycon_bar(p: &egui::Painter, r: egui::Rect, part: f32) {
    let (a, b) = (ACCENT_CYAN.gamma_multiply(part), ACCENT_RED.gamma_multiply(part));
    p.rect_filled(egui::Rect::from_min_max(r.left_top(), egui::pos2(r.left() + 12.0, r.bottom())), CornerRadius { nw: 12, sw: 12, ne: 0, se: 0 }, a);
    paint_gradient(p, r.shrink2(Vec2::new(12.0, 0.0)), a, b);
    p.rect_filled(egui::Rect::from_min_max(egui::pos2(r.right() - 12.0, r.top()), r.right_bottom()), CornerRadius { nw: 0, sw: 0, ne: 12, se: 12 }, b);
}

impl SwitchStudioApp {
    /// dumps in the games folder and games already extracted, re-read every 10 s
    pub(super) fn scan_library(&mut self, force: bool) {
        if !force && self.lib_scanned.is_some_and(|t| t.elapsed().as_secs() < 10) {
            return;
        }
        self.lib_scanned = Some(std::time::Instant::now());
        let list = |dir: PathBuf| -> Vec<PathBuf> {
            let mut v: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
            v.sort();
            v
        };
        let dumps = list(self.settings.games_folder()).into_iter().filter(|p| p.is_file() && crate::nx_container::is_container(p)).collect();
        let extracted = list(self.extract_root()).into_iter().filter(|p| p.join("exefs/main").is_file()).collect();
        self.library = make_library(dumps, extracted);
        self.meta_wanted = true;
    }

    fn extract_root(&self) -> PathBuf {
        PathBuf::from(&self.settings.projects_dir).join("_extracted")
    }

    fn lib_game(&self) -> Option<&LibGame> {
        let k = self.lib_sel.as_ref()?;
        self.library.iter().find(|g| &g.key() == k)
    }

    /// the newest Ghidra project made from this game's ExeFS
    fn find_project(&self, ex: &Path) -> Option<PathBuf> {
        fs::read_dir(&self.settings.projects_dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                let src = || -> Option<PathBuf> {
                    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(p.join("project.json")).ok()?).ok()?;
                    Some(PathBuf::from(v["source_binary"].as_str()?))
                };
                src().is_some_and(|s| s.starts_with(ex))
            })
            .max_by_key(|p| p.join("project.json").metadata().and_then(|m| m.modified()).ok())
    }

    pub(super) fn select_game(&mut self, key: PathBuf) {
        self.lib_sel = Some(key);
        let Some(g) = self.lib_game().cloned() else { return };
        self.current_project = None;
        self.scan_result = None;
        self.selected_bin_idx = None;
        self.native_game = None;
        self.native_ready = false;
        if let Some(ex) = &g.extracted {
            self.load_input_path(ex.clone());
            // the modules are on the card: only an error is worth a notice
            if self.status_toast.as_ref().is_some_and(|t| !t.1) {
                self.status_toast = None;
            }
            self.project_name_input = format!("Ghidra_{}", ex.file_name().unwrap_or_default().to_string_lossy());
            if let Some(p) = self.find_project(ex) {
                self.open_project(&p);
            }
        }
        if self.page == Page::Settings {
            self.page = Page::Decompiler;
        }
    }

    pub(super) fn busy(&self) -> bool {
        self.pipeline_running || self.job.is_some()
    }

    /// a dump, folder or program from the Import buttons, the command line or dropped on the window
    pub(super) fn import_path(&mut self, path: PathBuf) {
        if self.busy() {
            self.status_toast = Some(("Wait until the running work is done, or stop it.".into(), true));
            return;
        }
        if path.is_file() && crate::nx_container::is_container(&path) {
            self.unpack(path, false);
            return;
        }
        let full = path.canonicalize().unwrap_or(path.clone());
        self.scan_library(true);
        let known = self.library.iter().find(|g| g.extracted.as_ref().is_some_and(|e| full.is_dir() && full.starts_with(e.canonicalize().unwrap_or(e.clone()))));
        if let Some(k) = known.map(|g| g.key()) {
            self.select_game(k);
        } else {
            // a folder or a program from elsewhere: not in the library, its modules are on the Modules tab
            self.lib_sel = None;
            self.current_project = None;
            self.load_input_path(path);
            self.page = Page::Setup;
        }
    }

    /// decrypt a dump's code in the background; poll_job goes on from there
    fn unpack(&mut self, dump: PathBuf, decompile: bool) {
        let (keys, out) = (self.settings.keys_path.clone(), self.extract_root());
        self.status_toast = None;
        self.job_dump = Some(dump.clone());
        self.job = Some((Doing::Import { decompile }, Job::start(move |j| native::unpack(&dump, &keys, &out, j).map(|_| String::new()))));
    }

    pub(super) fn start_native(&mut self, build: bool, play: bool) {
        let dump = self.lib_game().filter(|g| g.extracted.is_none()).and_then(|g| g.dump.clone());
        let game = match &self.native_game {
            Some(Ok(g)) if dump.is_none() => Some(g.clone()),
            _ if dump.is_some() => None,
            _ => return,
        };
        let (keys, out, projects) = (self.settings.keys_path.clone(), self.extract_root(), PathBuf::from(&self.settings.projects_dir));
        let opt = self.native_options.clone();
        self.status_toast = None;
        self.job_dump = dump.clone();
        let job = Job::start(move |j| {
            let game = match (game, dump) {
                (Some(g), _) => g,
                (None, Some(d)) => Game::new(&native::unpack(&d, &keys, &out, j)?, &projects)?,
                _ => return Err("No game".into()),
            };
            match (build, play) {
                (true, true) => native::make_and_play(&game, &opt, j),
                (true, false) => game.build(&opt, j),
                _ => game.play(&opt, j),
            }
        });
        self.job = Some((Doing::Native, job));
    }

    pub(super) fn poll_job(&mut self, ctx: &egui::Context) {
        let Some((doing, job)) = &self.job else { return };
        let Some(res) = job.result() else {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
            return;
        };
        let doing = *doing;
        self.job = None;
        let dump = self.job_dump.take();
        if let Some(d) = dump {
            // the dump may be new in the library, and has its code now
            self.scan_library(true);
            let d = d.canonicalize().unwrap_or(d);
            let k = self.library.iter().find(|g| g.dump.as_ref().is_some_and(|x| x.canonicalize().is_ok_and(|x| x == d))).map(|g| g.key());
            // not when another game was picked meanwhile, unless this was an import
            if let Some(k) = k.filter(|k| matches!(doing, Doing::Import { .. }) || self.lib_sel.as_ref() == Some(k)) {
                self.select_game(k);
            }
        }
        self.native_ready = matches!(&self.native_game, Some(Ok(g)) if g.ready());
        match res {
            Ok(m) if m.is_empty() => {}
            Ok(m) => self.status_toast = Some((m, false)),
            Err(e) => {
                self.status_toast = Some((e, true));
                return;
            }
        }
        if doing == (Doing::Import { decompile: true }) && self.selected_binary().is_some() {
            self.start_decompilation();
        }
    }

    pub(super) fn decompile_selected(&mut self) {
        if let Some(d) = self.lib_game().filter(|g| g.extracted.is_none()).and_then(|g| g.dump.clone()) {
            self.unpack(d, true);
        } else {
            self.start_decompilation();
        }
    }

    // ── sidebar ──────────────────────────────────────────────────────────────

    /// the dump's own title, publisher, version and icon, once read
    fn game_meta(&self, g: &LibGame) -> Option<crate::meta::GameMeta> {
        self.meta.lock().ok()?.get(g.dump.as_ref()?).cloned().filter(|m| !m.title.is_empty())
    }

    fn game_icon(&mut self, ctx: &egui::Context, g: &LibGame) -> Option<egui::TextureHandle> {
        let path = self.game_meta(g)?.icon?;
        if let Some(t) = self.icons.get(&path) {
            return t.clone();
        }
        let tex = image::open(&path).ok().map(|img| {
            let img = img.into_rgba8();
            let ci = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
            ctx.load_texture(path.to_string_lossy(), ci, egui::TextureOptions::LINEAR)
        });
        self.icons.insert(path, tex.clone());
        tex
    }

    fn display_name(&self, g: &LibGame) -> String {
        self.game_meta(g).map(|m| m.title).unwrap_or_else(|| g.name.clone())
    }

    pub(super) fn render_library_sidebar(&mut self, ctx: &egui::Context) {
        if self.job.is_none() {
            self.scan_library(false);
        }
        if std::mem::take(&mut self.meta_wanted) {
            let dumps = self.library.iter().filter_map(|g| g.dump.clone()).collect();
            crate::meta::load_all(dumps, self.settings.keys_path.clone(), self.meta.clone(), ctx.clone());
        }
        egui::SidePanel::left("sidebar")
            .exact_width(300.0)
            .resizable(false)
            .frame(Frame::new().fill(BG_SIDEBAR).stroke(Stroke::new(1.0_f32, BORDER)).inner_margin(Margin::same(16)))
            .show(ctx, |ui| {
                self.brand(ui);
                let busy = self.busy();
                let w = ui.available_width();
                let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 44.0), egui::Sense::click());
                joycon_bar(ui.painter(), r, if busy { 0.4 } else { 1.0 });
                if resp.hovered() && !busy {
                    ui.painter().rect_stroke(r.expand(1.5), CornerRadius::same(13), Stroke::new(2.0_f32, Color32::WHITE.gamma_multiply(0.5)), egui::StrokeKind::Outside);
                }
                ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "+  Import game…", FontId::new(16.0, egui::FontFamily::Name("bold".into())), Color32::WHITE);
                if resp.on_hover_text("A Switch 2 game dump (.xci / .nsp), or a .nso / .nro / .elf").clicked() && !busy {
                    if let Some(f) = rfd::FileDialog::new()
                        .set_title("Select Switch 2 Game Dump or Binary")
                        .add_filter("Switch 2 games and binaries", &["xci", "nsp", "nso", "nro", "elf", "XCI", "NSP"])
                        .add_filter("All files", &["*"])
                        .pick_file()
                    {
                        self.import_path(f);
                    }
                }
                let folder = outline("Import a game folder…", Color32::from_rgb(0x7C, 0x4D, 0xFF)).min_size(Vec2::new(w, 36.0));
                if ui.add_enabled(!busy, folder).on_hover_text("An extracted game: exefs/ and romfs/").clicked() {
                    if let Some(d) = rfd::FileDialog::new().set_title("Select Game or ExeFS Folder").pick_folder() {
                        self.import_path(d);
                    }
                }
                ui.add_space(8.0);
                if self.library.len() > 8 {
                    ui.add(egui::TextEdit::singleline(&mut self.lib_filter).hint_text("Find a game").desired_width(f32::INFINITY));
                }
                self.library_list(ui);
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| self.sidebar_bottom(ui));
            });
    }

    fn brand(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let joycon = |ui: &mut egui::Ui, c: Color32, dot: f32| {
                let (r, _) = ui.allocate_exact_size(Vec2::new(14.0, 50.0), egui::Sense::hover());
                ui.painter().rect_filled(r, CornerRadius::same(7), c);
                ui.painter().circle_filled(egui::pos2(r.center().x, r.top() + dot), 3.0, BG_SIDEBAR);
            };
            joycon(ui, ACCENT_CYAN, 15.0);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(bold("SWITCH 2", 26.0).color(TEXT_PRIMARY));
                ui.label(bold("STUDIO", 11.5).color(ACCENT_CYAN));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| joycon(ui, ACCENT_RED, 35.0));
        });
        let n = self.library.len();
        ui.label(RichText::new(format!("{n} game{} · Decompile · Build · Play", if n == 1 { "" } else { "s" })).size(12.0).color(TEXT_SECONDARY));
        ui.add_space(8.0);
    }

    fn library_list(&mut self, ui: &mut egui::Ui) {
        let q = self.lib_filter.to_lowercase();
        let mut rows = Vec::new();
        for g in self.library.clone() {
            let name = self.display_name(&g);
            if q.is_empty() || name.to_lowercase().contains(&q) || g.name.to_lowercase().contains(&q) {
                let icon = self.game_icon(ui.ctx(), &g);
                rows.push((g, name, icon));
            }
        }
        let mut pick = None;
        ScrollArea::vertical().id_salt("library").max_height((ui.available_height() - 100.0).max(80.0)).auto_shrink([false, false]).show(ui, |ui| {
            for (g, name, icon) in &rows {
                let sel = self.lib_sel.as_ref() == Some(&g.key());
                let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 56.0), egui::Sense::click());
                if sel {
                    joycon_bar(ui.painter(), r, 0.9);
                } else if resp.hovered() {
                    ui.painter().rect_filled(r, CornerRadius::same(12), Color32::from_rgb(0x22, 0x22, 0x2E));
                }
                let ir = egui::Rect::from_min_size(r.left_top() + Vec2::splat(7.0), Vec2::splat(42.0));
                let bold_font = |s| FontId::new(s, egui::FontFamily::Name("bold".into()));
                match icon {
                    Some(t) => egui::Image::new((t.id(), ir.size())).corner_radius(CornerRadius::same(9)).paint_at(ui, ir),
                    None => {
                        ui.painter().rect_filled(ir, CornerRadius::same(9), Color32::from_rgb(0x2A, 0x2A, 0x38));
                        let ch = name.chars().find(|c| c.is_alphanumeric()).unwrap_or('?').to_uppercase().to_string();
                        ui.painter().text(ir.center(), egui::Align2::CENTER_CENTER, ch, bold_font(18.0), TEXT_SECONDARY);
                    }
                }
                let (txt, dim) = if sel { (Color32::WHITE, Color32::WHITE.gamma_multiply(0.85)) } else { (TEXT_PRIMARY, TEXT_SECONDARY) };
                let x = r.left() + 60.0;
                let mut job = egui::text::LayoutJob::simple_singleline(name.clone(), bold_font(14.0), txt);
                job.wrap = egui::text::TextWrapping::truncate_at_width(r.right() - x - 8.0);
                let galley = ui.fonts(|f| f.layout_job(job));
                ui.painter().galley(egui::pos2(x, r.top() + 9.0), galley, txt);
                let sub = g.title_id().unwrap_or_else(|| "Not imported yet".into());
                ui.painter().text(egui::pos2(x, r.top() + 37.0), egui::Align2::LEFT_CENTER, sub, FontId::proportional(12.0), dim);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    pick = Some(g.key());
                }
            }
            if self.library.is_empty() {
                ui.label(
                    RichText::new(format!("No games yet. Import one, or put your dumps in\n{}\n(the folder can be changed in Settings).", self.settings.games_folder().display()))
                        .size(12.0)
                        .color(TEXT_MUTED),
                );
            }
        });
        // a decompilation belongs to the game it was started for
        if let Some(k) = pick.filter(|_| !self.pipeline_running) {
            self.select_game(k);
        }
    }

    fn sidebar_bottom(&mut self, ui: &mut egui::Ui) {
        let w = ui.available_width();
        let on = self.page == Page::Settings;
        if ui.add(outline("Settings", if on { ACCENT_CYAN } else { TEXT_MUTED }).min_size(Vec2::new(w, 34.0))).clicked() {
            self.page = if on { Page::Decompiler } else { Page::Settings };
        }
        ui.horizontal(|ui| {
            let ready = get_analyze_headless_path(&self.settings.ghidra_dir).is_some();
            let (text, color) = if ready { ("✔ Ghidra", ACCENT_GREEN) } else { ("✖ No Ghidra", ACCENT_RED) };
            ui.label(bold(text, 13.0).color(color)).on_hover_text(if ready { self.settings.ghidra_dir.as_str() } else { "Set the Ghidra folder in Settings" });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add_enabled(!self.pipeline_running, egui::Button::new("Open project…")).clicked() {
                    self.pick_project();
                }
            });
        });
    }

    fn pick_project(&mut self) {
        let Some(dir) = rfd::FileDialog::new().set_title("Open Switch 2 Studio Project").set_directory(&self.settings.projects_dir).pick_folder() else { return };
        if dir.join("project.json").is_file() || dir.join("export/metadata.json").is_file() {
            self.lib_sel = None;
            self.scan_result = None;
            self.selected_bin_idx = None;
            self.native_game = None;
            self.native_ready = false;
            self.open_project(&dir);
            self.page = Page::Decompiler;
        } else {
            self.status_toast = Some(("That folder is not a Switch 2 Studio project.".into(), true));
        }
    }

    // ── the game card ────────────────────────────────────────────────────────

    pub(super) fn render_game_card(&mut self, ui: &mut egui::Ui) {
        let g = self.lib_game().cloned();
        let gm = g.as_ref().and_then(|g| self.game_meta(g));
        let icon = g.as_ref().and_then(|g| self.game_icon(ui.ctx(), g));
        let ng = match &self.native_game {
            Some(Ok(n)) => Some(n.clone()),
            _ => None,
        };
        let project = self.current_project.as_ref();
        let analysed = project.is_some_and(|p| !p.ghidra_project_file.is_empty() && Path::new(&p.ghidra_project_file).is_file());
        let exported = project.is_some_and(|p| p.functions.iter().any(|f| f.decompiled));
        let dump_only = g.as_ref().is_some_and(|g| g.extracted.is_none());
        let busy = self.busy();
        let tool = native::tool_status();
        let problem = if dump_only { None } else { ng.as_ref().and_then(|n| n.problem()) };
        let title = g
            .as_ref()
            .map(|g| self.display_name(g))
            .or_else(|| ng.as_ref().map(|n| n.name.clone()))
            .or_else(|| project.map(|p| p.name.clone()))
            .or_else(|| self.selected_binary().map(|b| b.filename.clone()))
            .unwrap_or_else(|| "No game selected".into());
        let mut facts: Vec<String> = Vec::new();
        if let Some(id) = g.as_ref().and_then(|g| g.title_id()) {
            facts.push(format!("Title ID {id}"));
        }
        if let Some(d) = g.as_ref().and_then(|g| g.dump.as_ref()) {
            facts.push(format!("{} ({:.1} GB)", d.file_name().unwrap_or_default().to_string_lossy(), d.metadata().map_or(0, |m| m.len()) as f64 / 1e9));
        }
        if let Some(s) = &self.scan_result {
            facts.push(format!("{} modules", s.binaries.len()));
        }
        if let Some(p) = project {
            facts.push(format!("{} functions, {} decompiled", p.functions.len(), p.functions.iter().filter(|f| f.decompiled).count()));
        }
        if facts.is_empty() {
            facts.push("Pick a game on the left, or import one.".into());
        }

        let resp = card_frame().inner_margin(Margin::symmetric(24, 18)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                if let Some(t) = &icon {
                    ui.add(egui::Image::new((t.id(), Vec2::splat(64.0))).corner_radius(CornerRadius::same(12)));
                }
                ui.vertical(|ui| {
                    ui.add(egui::Label::new(bold(&title, 28.0).color(TEXT_PRIMARY)).truncate());
                    if let Some(m) = &gm {
                        let version = if m.version.is_empty() { String::new() } else { format!("version {}", m.version) };
                        let line: Vec<&str> = [m.publisher.as_str(), &version].into_iter().filter(|s| !s.is_empty()).collect();
                        ui.label(RichText::new(line.join("  ·  ")).size(14.0).color(ACCENT_CYAN));
                    }
                });
            });
            ui.label(RichText::new(facts.join("  ·  ")).size(13.0).color(TEXT_SECONDARY));
            if let Some(p) = &problem {
                ui.label(RichText::new(p).size(12.5).color(ACCENT_AMBER));
            }
            if let Err(e) = &tool {
                ui.label(RichText::new(e).size(12.5).color(ACCENT_AMBER));
            }
            ui.add_space(4.0);
            let doing = self.job.as_ref().map(|j| j.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let imported = self.scan_result.as_ref().is_some_and(|s| !s.binaries.is_empty());
                for (num, label, on, running) in [
                    ("1", "Imported", imported, matches!(doing, Some(Doing::Import { .. }))),
                    ("2", "Ghidra analysis", analysed, self.pipeline_running),
                    ("3", "C exported", exported, false),
                    ("4", "Game data", ng.as_ref().is_some_and(|n| n.data_ready()), false),
                    ("5", "Native PC build", self.native_ready, doing == Some(Doing::Native)),
                ] {
                    chip(ui, num, label, on, running);
                }
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::splat(10.0);
                let can = !busy && tool.is_ok() && problem.is_none() && (dump_only || ng.is_some());
                let why = || match (&tool, &problem) {
                    (Err(e), _) => e.clone(),
                    (_, Some(p)) => p.clone(),
                    _ if busy => "Something is running: wait for it, or stop it".into(),
                    _ => "Import a whole game first".into(),
                };
                let (label, tip) = if self.native_ready {
                    ("▶  Play", "Play the native build")
                } else {
                    ("▶  Make it playable & Play", "Does every step that is missing (code, game data, native build), then plays. The first build takes some minutes.")
                };
                if ui.add_enabled(can, action(label, Color32::from_rgb(0x00, 0xA8, 0x54))).on_hover_text(tip).on_disabled_hover_text(why()).clicked() {
                    self.start_native(true, true);
                    self.page = Page::Native;
                }
                let label = if self.native_ready { "Rebuild native PC game" } else { "Build native PC game" };
                if ui.add_enabled(can, action(label, Color32::from_rgb(0xE0, 0x6C, 0x00))).on_hover_text("Only build it. Options are on the Native tab").on_disabled_hover_text(why()).clicked() {
                    self.start_native(true, false);
                    self.page = Page::Native;
                }
                let label = if exported { "Decompile again" } else { "Decompile with Ghidra" };
                if ui
                    .add_enabled(!busy && (dump_only || self.selected_binary().is_some()), action(label, Color32::from_rgb(0xE0, 0x3A, 0x5C)))
                    .on_hover_text("Analyse the module picked on the Modules tab (main by default) and export its functions as C")
                    .clicked()
                {
                    self.decompile_selected();
                }
                if ui.add_enabled(analysed, action("Open in Ghidra", Color32::from_rgb(0x8E, 0x24, 0xAA))).on_disabled_hover_text("Decompile with Ghidra first").clicked() {
                    let gpr = self.current_project.as_ref().map(|p| PathBuf::from(&p.ghidra_project_file));
                    self.status_toast = Some(match launch_ghidra_gui(&self.settings, gpr.as_deref()) {
                        Ok(m) => (m, false),
                        Err(e) => (e, true),
                    });
                }
                let folder = self.current_project.as_ref().map(|p| p.project_dir.clone()).or_else(|| ng.as_ref().map(|n| n.out.clone())).filter(|p| p.is_dir());
                if ui.add_enabled(folder.is_some(), outline("Project folder", ACCENT_GREEN).min_size(Vec2::new(0.0, 40.0))).clicked() {
                    if let Some(f) = folder {
                        let _ = Command::new("xdg-open").arg(f).spawn();
                    }
                }
                if busy && ui.add(outline("■  Stop", ACCENT_RED).min_size(Vec2::new(0.0, 40.0))).clicked() {
                    if let Some((_, j)) = &self.job {
                        j.stop();
                    }
                    if self.pipeline_running {
                        self.cancel_flag.store(true, Ordering::Relaxed);
                    }
                }
            });
            if self.pipeline_running {
                ui.add(egui::ProgressBar::new(self.pipeline_progress).text(self.pipeline_stage.clone()).animate(true));
            } else if let Some((_, j)) = &self.job {
                let (text, part) = j.state();
                ui.add(egui::ProgressBar::new(part).text(text).animate(true));
            }
        });
        let r = resp.response.rect;
        paint_gradient(ui.painter(), egui::Rect::from_min_size(r.left_top() + Vec2::new(18.0, 0.0), Vec2::new(r.width() - 36.0, 3.0)), ACCENT_CYAN, ACCENT_RED);
    }

    pub(super) fn render_tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 22.0;
            for (p, label) in [
                (Page::Decompiler, "Functions & C"),
                (Page::Native, "Native"),
                (Page::Setup, "Modules"),
                (Page::Inspector, "Inspector"),
                (Page::StringsSymbols, "Strings & Symbols"),
                (Page::Pipeline, "Ghidra log"),
            ] {
                let on = self.page == p;
                let resp = ui.add(egui::Label::new(bold(label, 14.5).color(if on { TEXT_PRIMARY } else { TEXT_SECONDARY })).sense(egui::Sense::click()));
                if on {
                    let r = resp.rect;
                    let bar = egui::Rect::from_min_size(egui::pos2(r.left() - 6.0, r.bottom() + 5.0), Vec2::new(r.width() + 12.0, 3.0));
                    paint_gradient(ui.painter(), bar, ACCENT_CYAN, ACCENT_RED);
                }
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    self.page = p;
                }
            }
        });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_join_their_own_dump() {
        let t = tempfile::tempdir().unwrap();
        let file = |n: &str| {
            let p = t.path().join(n);
            fs::write(&p, b"x").unwrap();
            p.canonicalize().unwrap()
        };
        let dir = |n: &str| {
            let p = t.path().join(n);
            fs::create_dir(&p).unwrap();
            p
        };
        let (a, b, far) = (file("Kart (World).xci"), file("Kart (World) 2.xci"), file("elsewhere.bin"));
        // the sequel's folder starts with the first game's name, but isn't its
        let ea = dir("Kart__World_0400000000000001");
        let eb = dir("Kart__World__2_0400000000000002");
        let ef = dir("Far_Game_0400000000000003");
        fs::write(ef.join("dump.path"), far.to_str().unwrap()).unwrap();
        let lib = make_library(vec![a.clone(), b.clone()], vec![eb.clone(), ea.clone(), ef.clone()]);
        assert_eq!(lib.len(), 3);
        let of = |d: &PathBuf| lib.iter().find(|g| g.dump.as_ref() == Some(d)).unwrap();
        assert_eq!(of(&a).extracted.as_ref(), Some(&ea));
        assert_eq!(of(&b).extracted.as_ref(), Some(&eb));
        assert_eq!((of(&far).extracted.as_ref(), of(&far).title_id().as_deref()), (Some(&ef), Some("0400000000000003")));
        assert_eq!(of(&a).name, "Kart");
    }
}
