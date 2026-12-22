//! Modal dialogs: questions, name prompts, install review, mod-list import, mod-pack export, settings.

use super::theme::*;
use super::{App, ForgeJob, UiCb};
use ctmm::config::AppConfig;
use ctmm::manager::{InstallPlan, Mod, ModManager};
use ctmm::modlist::{Entry, Status};
use ctmm::util::*;
use ctmm::{modpack, runner};
use egui::{Color32, Key, RichText};
use std::collections::BTreeMap;

pub enum Dialog {
    Ask(Ask),
    Prompt(Prompt),
    Install(Box<InstallDlg>),
    ImportList(Box<ImportListDlg>),
    ExportPack(Box<ExportDlg>),
    Settings(Box<SettingsDlg>),
}

enum Out {
    Keep,
    Close(Option<UiCb>),
}

/// Draw the top-most dialog.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.dialogs.pop() else { return };
    let out = match &mut d {
        Dialog::Ask(a) => a.show(ctx),
        Dialog::Prompt(p) => p.show(ctx),
        Dialog::Install(i) => i.show(ctx),
        Dialog::ImportList(i) => i.show(ctx),
        Dialog::ExportPack(e) => e.show(ctx),
        Dialog::Settings(s) => s.show(ctx),
    };
    match out {
        Out::Keep => app.dialogs.push(d),
        Out::Close(cb) => {
            drop(d);
            if let Some(cb) = cb {
                cb(app);
            }
        }
    }
}

static NEXT_UID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn uid() -> u64 {
    NEXT_UID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn modal<R>(ctx: &egui::Context, id: u64, width: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let frame = egui::Frame::new().fill(PANEL).stroke(egui::Stroke::new(1.0, BORDER)).corner_radius(12).inner_margin(egui::Margin::same(22));
    egui::Modal::new(egui::Id::unique(("ctmm-dialog", id))).frame(frame).backdrop_color(Color32::from_black_alpha(150)).show(ctx, |ui| {
        let max_w = (ctx.content_rect().width() - 80.0).max(320.0);
        ui.set_width(width.min(max_w));
        add(ui)
    }).inner
}

fn escape(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.key_pressed(Key::Escape))
}

fn max_body_height(ctx: &egui::Context) -> f32 {
    (ctx.content_rect().height() - 260.0).max(160.0)
}

/// Buttons on the right; returns which was clicked.
fn button_row(ui: &mut egui::Ui, buttons: &[(&str, bool)]) -> Option<usize> {
    let mut hit = None;
    ui.add_space(14.0);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        // primary buttons first (right-most)
        for (i, (label, primary)) in buttons.iter().enumerate() {
            let r = if *primary { accent_button(ui, label, true) } else { ui.button(*label) };
            if r.clicked() {
                hit = Some(i);
            }
        }
    });
    hit
}

// ------------------------------------------------------------------ Ask
#[derive(Clone, Copy, PartialEq)]
pub enum AskKind {
    Info,
    Ok,
    Warn,
    Error,
    Question,
}

pub struct Ask {
    uid: u64,
    title: String,
    text: String,
    kind: AskKind,
    buttons: Vec<(String, Option<UiCb>, bool)>,
    cancel: Option<String>,
}

impl Ask {
    fn new(kind: AskKind, title: &str, text: impl Into<String>) -> Self {
        Ask { uid: uid(), title: title.into(), text: text.into(), kind, buttons: vec![], cancel: None }
    }
    pub fn info(title: &str, text: impl Into<String>) -> Self { Self::new(AskKind::Info, title, text) }
    pub fn ok(title: &str, text: impl Into<String>) -> Self { Self::new(AskKind::Ok, title, text) }
    pub fn warn(title: &str, text: impl Into<String>) -> Self { Self::new(AskKind::Warn, title, text) }
    pub fn error(title: &str, text: impl Into<String>) -> Self { Self::new(AskKind::Error, title, text) }
    pub fn question(title: &str, text: impl Into<String>) -> Self { Self::new(AskKind::Question, title, text) }
    pub fn button(mut self, label: &str, primary: bool, f: impl FnOnce(&mut App) + Send + 'static) -> Self {
        self.buttons.push((label.into(), Some(Box::new(f)), primary));
        self
    }
    /// The button that just closes the dialog.
    pub fn cancel(mut self, label: &str) -> Self {
        self.cancel = Some(label.into());
        self
    }

