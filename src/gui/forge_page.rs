//! "Browse Forge": search sp-mod.com, pick a version, install with dependencies and add-ons.

use super::dialogs::{Ask, Dialog};
use super::theme::*;
use super::{App, ForgeJob};
use ctmm::forge::{self, ForgeAddon, ForgeMod, ForgeVersion};
use ctmm::manager::{find_installed_in, Mod};
use ctmm::util::*;
use egui::{RichText, Sense};
use egui_extras::{Column, TableBuilder};
use std::collections::{HashMap, HashSet};

const PER_PAGE: u32 = 30;

pub struct ForgeState {
    query: String,
    sort: usize,
    spt_pick: SptPick,
    spt_versions: Option<Vec<forge::SptVersion>>,
    spt_versions_loading: bool,
    fika: bool,
    results: Vec<ForgeMod>,
    page: u32,
    has_more: bool,
    total: u64,
    req: u64,
    loading: bool,
    info: String,
    searched: bool,
    pub versions_cache: HashMap<(u64, String), (Vec<ForgeVersion>, String)>,
    sel: Option<u64>,
    sel_versions: Vec<ForgeVersion>,
    ver_idx: usize,
    ver_note: String,
    ver_state: String,
    ver_req: u64,
    addons_cache: HashMap<u64, Vec<ForgeAddon>>,
    addons_loading: HashSet<u64>,
    inst_map: HashMap<u64, Option<String>>,
    inst_dirty: bool,
}

impl Default for ForgeState {
    fn default() -> Self {
        ForgeState {
            query: String::new(), sort: 0, spt_pick: SptPick::Mine, spt_versions: None, spt_versions_loading: false, fika: false, results: vec![], page: 1, has_more: false, total: 0,
            req: 0, loading: false, info: String::new(), searched: false, versions_cache: HashMap::new(), sel: None,
            sel_versions: vec![], ver_idx: 0, ver_note: String::new(), ver_state: String::new(), ver_req: 0,
            addons_cache: HashMap::new(), addons_loading: HashSet::new(), inst_map: HashMap::new(), inst_dirty: true,
        }
    }
}

impl ForgeState {
    /// Installed mods changed: recompute which results are installed.
    pub fn installed_changed(&mut self) {
        self.inst_dirty = true;
    }
}

fn date(iso: &str) -> String {
    if iso.is_empty() { "—".into() } else { iso.chars().take(10).collect() }
}

fn ver_label(v: &ForgeVersion) -> String {
    let spt = if v.constraint.is_empty() { "SPT ?".to_string() } else { format!("SPT {}", v.constraint) };
    format!("{}   ·   {spt}   ·   {}", v.version, human_size(v.size))
}

/// Which SPT version the Forge search is limited to.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SptPick {
    /// The SPT version of the selected folder (any version if it's unknown).
    Mine,
    Any,
    Version(String),
}

fn filter_version(app: &App) -> String {
    match &app.forge_ui.spt_pick {
        SptPick::Mine => app.snap.spt_version.clone(),
        SptPick::Any => String::new(),
        SptPick::Version(v) => v.clone(),
    }
}

/// Fetch the list of SPT versions once, for the version picker.
fn load_spt_versions(app: &mut App) {
    if app.forge_ui.spt_versions.is_some() || app.forge_ui.spt_versions_loading {
        return;
    }
    app.forge_ui.spt_versions_loading = true;
    app.net(forge::spt_versions, |app, vs| {
        app.forge_ui.spt_versions_loading = false;
        app.forge_ui.spt_versions = Some(vs);
    }, |app, e| {
        app.forge_ui.spt_versions_loading = false;
        app.forge_ui.spt_versions = Some(vec![]);
        app.log(format!("Forge: couldn't load the list of SPT versions: {e}"), Level::Warn);
    });
}

fn spt_pick_label(app: &App, pick: &SptPick) -> String {
    match pick {
        SptPick::Mine if app.snap.spt_version.is_empty() => "My SPT (unknown — any version)".into(),
        SptPick::Mine => format!("My SPT ({})", app.snap.spt_version),
        SptPick::Any => "Any SPT version".into(),
        SptPick::Version(v) => format!("SPT {v}"),
    }
}

