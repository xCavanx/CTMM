//! The "Mods" page: installed mods, profiles, add/enable/disable/uninstall.

use super::dialogs::{self, Ask, Dialog, Prompt};
use super::theme::*;
use super::{lock, App, ForgeJob, Page};
use ctmm::forge;
use ctmm::manager::Mod;
use ctmm::util::*;
use egui::{Key, Modifiers, RichText, Sense};
use egui_extras::{Column, TableBuilder};
use std::path::PathBuf;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Client,
    Server,
    Off,
    Updates,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Col {
    Status,
    #[default]
    Name,
    Version,
    Type,
    Source,
}

#[derive(Default)]
pub struct ModsState {
    pub search: String,
    pub filter: Filter,
    pub sort: Col,
    pub rev: bool,
    pub selected: Vec<String>,
    anchor: Option<String>,
    scroll_to: Option<String>,
}

impl ModsState {
    pub fn select_only(&mut self, id: &str) {
        self.selected = vec![id.to_string()];
        self.anchor = Some(id.to_string());
        self.scroll_to = Some(id.to_string());
    }
    fn is_sel(&self, id: &str) -> bool {
        self.selected.iter().any(|s| s == id)
    }
}

enum Act {
    Click(String, Modifiers),
    Toggle(String),
    Enable(bool),
    EnableAll(bool),
    Rename,
    Combine,
    OpenLocation,
    Update,
    OpenForge,
    Uninstall,
    Sort(Col),
}

fn source_label(m: &Mod) -> &'static str {
    if m.forge_id != 0 || m.forge_addon_id != 0 {
        "Forge"
    } else if m.source == "installed" {
        "Manager"
    } else {
        "Detected"
    }
}

/// Mods matching the search and filter, sorted.
fn filtered(app: &App) -> Vec<&Mod> {
    let st = &app.mods_ui;
    let q = st.search.trim().to_lowercase();
    let snap = &app.snap;
    let mut out: Vec<&Mod> = snap.mods.iter().filter(|m| {
        let kind = snap.kind(&m.id);
        if !q.is_empty() && !m.name.to_lowercase().contains(&q) && !m.author.to_lowercase().contains(&q) {
            return false;
        }
        match st.filter {
            Filter::All => true,
            Filter::Client => kind == "Client" || kind == "Client + Server",
            Filter::Server => kind == "Server" || kind == "Client + Server",
            Filter::Off => !m.enabled,
            Filter::Updates => app.updates.contains_key(&m.id),
        }
    }).collect();
    match st.sort {
        Col::Status => out.sort_by_key(|m| (!m.enabled, m.name.to_lowercase())),
        Col::Name => out.sort_by_key(|m| m.name.to_lowercase()),
        Col::Version => out.sort_by(|a, b| a.version.cmp(&b.version)),
        Col::Type => out.sort_by_key(|m| (snap.kind(&m.id), m.name.to_lowercase())),
        Col::Source => out.sort_by_key(|m| (source_label(m), m.name.to_lowercase())),
    }
    if st.rev {
        out.reverse();
    }
    out
}

/// Main mods, each followed by its add-ons (indented).
fn ordered(app: &App) -> Vec<(&Mod, bool)> {
    let shown = filtered(app);
    let visible: std::collections::HashSet<&str> = shown.iter().map(|m| m.id.as_str()).collect();
    let mut out = vec![];
    for m in shown.iter().filter(|m| m.parent_id.is_empty() || !visible.contains(m.parent_id.as_str())) {
        out.push((*m, false));
        for k in shown.iter().filter(|k| k.parent_id == m.id) {
            out.push((*k, true));
        }
    }
    out
}

fn selected_mods(app: &App) -> Vec<Mod> {
    app.mods_ui.selected.iter().filter_map(|i| app.snap.get(i).cloned()).collect()
}

pub fn page(app: &mut App, ui: &mut egui::Ui) {
    header(app, ui);
    if app.mgr.is_none() {
        ui.add_space(60.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Choose your SPT folder to get started").size(18.0).color(FG));
            ui.add_space(6.0);
            ui.label(muted("The folder that has BepInEx and the SPT server (user/mods or SPT/user/mods)."));
            ui.add_space(12.0);
            if accent_button(ui, "Choose SPT folder…", true).clicked() {
                app.choose_game_dir();
            }
        });
        return;
    }
    ui.add_space(8.0);
    tools(app, ui);
    ui.add_space(6.0);
    selection_bar(app, ui);
    ui.add_space(6.0);
    let mut acts: Vec<Act> = vec![];
    let dw = (ui.available_width() * 0.3).clamp(250.0, 360.0);
    let dmax = (ui.available_width() * 0.45).max(240.0);
    egui::Panel::right("mod_details").resizable(true).default_size(dw).size_range(230.0..=dmax).show_separator_line(false)
        .frame(egui::Frame::new().inner_margin(egui::Margin { left: 12, right: 0, top: 0, bottom: 0 }))
        .show(ui, |ui| {
            card().show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                details(app, ui, &mut acts);
            });
        });
    egui::CentralPanel::no_frame().show(ui, |ui| {
        table(app, ui, &mut acts);
    });
    keys(app, ui, &mut acts);
    for a in acts {
        apply(app, a);
    }
}