    fn show(&mut self, ctx: &egui::Context) -> Out {
        let (icon, color) = match self.kind {
            AskKind::Info | AskKind::Question => ("", ACCENT),
            AskKind::Ok => ("✓ ", OK),
            AskKind::Warn => ("⚠ ", WARN),
            AskKind::Error => ("✗ ", ERROR),
        };
        let mut clicked: Option<usize> = None;
        let mut closed = escape(ctx);
        let has_buttons = !self.buttons.is_empty();
        modal(ctx, self.uid, 500.0, |ui| {
            ui.label(RichText::new(format!("{icon}{}", self.title)).family(bold_family()).size(18.0).color(if icon.is_empty() { FG } else { color }));
            ui.add_space(8.0);
            egui::ScrollArea::vertical().max_height(max_body_height(ctx)).auto_shrink([false, true]).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(&self.text).color(FG)).wrap().selectable(true));
            });
            // primary on the right, then the others, then cancel
            let mut labels: Vec<(&str, bool)> = vec![];
            let mut order: Vec<Option<usize>> = vec![];
            for (i, (l, _, p)) in self.buttons.iter().enumerate().filter(|(_, b)| b.2) {
                labels.push((l, *p));
                order.push(Some(i));
            }
            for (i, (l, _, p)) in self.buttons.iter().enumerate().filter(|(_, b)| !b.2) {
                labels.push((l, *p));
                order.push(Some(i));
            }
            let cancel = self.cancel.clone().unwrap_or_else(|| "OK".into());
            labels.push((&cancel, !has_buttons));
            order.push(None);
            if let Some(i) = button_row(ui, &labels) {
                match order[i] {
                    Some(b) => clicked = Some(b),
                    None => closed = true,
                }
            }
            if !has_buttons && ui.input(|i| i.key_pressed(Key::Enter)) {
                closed = true;
            }
        });
        if let Some(i) = clicked {
            return Out::Close(self.buttons[i].1.take());
        }
        if closed {
            return Out::Close(None);
        }
        Out::Keep
    }
}

// ------------------------------------------------------------------ Prompt
type PromptCb = Box<dyn FnOnce(&mut App, String) + Send>;

pub struct Prompt {
    uid: u64,
    title: String,
    text: String,
    value: String,
    ok: String,
    on_ok: Option<PromptCb>,
    focused: bool,
}

impl Prompt {
    pub fn new(title: &str, text: &str, value: &str, ok: &str, on_ok: impl FnOnce(&mut App, String) + Send + 'static) -> Self {
        Prompt { uid: uid(), title: title.into(), text: text.into(), value: value.into(), ok: ok.into(), on_ok: Some(Box::new(on_ok)), focused: false }
    }

    fn show(&mut self, ctx: &egui::Context) -> Out {
        let mut done = false;
        let mut closed = escape(ctx);
        modal(ctx, self.uid, 440.0, |ui| {
            ui.label(RichText::new(&self.title).family(bold_family()).size(18.0));
            ui.add_space(6.0);
            ui.label(RichText::new(&self.text).color(MUTED));
            ui.add_space(6.0);
            let r = ui.add(egui::TextEdit::singleline(&mut self.value).desired_width(f32::INFINITY));
            if !self.focused {
                r.request_focus();
                let mut st = egui::text_edit::TextEditState::load(ui.ctx(), r.id).unwrap_or_default();
                st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(self.value.chars().count()))));
                st.store(ui.ctx(), r.id);
                self.focused = true;
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                done = true;
            }
            match button_row(ui, &[(&self.ok, true), ("Cancel", false)]) {
                Some(0) => done = true,
                Some(_) => closed = true,
                None => {}
            }
        });
        let v = self.value.trim().to_string();
        if done && !v.is_empty() {
            let f = self.on_ok.take();
            return Out::Close(f.map(|f| -> UiCb { Box::new(move |app: &mut App| f(app, v)) }));
        }
        if closed {
            return Out::Close(None);
        }
        Out::Keep
    }
}