/// Which installed mod each search result is. A mod installed by hand (not linked to the Forge yet) can
/// only be claimed by ONE result, so similar names don't all show as installed.
fn resolve_installed(app: &mut App) {
    let mods = &app.snap.mods;
    let st = &mut app.forge_ui;
    st.inst_map.clear();
    let mut claims: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, fm) in st.results.iter().enumerate() {
        let short = fm.short_name();
        let m = find_installed_in(mods, fm.id, &[&fm.name, &short]);
        st.inst_map.insert(fm.id, m.map(|m| m.id.clone()));
        if let Some(m) = m {
            if m.forge_id != fm.id {
                claims.entry(m.id.clone()).or_default().push(i);
            }
        }
    }
    for (mid, idxs) in claims {
        if idxs.len() < 2 {
            continue;
        }
        let Some(m) = mods.iter().find(|m| m.id == mid) else { continue };
        let best = *idxs.iter().max_by_key(|&&i| (norm_name(&st.results[i].name) == norm_name(&m.name), st.results[i].downloads)).unwrap();
        for i in idxs {
            if i != best {
                st.inst_map.insert(st.results[i].id, None);
            }
        }
    }
    st.inst_dirty = false;
}

fn installed<'a>(app: &'a App, fm_id: u64, names: &[&str]) -> Option<&'a Mod> {
    match app.forge_ui.inst_map.get(&fm_id) {
        Some(Some(id)) => app.snap.get(id),
        Some(None) => None,
        None => find_installed_in(&app.snap.mods, fm_id, names),
    }
}

fn installed_addon<'a>(app: &'a App, a: &ForgeAddon) -> Option<&'a Mod> {
    if let Some(m) = app.snap.mods.iter().find(|m| m.forge_addon_id == a.id) {
        return Some(m);
    }
    let n = norm_name(&a.name);
    app.snap.mods.iter().find(|m| !n.is_empty() && m.forge_id == 0 && m.forge_addon_id == 0 && norm_name(&m.name) == n)
}

pub fn search_for(app: &mut App, text: &str) {
    app.forge_ui.query = text.to_string();
    search(app);
}

fn search(app: &mut App) {
    let st = &mut app.forge_ui;
    st.req += 1;
    st.page = 1;
    st.results.clear();
    st.inst_map.clear();
    st.searched = true;
    fetch(app);
}

fn fetch(app: &mut App) {
    let st = &mut app.forge_ui;
    let (req, page) = (st.req, st.page);
    let query = st.query.trim().to_string();
    let sort = forge::SORTS[st.sort].1.map(str::to_string);
    let fika = st.fika;
    st.loading = true;
    st.info = "Searching the Forge…".into();
    let spt = filter_version(app);
    let spt2 = spt.clone();
    app.net(move || forge::search(&query, &spt, sort.as_deref(), page, PER_PAGE, fika), move |app, (mods, more, total)| {
        let st = &mut app.forge_ui;
        if req != st.req {
            return;
        }
        st.loading = false;
        let known: HashSet<u64> = st.results.iter().map(|m| m.id).collect();
        st.results.extend(mods.into_iter().filter(|m| !known.contains(&m.id)));
        st.has_more = more;
        st.total = total;
        st.info = if st.results.is_empty() {
            format!("No mods found.{}", if spt2.is_empty() { "" } else { " Try another SPT version, or “Any SPT version”." })
        } else {
            format!("Showing {} of {total} mods{}", st.results.len(), if spt2.is_empty() { String::new() } else { format!(" for SPT {spt2}") })
        };
        resolve_installed(app);
    }, move |app, e| {
        if req == app.forge_ui.req {
            app.forge_ui.loading = false;
            app.forge_ui.info = e.lines().next().unwrap_or("").to_string();
            app.log(format!("Forge: {e}"), Level::Error);
        }
    });
}

fn select(app: &mut App, id: u64) {
    let Some(fm) = app.forge_ui.results.iter().find(|m| m.id == id).cloned() else { return };
    let st = &mut app.forge_ui;
    st.sel = Some(id);
    st.sel_versions.clear();
    st.ver_idx = 0;
    st.ver_note.clear();
    st.ver_state = "Loading versions…".into();
    load_versions(app, &fm);
    load_addons(app, &fm);
}