fn header(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(title("Mods"));
            let mods = &app.snap.mods;
            let sub = if app.mgr.is_none() {
                "Choose your SPT folder to get started".to_string()
            } else {
                let en = mods.iter().filter(|m| m.enabled).count();
                let ups = mods.iter().filter(|m| app.updates.contains_key(&m.id)).count();
                format!("{} installed  ·  {en} on  ·  {} off{}", mods.len(), mods.len() - en, if ups > 0 { format!("  ·  {ups} update(s)") } else { String::new() })
            };
            ui.label(muted(sub));
        });
        if app.mgr.is_some() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| profile_bar(app, ui));
        }
    });
}

fn profile_bar(app: &mut App, ui: &mut egui::Ui) {
    ui.vertical(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let r = ui.menu_button(RichText::new("⋯").size(16.0), |ui| {
                ui.set_min_width(220.0);
                let has_active = !app.snap.active.is_empty();
                if ui.add(egui::Button::new("Save now").shortcut_text("Ctrl+S")).clicked() {
                    app.save_profile();
                }
                if ui.button("Save as new profile…").clicked() {
                    app.save_profile_as();
                }
                if ui.add_enabled(has_active, egui::Button::new("Rename…")).clicked() {
                    app.rename_profile();
                }
                if ui.add_enabled(has_active, egui::Button::new("Delete")).clicked() {
                    app.delete_profile();
                }
                ui.separator();
                let mut auto = app.cfg.autosave_profile;
                if ui.checkbox(&mut auto, "Auto-save changes").clicked() {
                    app.toggle_autosave();
                }
                ui.separator();
                if ui.button("Export as mod list…").clicked() {
                    app.export_list();
                }
                if ui.button("Import mod list…").clicked() {
                    app.import_list();
                }
                if ui.button("Copy as text").clicked() {
                    app.copy_mod_list();
                }
            });
            r.response.on_hover_text("Profile options");
            if ui.button("+ New").on_hover_text("Save the mods that are on now as a new profile").clicked() {
                app.save_profile_as();
            }
            let active = app.snap.active.clone();
            let mut names: Vec<String> = app.snap.presets.keys().cloned().collect();
            names.sort_by_key(|n| n.to_lowercase());
            let shown = if active.is_empty() { "— no profile —".to_string() } else { active.clone() };
            let mut pick: Option<String> = None;
            egui::ComboBox::from_id_salt("profile").width(190.0).selected_text(RichText::new(shown).color(if active.is_empty() { MUTED } else { FG }))
                .show_ui(ui, |ui| {
                    if names.is_empty() {
                        ui.label(muted("No profiles yet — click + New"));
                    }
                    for n in &names {
                        let count = app.snap.presets.get(n).map(|v| v.len()).unwrap_or(0);
                        if ui.selectable_label(*n == active, format!("{n}   ({count})")).clicked() {
                            pick = Some(n.clone());
                        }
                    }
                });
            ui.label(muted("Profile"));
            if let Some(n) = pick {
                app.switch_profile(n);
            }
        });
        let n = app.snap.presets.get(&app.snap.active).map(|v| v.len()).unwrap_or(0);
        let s = if n != 1 { "s" } else { "" };
        let (text, color) = if app.snap.presets.is_empty() {
            ("Save a profile to switch between mod setups".to_string(), MUTED)
        } else if app.snap.active.is_empty() {
            ("Pick a profile, or click + New".to_string(), MUTED)
        } else if app.cfg.autosave_profile {
            (format!("✓ Auto-saving · {n} mod{s} enabled"), OK)
        } else if app.snap.dirty {
            (format!("● Unsaved changes ({}) — Save now to keep them", app.snap.changes), WARN)
        } else {
            (format!("✓ Saved · {n} mod{s} enabled"), OK)
        };
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(text).color(color).size(12.5));
        });
    });
}