// ------------------------------------------------------------------ Install review
pub struct InstallDlg {
    uid: u64,
    plan: Option<InstallPlan>,
    source: String,
    name: String,
    info: Vec<(&'static str, String)>,
    tops: Vec<(String, usize)>,
    warnings: Vec<String>,
    skipped: usize,
    overwrite_note: Option<String>,
    updates: Vec<(String, String, bool)>,
    addons: Vec<(String, String, String, bool)>, // id, text, replace label, replace?
    files: Vec<String>,
    keep: bool,
    auto: bool,
    asked_anyway: bool,
    show_files: bool,
}

impl InstallDlg {
    pub fn new(g: &mut ModManager, plan: InstallPlan, cfg: &AppConfig) -> Self {
        let files = plan.dest_rels();
        let temp = Mod { id: "-".into(), name: plan.name.clone(), files: files.clone(), ..Default::default() };
        let mut info = vec![("Version", if plan.version.is_empty() { "—".into() } else { plan.version.clone() }),
                            ("Type", g.kind(&temp).to_string()), ("Files", plan.entries.len().to_string())];
        if !plan.author.is_empty() { info.push(("Author", plan.author.clone())); }
        if !plan.spt_version.is_empty() { info.push(("For SPT", plan.spt_version.clone())); }
        let mut tops: BTreeMap<String, usize> = BTreeMap::new();
        for d in &files {
            *tops.entry(g.top_entry(d)).or_default() += 1;
        }
        let updates = plan.overlapping.iter().filter_map(|id| g.get(id)).map(|m| {
            let label = format!("Replace “{}” {}", m.name, m.version).trim().to_string() + if m.enabled { "" } else { " (disabled)" };
            (m.id.clone(), label, true)
        }).collect();
        let dests: std::collections::HashSet<String> = files.iter().map(|d| d.to_lowercase()).collect();
        let addons = plan.addon_of.iter().filter_map(|id| g.get(id)).map(|m| {
            let shared = m.files.iter().filter(|f| dests.contains(&f.to_lowercase())).count();
            let note = if shared > 0 { format!(" — {shared} of its files get replaced; the originals are kept and come back if you remove this") } else { String::new() };
            (m.id.clone(), format!("“{}” {} stays installed{note}.", m.name, m.version).replace("  ", " "),
             format!("Replace “{}” instead (only if this is a new version of it)", m.name), false)
        }).collect();
        let overwrite_note = if plan.overlapping.is_empty() && !plan.existing_files.is_empty() && plan.addon_of.is_empty() {
            Some(format!("⚠ {} existing file(s) will be overwritten.", plan.existing_files.len()))
        } else { None };
        InstallDlg {
            uid: uid(),
            source: file_name(&plan.source),
            name: plan.name.clone(),
            info,
            tops: tops.into_iter().collect(),
            warnings: plan.warnings.clone(),
            skipped: plan.skipped.len(),
            overwrite_note,
            updates,
            addons,
            files,
            keep: cfg.keep_configs,
            auto: !cfg.confirm_installs,
            asked_anyway: !cfg.confirm_installs,
            show_files: false,
            plan: Some(plan),
        }
    }