fn load_versions(app: &mut App, fm: &ForgeMod) {
    app.forge_ui.ver_req += 1;
    let req = app.forge_ui.ver_req;
    let spt = filter_version(app);
    let key = (fm.id, spt.clone());
    if let Some((vs, note)) = app.forge_ui.versions_cache.get(&key).cloned() {
        got_versions(app, vs, note);
        return;
    }
    let id = fm.id;
    app.net(move || {
        let mut vs = forge::versions(id, &spt)?;
        let mut note = String::new();
        if vs.is_empty() && !spt.is_empty() {
            vs = forge::versions(id, "")?;
            note = format!("No version is marked compatible with SPT {spt} — showing all versions.");
        }
        Ok((vs, note))
    }, move |app, (vs, note)| {
        app.forge_ui.versions_cache.insert(key, (vs.clone(), note.clone()));
        if req == app.forge_ui.ver_req && app.forge_ui.sel == Some(id) {
            got_versions(app, vs, note);
        }
    }, move |app, e| {
        if req == app.forge_ui.ver_req {
            app.forge_ui.ver_state = "Couldn't load versions".into();
            app.log(format!("Forge: {e}"), Level::Error);
        }
    });
}

fn got_versions(app: &mut App, vs: Vec<ForgeVersion>, note: String) {
    let st = &mut app.forge_ui;
    st.ver_state = if vs.is_empty() { "No downloadable versions".into() } else { String::new() };
    st.sel_versions = vs;
    st.ver_idx = 0;
    st.ver_note = note;
}

fn load_addons(app: &mut App, fm: &ForgeMod) {
    let id = fm.id;
    if app.forge_ui.addons_cache.contains_key(&id) || !app.forge_ui.addons_loading.insert(id) {
        return;
    }
    app.net(move || forge::addons(id), move |app, res| {
        app.forge_ui.addons_loading.remove(&id);
        app.forge_ui.addons_cache.insert(id, res);
    }, move |app, _| {
        app.forge_ui.addons_loading.remove(&id);
        app.forge_ui.addons_cache.insert(id, vec![]);
    });
}

fn selected(app: &App) -> Option<(ForgeMod, Option<ForgeVersion>)> {
    let st = &app.forge_ui;
    let fm = st.results.iter().find(|m| Some(m.id) == st.sel)?.clone();
    Some((fm, st.sel_versions.get(st.ver_idx).cloned()))
}