fn tools(app: &mut App, ui: &mut egui::Ui) {
    // buttons on the right first; search and filters wrap into the space that's left
    let w = ui.available_width();
    ui.allocate_ui_with_layout(egui::vec2(w, 30.0), egui::Layout::right_to_left(egui::Align::Min), |ui| {
        ui.menu_button("▾", |ui| {
            ui.set_min_width(240.0);
            if ui.button("Mod archives (.zip / .7z / .rar)…").clicked() {
                app.install_files();
            }
            if ui.button("Extracted mod folder…").clicked() {
                app.install_folder();
            }
            ui.separator();
            if ui.button("Mod pack (.zip from this app)…").clicked() {
                app.import_pack();
            }
            if ui.button("Mod list (.json) — download from the Forge…").clicked() {
                app.import_list();
            }
            ui.separator();
            if ui.button("Browse the Forge").clicked() {
                app.page = Page::Browse;
            }
        }).response.on_hover_text("More ways to add mods");
        if accent_button(ui, "+  Add mods", true).on_hover_text("Pick mod archives you downloaded (you can also drag them onto the window)").clicked() {
            app.install_files();
        }
        if ui.button("⟳").on_hover_text("Re-scan the mod folders (F5)").clicked() {
            app.refresh(false);
        }
        ui.add_space(10.0);
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true), |ui| {
            let w = (ui.available_width() * 0.4).clamp(140.0, 220.0);
            ui.add(egui::TextEdit::singleline(&mut app.mods_ui.search).hint_text("Search mods…").desired_width(w));
            if !app.mods_ui.search.is_empty() && ui.small_button("✕").clicked() {
                app.mods_ui.search.clear();
            }
            ui.add_space(6.0);
            let ups = app.snap.mods.iter().filter(|m| app.updates.contains_key(&m.id)).count();
            let ups_label = if ups > 0 { format!("Updates ({ups})") } else { "Updates".into() };
            for (f, label) in [(Filter::All, "All"), (Filter::Client, "Client"), (Filter::Server, "Server"), (Filter::Off, "Off"), (Filter::Updates, ups_label.as_str())] {
                if chip(ui, app.mods_ui.filter == f, label).clicked() {
                    app.mods_ui.filter = f;
                }
            }
        });
    });
}

fn selection_bar(app: &mut App, ui: &mut egui::Ui) {
    let sel = selected_mods(app);
    egui::Frame::new().fill(if sel.is_empty() { BG } else { PANEL }).corner_radius(8).inner_margin(egui::Margin::symmetric(10, 4)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.set_min_height(30.0);
            if sel.is_empty() {
                let w = ui.available_width();
                ui.allocate_ui_with_layout(egui::vec2(w, 30.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    all_menu(app, ui);
                    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 30.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(small("Tip: double-click (or Space) turns a mod on/off · Ctrl/Shift+click selects several · right-click for more")).truncate());
                    });
                });
            } else {
                ui.label(bold(format!("{} selected", sel.len())).color(ACCENT_HI));
                let any_off = sel.iter().any(|m| !m.enabled);
                let any_on = sel.iter().any(|m| m.enabled);
                if ui.add_enabled(any_off, egui::Button::new("Enable")).clicked() {
                    apply(app, Act::Enable(true));
                }
                if ui.add_enabled(any_on, egui::Button::new("Disable")).clicked() {
                    apply(app, Act::Enable(false));
                }
                if sel.len() >= 2 && ui.button("Combine…").on_hover_text("Merge these entries into one mod (e.g. a manual install that shows up twice)").clicked() {
                    apply(app, Act::Combine);
                }
                if sel.iter().any(|m| app.updates.contains_key(&m.id)) && ui.button("Update").clicked() {
                    apply(app, Act::Update);
                }
                if ui.button("Export…").on_hover_text("Save the selected mods as a mod pack (.zip)").clicked() {
                    dialogs::open_export(app, true);
                }
                if ui.button(RichText::new("Uninstall").color(ERROR)).clicked() {
                    apply(app, Act::Uninstall);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("✕").on_hover_text("Clear the selection (Esc)").clicked() {
                        app.mods_ui.selected.clear();
                    }
                });
            }
        });
    });
}

fn all_scope(app: &App) -> (Vec<Mod>, bool) {
    let filtered_on = !app.mods_ui.search.trim().is_empty() || app.mods_ui.filter != Filter::All;
    if filtered_on { (filtered(app).into_iter().cloned().collect(), true) } else { (app.snap.mods.clone(), false) }
}

fn all_menu(app: &mut App, ui: &mut egui::Ui) {
    ui.menu_button("Enable / disable all ▾", |ui| {
        let (mods, filtered) = all_scope(app);
        let on = mods.iter().filter(|m| !m.enabled).count();
        let off = mods.iter().filter(|m| m.enabled).count();
        let w = if filtered { " shown" } else { "" };
        if ui.add_enabled(on > 0, egui::Button::new(format!("Enable all{w} ({on} to enable)"))).clicked() {
            apply(app, Act::EnableAll(true));
        }
        if ui.add_enabled(off > 0, egui::Button::new(format!("Disable all{w} ({off} to disable)"))).clicked() {
            apply(app, Act::EnableAll(false));
        }
    });
}