    fn show(&mut self, ctx: &egui::Context) -> Out {
        let mut ok = false;
        let mut cancel = escape(ctx);
        modal(ctx, self.uid, 620.0, |ui| {
            ui.label(title("Install mod"));
            ui.label(muted(&self.source));
            ui.add_space(10.0);
            egui::ScrollArea::vertical().max_height(max_body_height(ctx)).auto_shrink([false, true]).show(ui, |ui| {
                egui::Grid::new("inst_grid").num_columns(2).spacing([14.0, 6.0]).show(ui, |ui| {
                    ui.label(muted("Name"));
                    ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(380.0));
                    ui.end_row();
                    for (k, v) in &self.info {
                        ui.label(muted(*k));
                        ui.label(v.as_str());
                        ui.end_row();
                    }
                });
                ui.add_space(10.0);
                ui.label(bold("Will install to").color(MUTED));
                for (t, n) in self.tops.iter().take(12) {
                    ui.label(RichText::new(format!("  {t}   ({n} file{})", if *n != 1 { "s" } else { "" })).monospace());
                }
                if self.tops.len() > 12 {
                    ui.label(muted(format!("  … and {} more", self.tops.len() - 12)));
                }
                for w in &self.warnings {
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(RichText::new(format!("⚠ {w}")).color(WARN)).wrap());
                }
                if self.skipped > 0 {
                    ui.label(muted(format!("{} file(s) outside the mod folders will be skipped (readme, etc.).", self.skipped)));
                }
                if !self.updates.is_empty() {
                    ui.add_space(10.0);
                    ui.label(bold("This looks like an update of").color(MUTED));
                    for (_, label, on) in self.updates.iter_mut() {
                        ui.checkbox(on, label.as_str());
                    }
                } else if let Some(n) = &self.overwrite_note {
                    ui.add_space(8.0);
                    ui.label(RichText::new(n).color(WARN));
                }
                if !self.addons.is_empty() {
                    ui.add_space(10.0);
                    ui.label(bold("Installs alongside (add-on)").color(MUTED));
                    for (_, text, label, on) in self.addons.iter_mut() {
                        ui.add(egui::Label::new(text.as_str()).wrap());
                        ui.horizontal(|ui| {
                            ui.add_space(16.0);
                            ui.checkbox(on, label.as_str());
                        });
                    }
                }
                ui.add_space(10.0);
                ui.checkbox(&mut self.keep, "Keep my existing config files (recommended when updating)");
                ui.checkbox(&mut self.auto, "Install mods without asking from now on (still asks if something looks unusual)");
                if self.asked_anyway {
                    ui.label(small("Shown because this archive needs a look (see the ⚠ notes above)."));
                }
                ui.add_space(6.0);
                let lbl = if self.show_files { "Hide files ▾" } else { "Show files ▸" };
                if ui.button(lbl).clicked() {
                    self.show_files = !self.show_files;
                }
                if self.show_files {
                    egui::Frame::new().fill(FIELD).corner_radius(6).inner_margin(8).show(ui, |ui| {
                        egui::ScrollArea::vertical().id_salt("files").max_height(220.0).show(ui, |ui| {
                            for f in &self.files {
                                ui.label(RichText::new(f).monospace().size(12.0));
                            }
                        });
                    });
                }
            });
            match button_row(ui, &[("Install", true), ("Cancel", false)]) {
                Some(0) => ok = true,
                Some(_) => cancel = true,
                None => {}
            }
            if ui.input(|i| i.key_pressed(Key::Enter)) && !ui.ctx().egui_wants_keyboard_input() {
                ok = true;
            }
        });
        if ok {
            let Some(plan) = self.plan.take() else { return Out::Close(None) };
            let name = if self.name.trim().is_empty() { plan.name.clone() } else { self.name.trim().to_string() };
            let replace: Vec<String> = self.updates.iter().filter(|u| u.2).map(|u| u.0.clone())
                .chain(self.addons.iter().filter(|a| a.3).map(|a| a.0.clone())).collect();
            let (keep, auto) = (self.keep, self.auto);
            return Out::Close(Some(Box::new(move |app: &mut App| {
                if auto == app.cfg.confirm_installs {
                    app.cfg.confirm_installs = !auto;
                    app.log(if auto { "Mods will now install without asking." } else { "You'll be asked before each install." }, Level::Info);
                }
                app.cfg.keep_configs = keep;
                app.cfg.save();
                app.do_install(plan, name, replace, keep);
            })));
        }
        if cancel {
            let src = self.source.clone();
            self.plan.take(); // dropping it removes the unpacked files
            return Out::Close(Some(Box::new(move |app: &mut App| app.log(format!("Cancelled install of {src}"), Level::Warn))));
        }
        Out::Keep
    }
}

// ------------------------------------------------------------------ Import mod list
pub struct ImportListDlg {
    uid: u64,
    title: String,
    sub: String,
    warn: Option<String>,
    entries: Vec<Entry>,
    counts: (usize, usize, usize),
    dl: bool,
    auto: bool,
    save: bool,
    pname: String,
    switch: bool,
}

impl ImportListDlg {
    pub fn new(data: &serde_json::Value, entries: Vec<Entry>, here: &str) -> Self {
        let title = data["name"].as_str().filter(|s| !s.is_empty()).unwrap_or("Mod list").to_string();
        let made = data["spt_version"].as_str().unwrap_or("").to_string();
        let mut sub = format!("{} mods", entries.iter().filter(|e| e.dependency_of.is_empty()).count());
        if !made.is_empty() {
            sub += &format!(" · made with SPT {made}");
        }
        let mm = |v: &str| v.split('.').take(2).collect::<Vec<_>>().join(".");
        let warn = (!made.is_empty() && !here.is_empty() && mm(&made) != mm(here))
            .then(|| format!("⚠ You have SPT {here}: newer/older versions are picked where the listed one doesn't fit."));
        let c = |s: Status| entries.iter().filter(|e| e.status == s).count();
        let counts = (c(Status::Installed), c(Status::Download), c(Status::Missing));
        ImportListDlg { uid: uid(), pname: title.clone(), title, sub, warn, dl: counts.1 > 0, entries, counts, auto: true, save: true, switch: true }
    }

