//! "Share & Backup": mod lists, mod packs, profile backups, updates.

use super::dialogs;
use super::theme::*;
use super::App;
use ctmm::util::*;
use egui::RichText;

fn card_ui(ui: &mut egui::Ui, width: f32, heading: &str, text: &str, add: impl FnOnce(&mut egui::Ui)) {
    card().show(ui, |ui| {
        ui.set_width(width - 30.0);
        ui.set_min_height(130.0);
        ui.vertical(|ui| {
            ui.label(section(heading));
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(text).color(MUTED).size(13.0)).wrap());
            ui.add_space(10.0);
            ui.horizontal_wrapped(add);
        });
    });
}

pub fn page(app: &mut App, ui: &mut egui::Ui) {
    ui.label(title("Share & Backup"));
    ui.label(muted("Send your setup to a friend, move it to another PC, or keep a backup."));
    ui.add_space(14.0);
    let has = app.mgr.is_some();
    if !has {
        ui.label(muted("Choose your SPT folder first (bottom left)."));
        return;
    }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let gap = 14.0;
        let full = ui.available_width() - 2.0;
        let two = full >= 2.0 * 300.0 + gap;
        let w = if two { ((full - gap) / 2.0).floor() } else { full };
        let profile = if app.snap.active.is_empty() { "your enabled mods".to_string() } else { format!("profile “{}”", app.snap.active) };
        let cards: Vec<(&str, String, Box<dyn FnOnce(&mut egui::Ui, &mut App)>)> = vec![
            ("Mod list", format!("A small .json with each mod's name, version and Forge link (exports {profile}). Your friend imports it and the app downloads everything from the Forge."),
             Box::new(|ui: &mut egui::Ui, app: &mut App| {
                 if accent_button(ui, "Export…", true).clicked() { app.export_list(); }
                 if ui.button("Import…").clicked() { app.import_list(); }
             })),
            ("Mod pack", "A .zip with the mods themselves, laid out like the SPT folder — unzip it into SPT, or import it here (restores on/off state, versions and profiles). Works offline and for mods not on the Forge.".to_string(),
             Box::new(|ui: &mut egui::Ui, app: &mut App| {
                 if accent_button(ui, "Export…", true).clicked() { dialogs::open_export(app, false); }
                 if ui.button("Import…").clicked() { app.import_pack(); }
             })),
            ("Profile backup", format!("Zips your SPT profiles (characters, progress) into {DATA_DIR_NAME}/backups. Do this before big mod changes."),
             Box::new(|ui: &mut egui::Ui, app: &mut App| {
                 if accent_button(ui, "Back up now", true).clicked() { app.backup_profiles(); }
                 if ui.button("Open backups").clicked() {
                     if let Some(spt) = &app.spt {
                         let d = spt.data_dir().join("backups");
                         let _ = std::fs::create_dir_all(&d);
                         let _ = open_path(&d);
                     }
                 }
             })),
            ("Share as text", "Copies a plain list of your mods (name, version, type, on/off) — handy for Discord or bug reports.".to_string(),
             Box::new(|ui: &mut egui::Ui, app: &mut App| {
                 if ui.button("Copy to clipboard").clicked() { app.copy_mod_list(); }
             })),
            ("Updates", "Looks up newer Forge versions of your installed mods (mods installed by hand are matched by name and linked).".to_string(),
             Box::new(|ui: &mut egui::Ui, app: &mut App| {
                 if accent_button(ui, "Check for updates", true).clicked() { app.check_updates(); }
                 let n = app.updates.len();
                 if n > 0 { ui.label(RichText::new(format!("{n} update(s) found — see Mods → Updates")).color(ACCENT_HI)); }
             })),
            ("Logs & folders", "Open the logs when something goes wrong, or jump to SPT's folders.".to_string(),
             Box::new(|ui: &mut egui::Ui, app: &mut App| {
                 let Some(spt) = app.spt.clone() else { return };
                 let mut open = |ui: &mut egui::Ui, label: &str, tip: &str, p: std::path::PathBuf| {
                     if ui.button(label).on_hover_text(format!("{tip}\n{}", p.display())).clicked() {
                         if p.exists() {
                             let _ = open_path(&p);
                         } else {
                             app.info("Not found", format!("{}\n\ndoesn't exist (yet).", p.display()));
                         }
                     }
                 };
                 open(ui, "BepInEx log", "The client log (LogOutput.log), written while the game runs", spt.bepinex_log());
                 open(ui, "Server logs", "The SPT server's log folder", spt.server_logs_dir());
                 open(ui, "Launch logs", "Output of the server/launcher when started without a terminal", spt.data_dir().join("logs"));
                 open(ui, "SPT folder", "Your SPT folder", spt.root.clone());
                 open(ui, "Mods folder", "Server mods", spt.server_mods_dir());
                 open(ui, "Plugins folder", "Client mods (BepInEx/plugins)", spt.plugins_dir());
             })),
        ];
        let mut it = cards.into_iter().peekable();
        while it.peek().is_some() {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for _ in 0..(if two { 2 } else { 1 }) {
                    if let Some((h, t, f)) = it.next() {
                        let mut f = Some(f);
                        card_ui(ui, w, h, &t, |ui| {
                            if let Some(f) = f.take() { f(ui, app) }
                        });
                    }
                }
            });
            ui.add_space(gap);
        }
        ui.add_space(4.0);
        ui.label(small(format!("Tip: drop a mod pack (.zip) or mod list (.json) onto the window to import it. {APP_NAME} v{APP_VERSION}")));
    });
}