fn table(app: &mut App, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
    let rows: Vec<(Mod, bool)> = ordered(app).into_iter().map(|(m, c)| (m.clone(), c)).collect();
    if rows.is_empty() {
        ui.add_space(40.0);
        ui.vertical_centered(|ui| {
            if app.snap.mods.is_empty() {
                ui.label(RichText::new("No mods yet").size(18.0));
                ui.add_space(4.0);
                ui.label(muted("Click “+ Add mods” and pick mod archives (.zip / .7z) you downloaded from the SPT Forge,\ndrag them onto this window, or find mods under Browse Forge."));
            } else {
                ui.label(muted("No mods match the search / filter."));
            }
        });
        return;
    }
    let scroll_row = app.mods_ui.scroll_to.take().and_then(|id| rows.iter().position(|(m, _)| m.id == id));
    let sort = app.mods_ui.sort;
    let rev = app.mods_ui.rev;
    let mut b = TableBuilder::new(ui).striped(true).sense(Sense::click()).resizable(false)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::exact(38.0))
        .column(Column::remainder().at_least(150.0).clip(true))
        .column(Column::initial(130.0).at_least(70.0).clip(true))
        .column(Column::exact(112.0).clip(true))
        .column(Column::exact(76.0).clip(true))
        .auto_shrink([false, false]);
    if let Some(r) = scroll_row {
        b = b.scroll_to_row(r, Some(egui::Align::Center));
    }
    let head = |ui: &mut egui::Ui, label: &str, col: Col, acts: &mut Vec<Act>| {
        let arrow = if sort == col && col != Col::Status { if rev { " ▼" } else { " ▲" } } else { "" };
        let r = ui.add(egui::Label::new(RichText::new(format!("{label}{arrow}")).color(MUTED).size(12.5).family(bold_family())).sense(Sense::click()));
        if r.clicked() {
            acts.push(Act::Sort(col));
        }
    };
    b.header(26.0, |mut h| {
        h.col(|ui| head(ui, "On", Col::Status, acts));
        h.col(|ui| head(ui, "Mod", Col::Name, acts));
        h.col(|ui| head(ui, "Version", Col::Version, acts));
        h.col(|ui| head(ui, "Type", Col::Type, acts));
        h.col(|ui| head(ui, "Source", Col::Source, acts));
    }).body(|body| {
        body.rows(30.0, rows.len(), |mut row| {
            let (m, child) = &rows[row.index()];
            row.set_selected(app.mods_ui.is_sel(&m.id));
            let fg = if m.enabled { FG } else { DISABLED };
            let upd = app.updates.get(&m.id);
            let (on_rect, _) = row.col(|ui| {
                ui.add_space(8.0);
                ui.label(RichText::new(if m.enabled { "●" } else { "○" }).color(if m.enabled { OK } else { MUTED }).size(15.0));
            });
            row.col(|ui| {
                let name = if *child { format!("   ↳ {}", m.name) } else { m.name.clone() };
                ui.add(egui::Label::new(RichText::new(name).color(fg)).truncate());
            });
            row.col(|ui| {
                let v = if m.version.is_empty() { "—".to_string() } else { m.version.clone() };
                match upd {
                    Some(u) => {
                        ui.label(RichText::new(v).color(fg));
                        ui.label(RichText::new(format!("→ {}", u.latest.version)).color(ACCENT_HI));
                    }
                    None => {
                        ui.label(RichText::new(v).color(fg));
                    }
                }
            });
            row.col(|ui| {
                let k = if !m.parent_id.is_empty() { "Add-on" } else { app.snap.kind(&m.id) };
                ui.label(RichText::new(k).color(if m.enabled { MUTED } else { DISABLED }).size(13.0));
            });
            row.col(|ui| {
                ui.label(RichText::new(source_label(m)).color(if m.enabled { MUTED } else { DISABLED }).size(13.0));
            });
            let r = row.response();
            if r.clicked() {
                let on_toggle = r.interact_pointer_pos().map(|p| p.x <= on_rect.right()).unwrap_or(false);
                if on_toggle {
                    acts.push(Act::Toggle(m.id.clone()));
                } else {
                    acts.push(Act::Click(m.id.clone(), r.ctx.input(|i| i.modifiers)));
                }
            }
            if r.double_clicked() {
                let on_toggle = r.interact_pointer_pos().map(|p| p.x <= on_rect.right()).unwrap_or(false);
                if !on_toggle {
                    acts.push(Act::Toggle(m.id.clone()));
                }
            }
            if r.secondary_clicked() && !app.mods_ui.is_sel(&m.id) {
                app.mods_ui.select_only(&m.id);
                app.mods_ui.scroll_to = None;
            }
            r.context_menu(|ui| context_menu(app, ui, acts));
        });
    });
}