    fn show(&mut self, ctx: &egui::Context) -> Out {
        let mut ok = false;
        let mut cancel = escape(ctx);
        modal(ctx, self.uid, 700.0, |ui| {
            ui.label(title(format!("Import “{}”", self.title)));
            ui.label(muted(&self.sub));
            if let Some(w) = &self.warn {
                ui.label(RichText::new(w).color(WARN));
            }
            ui.add_space(8.0);
            egui::Frame::new().fill(FIELD).corner_radius(6).inner_margin(8).show(ui, |ui| {
                egui::ScrollArea::vertical().max_height((max_body_height(ctx) - 120.0).max(140.0)).auto_shrink([false, true]).show(ui, |ui| {
                    egui::Grid::new("il").num_columns(4).striped(true).spacing([12.0, 5.0]).show(ui, |ui| {
                        for e in &self.entries {
                            let (icon, col) = match e.status {
                                Status::Installed => ("✓", OK),
                                Status::Download => ("⬇", ACCENT),
                                Status::Missing => ("✗", ERROR),
                            };
                            let ver = match e.status {
                                Status::Download => e.target.as_ref().map(|t| t.version.clone()).unwrap_or_default(),
                                Status::Installed => e.installed_version.clone(),
                                Status::Missing => e.version.clone(),
                            };
                            let note = if !e.note.is_empty() { e.note.clone() } else {
                                match e.status { Status::Installed => "installed", Status::Download => "will be downloaded", Status::Missing => "not found" }.into()
                            };
                            ui.label(RichText::new(icon).color(col));
                            ui.label(format!("{}{}", if e.is_addon() { "   ↳ " } else { "" }, e.name));
                            ui.label(if ver.is_empty() { "—".into() } else { ver });
                            ui.label(RichText::new(note).color(MUTED).size(12.5));
                            ui.end_row();
                        }
                    });
                });
            });
            let (have, dl, miss) = self.counts;
            ui.add_space(6.0);
            ui.label(format!("✓ {have} installed   ⬇ {dl} to download   ✗ {miss} not found"));
            ui.add_space(4.0);
            ui.add_enabled(dl > 0, egui::Checkbox::new(&mut self.dl, format!("Download and install the {dl} missing mod(s) from the Forge")));
            ui.checkbox(&mut self.auto, "Install them without asking for each one (still asks if something looks unusual)");
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.save, "Save as profile");
                ui.add_enabled(self.save, egui::TextEdit::singleline(&mut self.pname).desired_width(240.0));
            });
            ui.add_enabled(self.save, egui::Checkbox::new(&mut self.switch, "Switch to it when done (turns off your other mods — nothing is deleted)"));
            match button_row(ui, &[("Import", true), ("Cancel", false)]) {
                Some(0) => ok = true,
                Some(_) => cancel = true,
                None => {}
            }
        });
        if ok {
            let entries = std::mem::take(&mut self.entries);
            let profile = if self.save { self.pname.trim().to_string() } else { String::new() };
            let switch = self.switch && !profile.is_empty();
            let jobs: Vec<ForgeJob> = if self.dl {
                entries.iter().filter(|e| e.status == Status::Download).filter_map(|e| e.target.as_ref().map(|t| ForgeJob {
                    mod_id: if e.is_addon() { 0 } else { e.forge_id }, addon_id: e.addon_id, parent_forge_id: e.parent_forge_id, parent_name: e.parent_name.clone(),
                    name: e.name.clone(), author: String::new(), url: e.url.clone(), version: t.clone(), auto: self.auto,
                })).collect()
            } else { vec![] };
            return Out::Close(Some(Box::new(move |app: &mut App| {
                if jobs.is_empty() {
                    app.finish_list_import(entries, profile, switch);
                } else {
                    app.log(format!("Downloading {} mod(s) from the mod list…", jobs.len()), Level::Info);
                    app.queue_hooks.push(Box::new(move |app: &mut App| app.finish_list_import(entries, profile, switch)));
                    app.queue_forge(jobs);
                }
            })));
        }
        if cancel {
            return Out::Close(None);
        }
        Out::Keep
    }
}

// ------------------------------------------------------------------ Export mod pack
pub struct ExportDlg {
    uid: u64,
    scopes: Vec<(String, Vec<String>, (u64, usize))>,
    scope: usize,
    title: String,
    srv_choices: Vec<(String, Option<String>)>,
    srv: usize,
    mine: String,
    configs: bool,
    profiles: bool,
}

pub fn open_export(app: &mut App, prefer_selected: bool) {
    if !app.idle() {
        return;
    }
    if app.snap.mods.is_empty() {
        return app.info("Nothing to export", "There are no mods to export yet.");
    }
    let sel = app.mods_ui.selected.clone();
    if let Some(d) = app.with_mgr(|g| ExportDlg::new(g, &sel, prefer_selected)) {
        app.dialogs.push(Dialog::ExportPack(Box::new(d)));
    }
}