pub fn page(app: &mut App, ui: &mut egui::Ui) {
    if !app.forge_ui.searched && app.mgr.is_some() {
        search(app);
    }
    load_spt_versions(app);
    if app.forge_ui.inst_dirty && !app.forge_ui.results.is_empty() {
        resolve_installed(app);
    }
    // header
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(title("Browse the Forge"));
            ui.label(muted("Search sp-mod.com and install mods — dependencies and add-ons included."));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            ui.hyperlink_to("sp-mod.com ↗", format!("{}/mods", forge::FORGE_SITE));
            if ui.button("Check for updates").on_hover_text("Look for newer Forge versions of the mods you have installed").clicked() {
                app.check_updates();
            }
        });
    });
    ui.add_space(8.0);
    // search row
    let mut go = false;
    ui.horizontal_wrapped(|ui| {
        let qw = (ui.available_width() * 0.3).clamp(160.0, 260.0);
        let r = ui.add(egui::TextEdit::singleline(&mut app.forge_ui.query).hint_text("Search the Forge…").desired_width(qw));
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            go = true;
        }
        if accent_button(ui, "Search", true).clicked() {
            go = true;
        }
        ui.add_space(4.0);
        let before = app.forge_ui.sort;
        egui::ComboBox::from_id_salt("fsort").width(140.0).selected_text(forge::SORTS[app.forge_ui.sort].0).show_ui(ui, |ui| {
            for (i, (l, _)) in forge::SORTS.iter().enumerate() {
                ui.selectable_value(&mut app.forge_ui.sort, i, *l);
            }
        });
        if before != app.forge_ui.sort {
            go = true;
        }
        ui.add_space(4.0);
        let before = app.forge_ui.spt_pick.clone();
        let mut pick = before.clone();
        let mine = app.snap.spt_version.clone();
        let list = app.forge_ui.spt_versions.clone();
        let loading = app.forge_ui.spt_versions_loading;
        let shown = spt_pick_label(app, &before);
        let (mine_label, any_label) = (spt_pick_label(app, &SptPick::Mine), spt_pick_label(app, &SptPick::Any));
        egui::ComboBox::from_id_salt("fspt").width(170.0).selected_text(shown).height(420.0).show_ui(ui, |ui| {
            ui.selectable_value(&mut pick, SptPick::Mine, mine_label);
            ui.selectable_value(&mut pick, SptPick::Any, any_label);
            ui.separator();
            match &list {
                None if loading => { ui.label(small("Loading SPT versions…")); }
                None => {}
                Some(vs) if vs.is_empty() => { ui.label(small("Couldn't load the SPT versions")); }
                Some(vs) => {
                    for v in vs {
                        let yours = if v.version == mine { "  · yours" } else { "" };
                        let text = format!("SPT {}   ({} mods){yours}", v.version, human_count(v.mod_count));
                        ui.selectable_value(&mut pick, SptPick::Version(v.version.clone()), text);
                    }
                }
            }
        }).response.on_hover_text("Show only mods marked as working with this SPT version");
        if pick != before {
            app.forge_ui.spt_pick = pick;
            app.forge_ui.sel = None; // its version list was for the old SPT version
            go = true;
        }
        if ui.checkbox(&mut app.forge_ui.fika, "Fika only").changed() {
            go = true;
        }
    });
    if go {
        search(app);
    }
    ui.horizontal(|ui| {
        if app.forge_ui.loading {
            ui.add(egui::Spinner::new().size(12.0).color(ACCENT));
        }
        ui.label(small(app.forge_ui.info.clone()));
    });
    ui.add_space(4.0);
    if app.mgr.is_none() {
        ui.label(muted("Choose your SPT folder first (bottom left) — installs go there."));
    }
    let mut acts: Vec<FAct> = vec![];
    let dw = (ui.available_width() * 0.38).clamp(300.0, 460.0);
    let dmax = (ui.available_width() * 0.5).max(290.0);
    egui::Panel::right("forge_details").resizable(true).default_size(dw).size_range(280.0..=dmax).show_separator_line(false)
        .frame(egui::Frame::new().inner_margin(egui::Margin { left: 12, right: 0, top: 0, bottom: 0 }))
        .show(ui, |ui| {
            card().show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                details(app, ui, &mut acts);
            });
        });
    egui::CentralPanel::no_frame().show(ui, |ui| results(app, ui, &mut acts));
    for a in acts {
        match a {
            FAct::Select(id) => select(app, id),
            FAct::More => {
                if app.forge_ui.has_more && !app.forge_ui.loading {
                    app.forge_ui.page += 1;
                    fetch(app);
                }
            }
            FAct::Install => install(app),
            FAct::InstallAddon(a) => install_addon(app, a),
            FAct::OpenPage(url) => {
                let _ = open_url(&url);
            }
        }
    }
}

enum FAct {
    Select(u64),
    More,
    Install,
    InstallAddon(ForgeAddon),
    OpenPage(String),
}

fn results(app: &mut App, ui: &mut egui::Ui, acts: &mut Vec<FAct>) {
    let rows = app.forge_ui.results.clone();
    if rows.is_empty() {
        return;
    }
    let sel = app.forge_ui.sel;
    let has_more = app.forge_ui.has_more;
    let n = rows.len() + usize::from(has_more);
    TableBuilder::new(ui).striped(true).sense(Sense::click()).resizable(false)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::remainder().at_least(160.0).clip(true))
        .column(Column::initial(110.0).clip(true))
        .column(Column::exact(80.0))
        .column(Column::exact(88.0))
        .column(Column::exact(96.0).clip(true))
        .auto_shrink([false, false])
        .header(26.0, |mut h| {
            for l in ["Mod", "Author", "Downloads", "Updated", "Installed"] {
                h.col(|ui| { ui.label(RichText::new(l).color(MUTED).size(12.5).family(bold_family())); });
            }
        })
        .body(|body| {
            body.rows(30.0, n, |mut row| {
                let i = row.index();
                if i >= rows.len() {
                    row.col(|ui| {
                        if ui.button("Load more…").clicked() {
                            acts.push(FAct::More);
                        }
                    });
                    for _ in 0..4 {
                        row.col(|_| {});
                    }
                    return;
                }
                let fm = &rows[i];
                row.set_selected(sel == Some(fm.id));
                let short = fm.short_name();
                let inst = installed(app, fm.id, &[&fm.name, &short]);
                row.col(|ui| {
                    let mut t = RichText::new(format!("{}{}", if fm.featured { "★ " } else { "" }, fm.name));
                    if inst.is_some() {
                        t = t.color(OK);
                    } else if fm.featured {
                        t = t.color(ACCENT_HI);
                    }
                    ui.add(egui::Label::new(t).truncate());
                });
                row.col(|ui| { ui.add(egui::Label::new(RichText::new(&fm.author).color(MUTED).size(13.0)).truncate()); });
                row.col(|ui| { ui.label(RichText::new(human_count(fm.downloads)).color(MUTED).size(13.0)); });
                row.col(|ui| { ui.label(RichText::new(date(&fm.updated_at)).color(MUTED).size(13.0)); });
                row.col(|ui| {
                    if let Some(m) = inst {
                        let v = if m.version.is_empty() { "yes".to_string() } else { m.version.clone() };
                        ui.label(RichText::new(format!("✓ {v}{}", if m.enabled { "" } else { " (off)" })).color(OK).size(13.0));
                    }
                });
                if row.response().clicked() {
                    acts.push(FAct::Select(fm.id));
                }
            });
        });
}