fn context_menu(app: &App, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
    ui.set_min_width(220.0);
    let sel = selected_mods(app);
    let one = sel.len() == 1;
    let mut item = |ui: &mut egui::Ui, enabled: bool, label: &str, act: fn() -> Act| {
        if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
            acts.push(act());
            ui.close();
        }
    };
    item(ui, sel.iter().any(|m| !m.enabled), "Enable", || Act::Enable(true));
    item(ui, sel.iter().any(|m| m.enabled), "Disable", || Act::Enable(false));
    ui.separator();
    item(ui, one, "Rename…", || Act::Rename);
    item(ui, sel.len() >= 2, "Combine into one mod…", || Act::Combine);
    item(ui, one, "Open location", || Act::OpenLocation);
    ui.separator();
    item(ui, sel.iter().any(|m| app.updates.contains_key(&m.id)), "Update from the Forge", || Act::Update);
    item(ui, one, "Open on the Forge", || Act::OpenForge);
    ui.separator();
    item(ui, true, "Enable all", || Act::EnableAll(true));
    item(ui, true, "Disable all", || Act::EnableAll(false));
    ui.separator();
    if ui.button(RichText::new("Uninstall…").color(ERROR)).clicked() {
        acts.push(Act::Uninstall);
        ui.close();
    }
}

fn details(app: &App, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
    let sel = selected_mods(app);
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        if sel.is_empty() {
            if app.snap.mods.is_empty() {
                ui.label(section("No mods yet"));
                ui.add_space(6.0);
                ui.add(egui::Label::new(muted("Click “+ Add mods” and pick a mod archive (.zip / .7z) you downloaded from the SPT Forge. The manager figures out where client (BepInEx) and server files go.\n\nTip: you can select several archives at once, or drag them onto the window.")).wrap());
            } else {
                ui.label(section("Details"));
                ui.add_space(6.0);
                ui.add(egui::Label::new(muted("Select a mod to see its details.\n\nDouble-click or press Space to turn it on/off. Right-click for more.")).wrap());
            }
            return;
        }
        if sel.len() > 1 {
            ui.label(section(format!("{} mods selected", sel.len())));
            ui.add_space(6.0);
            for m in &sel {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("• {}", m.name));
                    ui.label(small(format!("({}, {} file{})", app.snap.kind(&m.id), m.files.len(), if m.files.len() != 1 { "s" } else { "" })));
                });
            }
            ui.add_space(8.0);
            ui.add(egui::Label::new(muted("Are these really one mod (e.g. a manual install that shows up twice)?")).wrap());
            if ui.button("Combine into one mod…").clicked() {
                acts.push(Act::Combine);
            }
            return;
        }
        let m = &sel[0];
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding = egui::vec2(9.0, 4.0);
            if ui.button(if m.enabled { "Disable" } else { "Enable" }).clicked() {
                acts.push(Act::Toggle(m.id.clone()));
            }
            if ui.button("Folder").on_hover_text("Open where its files are").clicked() {
                acts.push(Act::OpenLocation);
            }
            if ui.button("Forge").on_hover_text("Open its page on the Forge (or search for it)").clicked() {
                acts.push(Act::OpenForge);
            }
            if ui.button(RichText::new("Uninstall").color(ERROR)).clicked() {
                acts.push(Act::Uninstall);
            }
        });
        ui.add_space(8.0);
        ui.add(egui::Label::new(RichText::new(&m.name).family(bold_family()).size(17.0)).wrap());
        ui.add_space(4.0);
        let parent = app.snap.get(&m.parent_id).map(|p| p.name.clone()).unwrap_or_default();
        let addons = app.snap.addons_of(&m.id).iter().map(|a| a.name.clone()).collect::<Vec<_>>().join(", ");
        let forge_url = if !m.forge_url.is_empty() { m.forge_url.clone() } else if m.forge_id != 0 { format!("{}/mod/{}", forge::FORGE_SITE, m.forge_id) } else { String::new() };
        let upd = app.updates.get(&m.id).map(|u| format!("{} available — click Update above", u.latest.version)).unwrap_or_default();
        let rows: Vec<(&str, String)> = vec![
            ("Status", if m.enabled { "Enabled".into() } else { "Disabled".into() }),
            ("Version", if m.version.is_empty() { "—".into() } else { m.version.clone() }),
            ("Type", app.snap.kind(&m.id).into()),
            ("Author", m.author.clone()),
            ("For SPT", m.spt_version.clone()),
            ("Source", if m.source == "installed" { "Installed with this manager".into() } else { "Detected (manual install)".into() }),
            ("Add-on for", parent),
            ("Add-ons", addons),
            ("Replaces", if m.overrides.is_empty() { String::new() } else { format!("{} file(s) of its main mod (originals kept)", m.overrides.len()) }),
            ("Archive", m.archive.clone()),
            ("Forge", forge_url),
            ("Update", upd),
            ("Installed", m.installed_at.chars().take(16).collect::<String>().replace('T', " ")),
        ];
        egui::Grid::new("det").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
            for (k, v) in rows {
                if v.is_empty() {
                    continue;
                }
                ui.label(muted(k));
                let color = match k {
                    "Status" => if m.enabled { OK } else { DISABLED },
                    "Update" => ACCENT_HI,
                    _ => FG,
                };
                if k == "Forge" {
                    ui.hyperlink_to(RichText::new(short_path(&v, 40)).size(13.0), &v);
                } else {
                    ui.add(egui::Label::new(RichText::new(v).color(color).size(13.0)).wrap());
                }
                ui.end_row();
            }
        });
        if !m.description.is_empty() {
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(&m.description).color(FG).size(13.0)).wrap());
        }
        ui.add_space(8.0);
        ui.label(muted(format!("Files ({})", m.files.len())));
        for f in m.files.iter().take(300) {
            ui.add(egui::Label::new(RichText::new(f).monospace().size(11.5).color(MUTED)).truncate());
        }
        if m.files.len() > 300 {
            ui.label(small(format!("… and {} more", m.files.len() - 300)));
        }
    });
}