impl ExportDlg {
    fn new(g: &ModManager, sel: &[String], prefer_selected: bool) -> Self {
        let mut scopes: Vec<(String, Vec<String>)> = vec![
            ("All installed mods".into(), g.mods.iter().map(|m| m.id.clone()).collect()),
            ("Only enabled mods".into(), g.mods.iter().filter(|m| m.enabled).map(|m| m.id.clone()).collect()),
        ];
        let active = g.active_preset.clone();
        if !active.is_empty() {
            let ids = g.presets.get(&active).cloned().unwrap_or_default().into_iter().filter(|i| g.get(i).is_some()).collect();
            scopes.push((format!("Mods in profile “{active}”"), ids));
        }
        let mut scope = 1;
        if !sel.is_empty() {
            scopes.push(("The mods selected in the list".into(), sel.to_vec()));
            if prefer_selected || sel.len() > 1 {
                scope = scopes.len() - 1;
            }
        }
        let scopes = scopes.into_iter().map(|(l, ids)| { let s = modpack::pack_size(g, &ids); (l, ids, s) }).collect();
        let srv = g.spt.server_root_rel();
        let mut srv_choices = vec![(if srv.is_empty() { "user/mods  (same as mine)".to_string() } else { format!("{srv}/user/mods  (same as mine)") }, None)];
        for (name, label) in [("SPT_Runtime", "SPT_Runtime/user/mods"), ("SPT", "SPT/user/mods  (standard SPT 4)"), ("", "user/mods  (standard SPT 3.x)")] {
            if name != srv {
                srv_choices.push((label.to_string(), Some(name.to_string())));
            }
        }
        ExportDlg { uid: uid(), scopes, scope, title: if active.is_empty() { "My SPT mods".into() } else { active }, srv_choices, srv: 0,
                    mine: if srv.is_empty() { "user/mods at the top".into() } else { srv }, configs: true, profiles: true }
    }

    fn show(&mut self, ctx: &egui::Context) -> Out {
        let mut ok = false;
        let mut cancel = escape(ctx);
        let mut empty = false;
        modal(ctx, self.uid, 580.0, |ui| {
            ui.label(title("Export mod pack"));
            ui.add(egui::Label::new(muted(format!("Makes a .zip laid out like your SPT folder (BepInEx/ and {}/…). A friend can unzip it straight into their SPT folder, or import it with this app, which also restores versions, on/off state and profiles.",
                if self.mine.contains(' ') { "user" } else { &self.mine }))).wrap());
            ui.add_space(10.0);
            for (i, (label, ids, _)) in self.scopes.iter().enumerate() {
                ui.radio_value(&mut self.scope, i, format!("{label}  ({})", ids.len()));
            }
            ui.add_space(8.0);
            egui::Grid::new("exp").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.label(muted("Pack name"));
                ui.add(egui::TextEdit::singleline(&mut self.title).desired_width(300.0));
                ui.end_row();
                ui.label(muted("Server mods go in"));
                egui::ComboBox::from_id_salt("srvf").width(300.0).selected_text(self.srv_choices[self.srv].0.clone()).show_ui(ui, |ui| {
                    for (i, (l, _)) in self.srv_choices.iter().enumerate() {
                        ui.selectable_value(&mut self.srv, i, l.as_str());
                    }
                }).response.on_hover_text(format!("Match your friend's SPT folder. Yours is {}. (Importing with the app sorts this out automatically either way.)", self.mine));
                ui.end_row();
            });
            ui.add_space(6.0);
            ui.checkbox(&mut self.configs, "Include mod settings (BepInEx/config)");
            ui.checkbox(&mut self.profiles, "Include my profiles");
            let (_, ids, (size, files)) = &self.scopes[self.scope];
            ui.add_space(4.0);
            ui.label(small(format!("{} mods · {files} files · about {} before compression", ids.len(), human_size(*size))));
            match button_row(ui, &[("Export…", true), ("Cancel", false)]) {
                Some(0) => ok = true,
                Some(_) => cancel = true,
                None => {}
            }
        });
        if ok {
            let ids = self.scopes[self.scope].1.clone();
            if ids.is_empty() {
                empty = true;
            } else {
                let opts = modpack::ExportOptions {
                    title: if self.title.trim().is_empty() { "My SPT mods".into() } else { self.title.trim().to_string() },
                    include_profiles: self.profiles,
                    include_configs: self.configs,
                    server_folder: self.srv_choices[self.srv].1.clone(),
                };
                return Out::Close(Some(Box::new(move |app: &mut App| app.export_pack_to(ids, opts))));
            }
        }
        if empty {
            return Out::Close(Some(Box::new(|app: &mut App| app.info("Nothing to export", "There are no mods in that selection."))));
        }
        if cancel {
            return Out::Close(None);
        }
        Out::Keep
    }
}