fn details(app: &mut App, ui: &mut egui::Ui, acts: &mut Vec<FAct>) {
    let Some((fm, ver)) = selected(app) else {
        ui.label(section("Details"));
        ui.add_space(6.0);
        ui.add(egui::Label::new(muted("Pick a mod on the left to see its versions, requirements and add-ons, and install it.")).wrap());
        return;
    };
    let short = fm.short_name();
    let inst = installed(app, fm.id, &[&fm.name, &short]).cloned();
    // action row
    ui.horizontal_wrapped(|ui| {
        let st = &mut app.forge_ui;
        if st.sel_versions.is_empty() {
            ui.add_enabled(false, egui::Button::new(st.ver_state.clone()));
        } else {
            let cur = ver_label(&st.sel_versions[st.ver_idx]);
            egui::ComboBox::from_id_salt("fver").width(230.0).selected_text(cur).show_ui(ui, |ui| {
                for (i, v) in st.sel_versions.iter().enumerate() {
                    ui.selectable_value(&mut st.ver_idx, i, ver_label(v));
                }
            });
        }
        let label = match (&inst, &ver) {
            (Some(m), Some(v)) if m.version == v.version => "Reinstall".to_string(),
            (Some(_), Some(v)) => format!("Update to {}", v.version),
            _ => "Install".to_string(),
        };
        if accent_button(ui, &label, ver.is_some() && app.mgr.is_some()).clicked() {
            acts.push(FAct::Install);
        }
        if ui.button("Mod page ↗").clicked() {
            acts.push(FAct::OpenPage(fm.detail_url.clone()));
        }
    });
    ui.add_space(8.0);
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.add(egui::Label::new(RichText::new(&fm.name).family(bold_family()).size(17.0)).wrap());
        let by = if fm.authors.is_empty() { fm.author.clone() } else { format!("{} (with {})", fm.author, fm.authors.join(", ")) };
        if !by.is_empty() {
            ui.label(muted(format!("by {by}")));
        }
        if !fm.teaser.is_empty() {
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(&fm.teaser).size(13.5)).wrap());
        }
        ui.add_space(4.0);
        ui.label(small(format!("⬇ {} downloads   ★ {}   Updated {}   Fika: {}", human_count(fm.downloads), fm.favourites, date(&fm.updated_at), if fm.fika { "yes" } else { "no / unknown" })));
        if fm.cheat_notice {
            ui.label(RichText::new("⚠ The Forge marks this mod as cheat-like.").color(WARN));
        }
        if fm.contains_ads {
            ui.label(RichText::new("⚠ Contains ads.").color(WARN));
        }
        if let Some(m) = &inst {
            ui.add_space(4.0);
            ui.label(RichText::new(format!("Installed: {} {}{}", m.name, m.version, if m.enabled { "" } else { ", disabled" })).color(OK));
        }
        // add-ons (near the top: easy to find)
        match app.forge_ui.addons_cache.get(&fm.id).cloned() {
            None => {
                ui.add_space(8.0);
                ui.label(bold("Add-ons"));
                ui.label(small("loading…"));
            }
            Some(adds) if !adds.is_empty() => {
                ui.add_space(10.0);
                ui.label(bold(format!("Add-ons ({})", adds.len())));
                ui.add(egui::Label::new(small("Extras for this mod (presets, configs, compatibility). They install next to it — the main mod is never replaced.")).wrap());
                ui.add_space(2.0);
                for a in adds {
                    let have = installed_addon(app, &a).cloned();
                    ui.horizontal(|ui| {
                        let tip = format!("{}\n\nby {} · {} downloads{}", a.teaser, a.author, human_count(a.downloads), if have.is_some() { "\n\nClick to reinstall / update it." } else { "" });
                        let b = match &have {
                            Some(h) => ui.button(RichText::new(format!("✓ {}", if h.version.is_empty() { "Installed".into() } else { h.version.clone() })).color(OK).size(12.5)),
                            None => ui.button(RichText::new("Install").size(12.5)),
                        }.on_hover_text(tip);
                        if b.clicked() {
                            acts.push(FAct::InstallAddon(a.clone()));
                        }
                        ui.add(egui::Label::new(RichText::new(&a.name).color(if have.is_some() { OK } else { FG })).truncate());
                    });
                }
            }
            _ => {}
        }
        let note = app.forge_ui.ver_note.clone();
        if !note.is_empty() {
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(format!("⚠ {note}")).color(WARN)).wrap());
        }
        if let Some(v) = &ver {
            ui.add_space(10.0);
            ui.label(bold(format!("Version {}", v.version)));
            ui.label(small(format!("For SPT {}  ·  {}  ·  Fika: {}  ·  Released {}", if v.constraint.is_empty() { "?" } else { &v.constraint }, human_size(v.size), v.fika, date(&v.published_at))));
            if !v.dependencies.is_empty() {
                ui.add_space(8.0);
                ui.label(bold("Requires"));
                for d in &v.dependencies {
                    let ds = d.short_name();
                    match installed(app, d.mod_id, &[&d.name, &ds]) {
                        Some(h) => { ui.label(RichText::new(format!("  ✓ {} — installed {}", d.name, h.version)).color(OK)); }
                        None => {
                            let best = d.best().map(|b| b.version.clone()).unwrap_or_else(|| "no compatible version".into());
                            ui.add(egui::Label::new(RichText::new(format!("  • {} {best} — will be offered on install", d.name)).color(WARN)).wrap());
                        }
                    }
                }
            }
            if !v.changelog.is_empty() {
                ui.add_space(8.0);
                ui.label(bold("Changes"));
                let text: String = if v.changelog.chars().count() > 2500 { v.changelog.chars().take(2500).collect::<String>() + " …" } else { v.changelog.clone() };
                ui.add(egui::Label::new(RichText::new(text).size(12.5).color(MUTED)).wrap());
            }
        }
    });
}