fn keys(app: &mut App, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
    if !app.dialogs.is_empty() || ui.ctx().egui_wants_keyboard_input() || ui.ctx().any_popup_open() {
        return;
    }
    let (space, del, all, esc, up, down, shift) = ui.input_mut(|i| (
        i.consume_key(Modifiers::NONE, Key::Space),
        i.consume_key(Modifiers::NONE, Key::Delete),
        i.consume_key(Modifiers::COMMAND, Key::A),
        i.consume_key(Modifiers::NONE, Key::Escape),
        i.key_pressed(Key::ArrowUp),
        i.key_pressed(Key::ArrowDown),
        i.modifiers.shift,
    ));
    if space && !app.mods_ui.selected.is_empty() {
        let target = !selected_mods(app).iter().all(|m| m.enabled);
        acts.push(Act::Enable(target));
    }
    if del && !app.mods_ui.selected.is_empty() {
        acts.push(Act::Uninstall);
    }
    if all {
        app.mods_ui.selected = ordered(app).iter().map(|(m, _)| m.id.clone()).collect();
    }
    if esc {
        app.mods_ui.selected.clear();
    }
    if up || down {
        let ids: Vec<String> = ordered(app).iter().map(|(m, _)| m.id.clone()).collect();
        if ids.is_empty() {
            return;
        }
        let cur = app.mods_ui.selected.last().and_then(|s| ids.iter().position(|i| i == s));
        let next = match cur {
            None => 0,
            Some(i) if up => i.saturating_sub(1),
            Some(i) => (i + 1).min(ids.len() - 1),
        };
        if shift {
            if !app.mods_ui.is_sel(&ids[next]) {
                app.mods_ui.selected.push(ids[next].clone());
            }
            app.mods_ui.scroll_to = Some(ids[next].clone());
        } else {
            app.mods_ui.select_only(&ids[next]);
        }
    }
}

fn apply(app: &mut App, a: Act) {
    match a {
        Act::Click(id, mods) => {
            let st = &mut app.mods_ui;
            if mods.command {
                if let Some(p) = st.selected.iter().position(|s| *s == id) {
                    st.selected.remove(p);
                } else {
                    st.selected.push(id.clone());
                }
                st.anchor = Some(id);
            } else if mods.shift && st.anchor.is_some() {
                let ids: Vec<String> = ordered(app).iter().map(|(m, _)| m.id.clone()).collect();
                let a = app.mods_ui.anchor.clone().unwrap();
                let (Some(i), Some(j)) = (ids.iter().position(|x| *x == a), ids.iter().position(|x| *x == id)) else { return };
                let (lo, hi) = (i.min(j), i.max(j));
                app.mods_ui.selected = ids[lo..=hi].to_vec();
            } else {
                st.selected = vec![id.clone()];
                st.anchor = Some(id);
            }
        }
        Act::Toggle(id) => {
            if let Some(m) = app.snap.get(&id) {
                let target = !m.enabled;
                set_enabled(app, vec![id], target);
            }
        }
        Act::Enable(on) => {
            let ids = app.mods_ui.selected.clone();
            set_enabled(app, ids, on);
        }
        Act::EnableAll(on) => set_enabled_all(app, on),
        Act::Rename => rename_selected(app),
        Act::Combine => combine_selected(app),
        Act::OpenLocation => open_location(app),
        Act::Update => update_selected(app),
        Act::OpenForge => open_forge(app),
        Act::Uninstall => uninstall_selected(app),
        Act::Sort(c) => {
            let st = &mut app.mods_ui;
            if st.sort == c {
                st.rev = !st.rev;
            } else {
                st.sort = c;
                st.rev = false;
            }
        }
    }
}