// ------------------------------------------------------------------ Settings
pub struct SettingsDlg {
    uid: u64,
    wine_command: String,
    wine_prefix: String,
    spt_version: String,
    server_command: String,
    game_command: String,
    ui_scale: String,
    play_wait: String,
    terminal: String,
    keep: bool,
    confirm_uninstall: bool,
    in_term: bool,
    ask_install: bool,
    autosave: bool,
    found_version: String,
    server_hint: String,
    game_hint: String,
    term_hint: String,
    menu_installed: bool,
    check_updates: bool,
    menu_msg: String,
    error: String,
}

impl SettingsDlg {
    pub fn new(cfg: &AppConfig, g: Option<&ModManager>) -> Self {
        let (found_version, server_hint, game_hint) = match g {
            Some(g) => {
                let (v, src) = g.spt.detected_version_info();
                let fv = if v.is_empty() { "Couldn't detect it automatically.".to_string() } else { format!("Detected {v} (from {src}).") };
                let hint = |which: runner::Which| {
                    let used = runner::find_script(&g.spt, which).or_else(|| if which == runner::Which::Server { g.spt.server_exe() } else { g.spt.launcher_exe() });
                    match used { Some(p) => format!("Leave empty to use: {}", p.display()), None => "Nothing found to run automatically.".into() }
                };
                (fv, hint(runner::Which::Server), hint(runner::Which::Game))
            }
            None => (String::new(), String::new(), String::new()),
        };
        let term_hint = if IS_WINDOWS { String::new() } else {
            match runner::find_terminal(&cfg.terminal) {
                Some(t) => format!("Detected: {}", t[0]),
                None => "No terminal found — output goes to a log file.".into(),
            }
        };
        SettingsDlg {
            uid: uid(),
            wine_command: cfg.wine_command.clone(), wine_prefix: cfg.wine_prefix.clone(), spt_version: cfg.spt_version.clone(),
            server_command: cfg.server_command.clone(), game_command: cfg.game_command.clone(), ui_scale: cfg.ui_scale.to_string(),
            play_wait: cfg.play_wait_seconds.to_string(), terminal: cfg.terminal.clone(), keep: cfg.keep_configs,
            confirm_uninstall: cfg.confirm_uninstall, in_term: cfg.server_in_terminal, ask_install: cfg.confirm_installs,
            autosave: cfg.autosave_profile, found_version, server_hint, game_hint, term_hint, error: String::new(),
            menu_installed: !IS_WINDOWS && ctmm::desktop::is_installed(), menu_msg: String::new(),
            check_updates: cfg.check_app_updates,
        }
    }