fn install(app: &mut App) {
    let Some((fm, Some(ver))) = selected(app) else { return };
    if !app.require_mgr() {
        return;
    }
    let short = fm.short_name();
    let inst = installed(app, fm.id, &[&fm.name, &short]).cloned();
    let main = ForgeJob { mod_id: fm.id, addon_id: 0, parent_forge_id: 0, parent_name: String::new(), name: inst.as_ref().map(|m| m.name.clone()).unwrap_or(short.clone()),
        author: fm.author.clone(), url: fm.detail_url.clone(), version: ver.clone(), auto: false };
    let mut missing = vec![];
    let mut unresolved = vec![];
    for d in &ver.dependencies {
        let ds = d.short_name();
        if find_installed_in(&app.snap.mods, d.mod_id, &[&d.name, &ds]).is_some() {
            continue;
        }
        if d.best().is_some() { missing.push(d.clone()) } else { unresolved.push(d.clone()) }
    }
    let auto = !app.cfg.confirm_installs;
    let dep_jobs: Vec<ForgeJob> = missing.iter().map(|d| ForgeJob {
        mod_id: d.mod_id, addon_id: 0, parent_forge_id: 0, parent_name: String::new(), name: d.short_name(), author: String::new(),
        url: if d.detail_url.is_empty() { format!("{}/mod/{}", forge::FORGE_SITE, d.mod_id) } else { d.detail_url.clone() },
        version: d.best().cloned().unwrap_or_default(), auto: false,
    }).collect();
    let queue = |app: &mut App, jobs: Vec<ForgeJob>| {
        app.log(format!("Queued {} from the Forge.", jobs.iter().map(|j| j.name.as_str()).collect::<Vec<_>>().join(", ")), Level::Info);
        app.queue_forge(jobs);
    };
    if auto || (missing.is_empty() && unresolved.is_empty()) {
        if !missing.is_empty() {
            app.log(format!("Also installing required mods: {}.", missing.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(", ")), Level::Info);
        }
        if !unresolved.is_empty() {
            app.log(format!("Couldn't find compatible versions of: {} — install them yourself.", unresolved.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(", ")), Level::Warn);
        }
        let jobs = dep_jobs.into_iter().chain([main]).collect();
        queue(app, jobs);
        return;
    }
    let lines = missing.iter().map(|d| format!("• {} {}", d.name, d.best().map(|b| b.version.as_str()).unwrap_or(""))).collect::<Vec<_>>().join("\n");
    let bad = unresolved.iter().map(|d| format!("• {} (no compatible version found — install it yourself)", d.name)).collect::<Vec<_>>().join("\n");
    let msg = format!("{short} {} needs:\n\n{lines}{}", ver.version, if bad.is_empty() { String::new() } else { format!("\n{bad}") });
    if !missing.is_empty() {
        let main2 = main.clone();
        app.dialogs.push(Dialog::Ask(Ask::question("Required mods", format!("{msg}\n\nInstall the missing mods too?"))
            .button("Install all", true, move |app| queue(app, dep_jobs.into_iter().chain([main]).collect()))
            .button(&format!("Only {short}"), false, move |app| queue(app, vec![main2]))
            .cancel("Cancel")));
    } else {
        app.dialogs.push(Dialog::Ask(Ask::warn("Required mods", msg).button("Install anyway", true, move |app| queue(app, vec![main])).cancel("Cancel")));
    }
}