/// Turn mods on/off; add-ons follow their main mod.
fn set_enabled(app: &mut App, ids: Vec<String>, enabled: bool) {
    if !app.idle() {
        return;
    }
    let mut mods: Vec<Mod> = ids.iter().filter_map(|i| app.snap.get(i)).filter(|m| m.enabled != enabled).cloned().collect();
    if mods.is_empty() {
        return;
    }
    let mut extra: Vec<Mod> = vec![];
    for m in mods.clone() {
        if !enabled {
            for a in app.snap.addons_of(&m.id) {
                if a.enabled && !mods.iter().chain(extra.iter()).any(|x| x.id == a.id) {
                    extra.push(a.clone());
                }
            }
        } else if !m.parent_id.is_empty() {
            if let Some(p) = app.snap.get(&m.parent_id) {
                if !p.enabled && !mods.iter().chain(extra.iter()).any(|x| x.id == p.id) {
                    extra.push(p.clone());
                }
            }
        }
    }
    if !extra.is_empty() {
        app.log(format!("{}{}", if enabled { "Also enabling main mod(s): " } else { "Also disabling add-on(s): " },
                        extra.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(", ")), Level::Info);
    }
    let mut all: Vec<Mod> = extra.into_iter().chain(mods.drain(..)).collect();
    // enable main mods before add-ons, disable add-ons before main mods
    all.sort_by_key(|x| if enabled { !x.parent_id.is_empty() } else { x.parent_id.is_empty() });
    run_enable(app, all.into_iter().map(|m| m.id).collect(), enabled, if enabled { "Enabling" } else { "Disabling" }.to_string());
}

fn run_enable(app: &mut App, ids: Vec<String>, enabled: bool, label: String) {
    let m = app.mgr_arc();
    app.job(&label, move |jc| {
        let n = ids.len() as u64;
        for (i, id) in ids.iter().enumerate() {
            jc.prog(i as u64, n);
            lock(&m).set_enabled(id, enabled)?;
        }
        Ok(())
    }, |_, _| {});
}

fn set_enabled_all(app: &mut App, enabled: bool) {
    if !app.idle() {
        return;
    }
    let (mods, filtered) = all_scope(app);
    let todo: Vec<String> = mods.iter().filter(|m| m.enabled != enabled).map(|m| m.id.clone()).collect();
    let verb = if enabled { "Enable" } else { "Disable" };
    if todo.is_empty() {
        app.log(format!("Nothing to {}.", verb.to_lowercase()), Level::Info);
        return;
    }
    let scope = if filtered { "shown " } else { "" };
    let note = if !app.snap.active.is_empty() && app.cfg.autosave_profile {
        format!("\n\nAuto-save is on, so profile “{}” will be updated to match. To keep it as it is, cancel and click “+ New” to start a new profile first.", app.snap.active)
    } else { String::new() };
    let n = todo.len();
    let label = format!("{}ing {n} mods", &verb[..verb.len() - 1]);
    if !enabled || !note.is_empty() {
        let text = format!("{verb} all {n} {scope}mod{}?{note}", if n != 1 { "s" } else { "" });
        app.confirm(&format!("{verb} all?"), text, &format!("{verb} all"), move |app| run_enable(app, todo, enabled, label));
    } else {
        run_enable(app, todo, enabled, label);
    }
}

fn uninstall_selected(app: &mut App) {
    if !app.idle() {
        return;
    }
    let mods = selected_mods(app);
    if mods.is_empty() {
        return;
    }
    let addons: Vec<Mod> = mods.iter().flat_map(|m| app.snap.addons_of(&m.id)).filter(|a| !mods.iter().any(|x| x.id == a.id)).cloned().collect();
    let ids: Vec<String> = mods.iter().map(|m| m.id.clone()).collect();
    if !addons.is_empty() {
        let names = addons.iter().take(10).map(|a| format!("• {}", a.name)).collect::<Vec<_>>().join("\n");
        let with: Vec<String> = addons.iter().map(|a| a.id.clone()).chain(ids.iter().cloned()).collect();
        let without = ids.clone();
        let text = format!("These add-ons belong to the mod(s) you're removing:\n\n{names}\n\nRemove them too?");
        app.dialogs.push(Dialog::Ask(Ask::question("Remove add-ons too?", text)
            .button("Remove them too", true, move |app| confirm_uninstall(app, with))
            .button("Keep them", false, move |app| confirm_uninstall(app, without))
            .cancel("Cancel")));
    } else {
        confirm_uninstall(app, ids);
    }
}

