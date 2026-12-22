// No console window on Windows (double-click start).
#![cfg_attr(windows, windows_subsystem = "windows")]

mod gui;

use ctmm::config::AppConfig;
use ctmm::util::*;
use ctmm::{forge, runner, spt};
use std::path::PathBuf;

fn spt_info(folder: Option<&String>) -> i32 {
    let folder = folder.cloned().unwrap_or_else(|| AppConfig::load().game_dir);
    let s = spt::SptInstall::new(PathBuf::from(folder));
    let (ver, src) = s.spt_version_info();
    println!("SPT folder:     {}", s.root.display());
    println!("Server folder:  {}   (layout {}.x)", s.server_root.display(), s.layout);
    println!("Server mods:    {}", s.server_mods_dir().display());
    println!("SPT version:    {}{}", if ver.is_empty() { "NOT FOUND" } else { &ver }, if src.is_empty() { String::new() } else { format!("   (from {src})") });
    println!("core.json files checked:");
    let c = s.core_json_candidates();
    if c.is_empty() { println!("   (none found)"); }
    for p in c { println!("   {}", p.display()); }
    println!("Program files checked:");
    let b = s.binary_candidates();
    if b.is_empty() { println!("   (none found)"); }
    for p in b {
        let v = pe_product_version(&p);
        println!("   {}  ->  {}", p.display(), if v.is_empty() { "no SPT version inside".into() } else { v });
    }
    let show = |p: Option<PathBuf>| p.map(|p| p.display().to_string()).unwrap_or_else(|| "-".into());
    println!("Server script:  {}", show(runner::find_script(&s, runner::Which::Server)));
    println!("Launcher:       {}", show(runner::find_script(&s, runner::Which::Game).or_else(|| s.launcher_exe())));
    0
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(i) = args.iter().position(|a| a == "--spt-info") {
        std::process::exit(spt_info(args.get(i + 1)));
    }
    if args.iter().any(|a| a == "--check-forge") {
        match forge::search("", "", None, 1, 1, false) {
            Ok((mods, _, total)) => {
                println!("OK: reached {} ({total} mods listed; top: {})", forge::API_BASE, mods.first().map(|m| m.name.as_str()).unwrap_or("-"));
                std::process::exit(0);
            }
            Err(e) => {
                println!("FAILED: {e}");
                std::process::exit(1);
            }
        }
    }
    if args.iter().any(|a| a == "--install") {
        match ctmm::desktop::install() {
            Ok(m) => { println!("{m}"); std::process::exit(0); }
            Err(e) => { eprintln!("{e}"); std::process::exit(1); }
        }
    }
    if args.iter().any(|a| a == "--uninstall") {
        println!("{}", ctmm::desktop::uninstall());
        return;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{APP_NAME} ({APP_FULL_NAME}) {APP_VERSION}

Usage: CTMM [mod archives, mod packs or mod lists to install]

  --install           add CTMM to the app menu and the desktop (Linux)
  --uninstall         remove the app-menu entry and desktop icon (Linux)
  --spt-info [FOLDER] show what CTMM detects in an SPT folder
  --check-forge       test whether the SPT Forge can be reached
  --version           show the version");
        return;
    }
    if args.iter().any(|a| a == "--version") {
        println!("{APP_NAME} {APP_VERSION}");
        if !APP_REPO.is_empty() {
            println!("Built from https://github.com/{APP_REPO}");
        }
        return;
    }
    let files: Vec<PathBuf> = args.iter().filter(|a| !a.starts_with('-')).map(PathBuf::from).filter(|p| p.exists()).collect();

    // winit can't receive dropped files on Wayland, but can through XWayland (as the Tk version did).
    // Set CTMM_WAYLAND=1 to use Wayland directly. The variable is restored once the window exists,
    // so the server terminal and the launcher still start with the normal environment.
    #[cfg(all(unix, not(target_os = "macos")))]
    if std::env::var_os("CTMM_WAYLAND").is_none() && std::env::var_os("CAVANMM_WAYLAND").is_none() && std::env::var_os("DISPLAY").is_some() {
        if let Some(w) = std::env::var_os("WAYLAND_DISPLAY") {
            let _ = gui::SAVED_WAYLAND_DISPLAY.set(w);
            std::env::remove_var("WAYLAND_DISPLAY");
        }
    }

    let cfg = AppConfig::load();
    let (mut w, mut h) = (1320.0f32, 840.0f32);
    if let Some((a, b)) = cfg.geometry.split(['+', '-']).next().and_then(|s| s.split_once('x')) {
        if let (Ok(a), Ok(b)) = (a.trim().parse::<f32>(), b.trim().parse::<f32>()) {
            if a >= 900.0 && b >= 600.0 {
                (w, h) = (a, b);
            }
        }
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(format!("{APP_NAME} — {APP_FULL_NAME}"))
        .with_app_id("ctmm")
        .with_inner_size([w, h])
        .with_min_inner_size([980.0, 640.0])
        .with_drag_and_drop(true);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    let res = eframe::run_native(APP_NAME, options, Box::new(move |cc| {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        Ok(Box::new(gui::App::new(cc, files)))
    }));
    if let Err(e) = res {
        eprintln!("{APP_NAME} couldn't open its window: {e}");
        #[cfg(windows)]
        {
            let _ = rfd::MessageDialog::new().set_title(APP_NAME).set_description(format!("Couldn't open the window:\n\n{e}\n\nYour graphics driver may not support OpenGL 2+.")).show();
        }
        std::process::exit(1);
    }
}