fn install_addon(app: &mut App, a: ForgeAddon) {
    let Some((fm, ver)) = selected(app) else { return };
    if !app.require_mgr() {
        return;
    }
    let short = fm.short_name();
    let parent = installed(app, fm.id, &[&fm.name, &short]).cloned();
    let (short0, aname, fm_id, fm_author, fm_url) = (short.clone(), a.name.clone(), fm.id, fm.author.clone(), fm.detail_url.clone());
    let parent_name = parent.as_ref().map(|p| p.name.clone()).unwrap_or_else(|| short.clone());
    let go = move |app: &mut App, main_job: Option<ForgeJob>, parent_version: String| {
        app.log(format!("Looking up versions of {}…", a.name), Level::Info);
        let aid = a.id;
        app.net(move || forge::addon_versions(aid), move |app, vs| {
            let (best, ok) = forge::best_addon_version(&vs, &parent_version);
            let Some(best) = best else {
                return app.info("No versions", format!("“{}” has no downloadable versions.", a.name));
            };
            let job = ForgeJob { mod_id: 0, addon_id: a.id, parent_forge_id: fm.id, parent_name: parent_name.clone(), name: a.name.clone(), author: a.author.clone(),
                url: a.detail_url.clone(), version: best.clone(), auto: false };
            let jobs: Vec<ForgeJob> = main_job.into_iter().chain([job]).collect();
            let q = {
                let name = a.name.clone();
                let short = short.clone();
                let v = best.version.clone();
                move |app: &mut App| {
                    app.log(format!("Queued add-on {name} {v} for {short}."), Level::Info);
                    app.queue_forge(jobs);
                }
            };
            if ok {
                q(app);
            } else {
                let text = format!("No version of “{}” is marked for {short} {parent_version}.\n\nInstall the newest one ({}, made for {short} {}) anyway?",
                    a.name, best.version, if best.constraint.is_empty() { "?" } else { &best.constraint });
                app.dialogs.push(Dialog::Ask(Ask::question("Add-on version", text).button("Install anyway", true, q).cancel("Cancel")));
            }
        }, |app, e| app.error("Forge", e));
    };
    match parent {
        Some(p) => go(app, None, p.version.clone()),
        None => {
            let Some(ver) = ver else {
                return app.info("Install the mod first", format!("Install {short0} first."));
            };
            let main = ForgeJob { mod_id: fm_id, addon_id: 0, parent_forge_id: 0, parent_name: String::new(), name: short0.clone(), author: fm_author,
                url: fm_url, version: ver.clone(), auto: false };
            let text = format!("“{aname}” is an add-on for {short0}, which isn't installed.\n\nInstall {short0} {} first, then the add-on?", ver.version);
            let v = ver.version.clone();
            app.dialogs.push(Dialog::Ask(Ask::question("Install the main mod?", text).button("Install both", true, move |app| go(app, Some(main), v)).cancel("Cancel")));
        }
    }
}