fn confirm_uninstall(app: &mut App, ids: Vec<String>) {
    let names: Vec<String> = ids.iter().filter_map(|i| app.snap.get(i)).map(|m| format!("• {}", m.name)).collect();
    let go = move |app: &mut App| {
        let m = app.mgr_arc();
        app.job("Uninstalling", move |_| {
            for id in &ids {
                lock(&m).uninstall(id, false)?;
            }
            Ok(())
        }, |app, _| app.mods_ui.selected.clear());
    };
    if app.cfg.confirm_uninstall {
        let text = format!("Uninstall and delete the files of:\n\n{}{}\n\nThis can't be undone.", names.iter().take(15).cloned().collect::<Vec<_>>().join("\n"), if names.len() > 15 { "\n…" } else { "" });
        app.dialogs.push(Dialog::Ask(Ask::warn("Uninstall?", text).button("Uninstall", true, go).cancel("Cancel")));
    } else {
        go(app);
    }
}

fn combine_selected(app: &mut App) {
    if !app.idle() {
        return;
    }
    let mods = selected_mods(app);
    if mods.len() < 2 {
        return app.info("Combine mods", "Select two or more mods (Ctrl+click) to combine them.");
    }
    let best = mods.iter().find(|m| m.forge_id != 0).or_else(|| mods.iter().min_by_key(|m| m.name.len())).unwrap();
    let names = mods.iter().map(|m| format!("• {} ({})", m.name, app.snap.kind(&m.id))).collect::<Vec<_>>().join("\n");
    let ids: Vec<String> = mods.iter().map(|m| m.id.clone()).collect();
    let text = format!("Combine these into one mod?\n\n{names}\n\nThey'll be enabled, disabled, updated and uninstalled together. Name for the combined mod:");
    app.dialogs.push(Dialog::Prompt(Prompt::new("Combine mods", &text, &best.name, "Combine", move |app, name| {
        let m = app.mgr_arc();
        app.job("Combining mods", move |_| lock(&m).merge_mods(&ids, Some(&name)), |app, md| app.mods_ui.select_only(&md.id));
    })));
}

fn rename_selected(app: &mut App) {
    if !app.idle() {
        return;
    }
    let mods = selected_mods(app);
    if mods.len() != 1 {
        return;
    }
    let id = mods[0].id.clone();
    app.dialogs.push(Dialog::Prompt(Prompt::new("Rename", "Display name:", &mods[0].name, "Rename", move |app, name| {
        app.with_mgr(|g| g.rename(&id, &name));
        app.sync();
    })));
}

fn update_selected(app: &mut App) {
    let mods: Vec<Mod> = selected_mods(app).into_iter().filter(|m| app.updates.contains_key(&m.id)).collect();
    if mods.is_empty() {
        if !app.mods_ui.selected.is_empty() {
            app.info("No update known", "No update known for the selected mod(s). Use “Check for updates” (Browse Forge or Share & Backup) first.");
        }
        return;
    }
    let jobs: Vec<ForgeJob> = mods.iter().map(|m| app.job_for_update(m, &app.updates[&m.id])).collect();
    app.queue_forge(jobs);
}

fn open_forge(app: &mut App) {
    let mods = selected_mods(app);
    let Some(m) = mods.first() else { return };
    if !m.forge_url.is_empty() {
        let _ = open_url(&m.forge_url);
    } else if m.forge_id != 0 {
        let _ = open_url(&format!("{}/mod/{}", forge::FORGE_SITE, m.forge_id));
    } else {
        let name = m.name.clone();
        app.page = Page::Browse;
        super::forge_page::search_for(app, &name);
    }
}

fn open_location(app: &mut App) {
    let mods = selected_mods(app);
    let Some(m) = mods.first() else {
        if let Some(spt) = &app.spt {
            let _ = open_path(&spt.root);
        }
        return;
    };
    let id = m.id.clone();
    let Some(p) = app.with_mgr(|g| -> Option<PathBuf> {
        let m = g.get(&id)?;
        if !m.enabled {
            return Some(g.storage(&m.id));
        }
        let mut p = g.root().join(g.top_entry(m.files.first()?));
        if p.is_file() {
            p = p.parent()?.to_path_buf();
        }
        Some(p)
    }).flatten() else { return };
    if !p.exists() {
        return app.info("Not found", format!("{}\n\ndoesn't exist (yet).", p.display()));
    }
    if let Err(e) = open_path(&p) {
        app.error("Couldn't open", format!("Couldn't open {}:\n{e}", p.display()));
    }
}