    fn show(&mut self, ctx: &egui::Context) -> Out {
        let mut save = false;
        let mut cancel = escape(ctx);
        modal(ctx, self.uid, 680.0, |ui| {
            ui.label(title("Settings"));
            ui.add_space(8.0);
            egui::ScrollArea::vertical().max_height(max_body_height(ctx)).auto_shrink([false, true]).show(ui, |ui| {
                egui::Grid::new("settings").num_columns(2).spacing([14.0, 4.0]).show(ui, |ui| {
                    let field = |ui: &mut egui::Ui, label: &str, v: &mut String, hint: &str| {
                        ui.label(label);
                        ui.add(egui::TextEdit::singleline(v).desired_width(420.0));
                        ui.end_row();
                        if !hint.is_empty() {
                            ui.label("");
                            ui.add(egui::Label::new(small(hint)).wrap());
                            ui.end_row();
                        }
                    };
                    if !IS_WINDOWS {
                        field(ui, "Wine / Proton runner", &mut self.wine_command, "Used to run SPT's .exe files, e.g. `wine`, `umu-run` or a full path to a Proton wine binary.");
                        field(ui, "WINEPREFIX", &mut self.wine_prefix, "Optional. The Wine prefix SPT was installed in, e.g. ~/Games/spt/prefix");
                    }
                    field(ui, "SPT version", &mut self.spt_version, &format!("Leave empty to detect automatically; used to show compatible mods on the Forge. {}", self.found_version));
                    field(ui, "Custom server command", &mut self.server_command, &format!("Optional; overrides the default. Placeholders: {{exe}} {{game_dir}} {{server_dir}}. {}", self.server_hint));
                    field(ui, "Custom launcher command", &mut self.game_command, &format!("Optional; overrides the default (e.g. a Lutris command: lutris lutris:rungameid/3). {}", self.game_hint));
                    field(ui, "UI scale (%)", &mut self.ui_scale, "100 = normal. Try 125–175 on high-resolution (4K) screens.");
                    field(ui, "PLAY: max wait (s)", &mut self.play_wait, "PLAY opens the launcher as soon as the server answers, or after this many seconds at most.");
                    if !IS_WINDOWS {
                        field(ui, "Terminal program", &mut self.terminal, &format!("Empty = auto (konsole, gnome-terminal, kitty, alacritty, …). Or e.g. `kitty` or `alacritty -e`. {}", self.term_hint));
                    }
                });
                ui.add_space(10.0);
                ui.checkbox(&mut self.ask_install, "Review each mod before installing (off = only when something looks unusual)");
                ui.checkbox(&mut self.autosave, "Auto-save the active profile when mods are turned on/off");
                if !IS_WINDOWS {
                    ui.checkbox(&mut self.in_term, "Show the server's output in a terminal window");
                }
                ui.checkbox(&mut self.keep, "Keep existing config files when updating mods");
                ui.checkbox(&mut self.confirm_uninstall, "Ask before uninstalling");
                ui.checkbox(&mut self.check_updates, "Check for new versions of CTMM on start")
                    .on_hover_text(if APP_REPO.is_empty() { "Only programs downloaded from GitHub know where to look; this one was built locally." } else { "Looks at the latest release on GitHub" });
                if !IS_WINDOWS {
                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label("App menu");
                        let label = if self.menu_installed { "Update app-menu entry" } else { "Add CTMM to the app menu" };
                        if ui.button(label).on_hover_text("Adds CTMM to your app menu (Games) and puts an icon on your desktop").clicked() {
                            match ctmm::desktop::install() {
                                Ok(m) => { self.menu_msg = m; self.menu_installed = true; }
                                Err(e) => self.menu_msg = format!("Couldn't add it: {e}"),
                            }
                        }
                        if self.menu_installed && ui.button("Remove").clicked() {
                            self.menu_msg = ctmm::desktop::uninstall();
                            self.menu_installed = false;
                        }
                    });
                    if !self.menu_msg.is_empty() {
                        ui.add(egui::Label::new(small(&self.menu_msg)).wrap());
                    }
                }
                ui.add_space(8.0);
                ui.label(small(format!("{APP_NAME} v{APP_VERSION} · settings file: {}", AppConfig::path().display())));
            });
            if !self.error.is_empty() {
                ui.add_space(6.0);
                ui.label(RichText::new(&self.error).color(ERROR));
            }
            match button_row(ui, &[("Save", true), ("Cancel", false)]) {
                Some(0) => save = true,
                Some(_) => cancel = true,
                None => {}
            }
        });
        if save {
            let raw = self.spt_version.trim().to_string();
            let clean = clean_spt_version(&raw);
            if !raw.is_empty() && clean.is_empty() {
                self.error = format!("“{raw}” doesn't look like an SPT version. Use the form 4.1.6, or leave it empty to detect it automatically.");
                return Out::Keep;
            }
            let ui_scale = self.ui_scale.trim().trim_end_matches('%').parse::<i64>().map(|v| v.clamp(50, 300)).unwrap_or(100);
            let play_wait = self.play_wait.trim().parse::<i64>().map(|v| v.max(5)).unwrap_or(90);
            let s = std::mem::replace(self, SettingsDlg::new(&AppConfig::default(), None));
            return Out::Close(Some(Box::new(move |app: &mut App| {
                let c = &mut app.cfg;
                c.wine_command = s.wine_command.trim().to_string();
                c.wine_prefix = s.wine_prefix.trim().to_string();
                c.spt_version = clean;
                c.server_command = s.server_command.trim().to_string();
                c.game_command = s.game_command.trim().to_string();
                let scale_changed = c.ui_scale != ui_scale;
                c.ui_scale = ui_scale;
                c.play_wait_seconds = play_wait;
                c.terminal = s.terminal.trim().to_string();
                c.keep_configs = s.keep;
                c.confirm_uninstall = s.confirm_uninstall;
                c.server_in_terminal = s.in_term;
                c.confirm_installs = s.ask_install;
                c.autosave_profile = s.autosave;
                c.check_app_updates = s.check_updates;
                c.save();
                let v = c.spt_version.clone();
                if let Some(spt) = &app.spt {
                    spt.set_version_override(&v);
                }
                app.with_mgr(|g| g.spt.set_version_override(&v));
                app.forge_ui.versions_cache.clear();
                if scale_changed {
                    app.egui.set_zoom_factor(ui_scale as f32 / 100.0);
                }
                app.sync();
                app.log("Settings saved.", Level::Ok);
            })));
        }
        if cancel {
            return Out::Close(None);
        }
        Out::Keep
    }
}
