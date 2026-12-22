//! Core logic tests with fake SPT folders (ported from the Python version's test suite).

use ctmm::manager::{ForgeMeta, Mod, ModManager};
use ctmm::spt::{has_mod_folders, looks_like_spt, SptInstall};
use ctmm::util::*;
use std::io::Write;
use std::path::{Path, PathBuf};

pub fn make_zip(path: &Path, files: &[(&str, &[u8])]) -> PathBuf {
    let f = std::fs::File::create(path).unwrap();
    let mut zw = zip::ZipWriter::new(f);
    for (n, d) in files {
        zw.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(d).unwrap();
    }
    zw.finish().unwrap();
    path.to_path_buf()
}

fn w(p: &Path, data: &[u8]) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, data).unwrap();
}

pub fn make_spt(root: &Path, layout: u8) -> PathBuf {
    w(&root.join("EscapeFromTarkov.exe"), b"MZ");
    w(&root.join("BepInEx/plugins/spt/spt-core.dll"), b"core");
    std::fs::create_dir_all(root.join("BepInEx/config")).unwrap();
    w(&root.join("SPT.Launcher.exe"), b"MZ");
    let srv = if layout == 4 { root.join("SPT") } else { root.to_path_buf() };
    std::fs::create_dir_all(srv.join("user/mods")).unwrap();
    std::fs::create_dir_all(srv.join("user/profiles")).unwrap();
    w(&srv.join("SPT.Server.exe"), b"MZ");
    let cfg = if layout == 3 { srv.join("SPT_Data/Server/configs") } else { srv.join("SPT_Data/configs") };
    w(&cfg.join("core.json"), format!(r#"{{"sptVersion": "{}"}}"#, if layout == 3 { "3.11.3" } else { "4.0.2" }).as_bytes());
    root.to_path_buf()
}

struct Fx {
    _tmp: tempfile::TempDir,
    base: PathBuf,
    game: PathBuf,
    dl: PathBuf,
    mgr: ModManager,
}

fn fx(layout: u8) -> Fx {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().to_path_buf();
    let game = make_spt(&base.join("SPT Game"), layout);
    let dl = base.join("Downloads");
    std::fs::create_dir_all(&dl).unwrap();
    let mgr = ModManager::new(&game, null_log());
    Fx { _tmp: tmp, base, game, dl, mgr }
}

/// Install a zip; returns (warnings, skipped, mod).
fn install(f: &mut Fx, name: &str, files: &[(&str, &[u8])]) -> (Vec<String>, Vec<String>, Mod) {
    let z = make_zip(&f.dl.join(name), files);
    let mut plan = f.mgr.prepare_install(&z, None).unwrap();
    let (warn, skip) = (plan.warnings.clone(), plan.skipped.clone());
    let m = f.mgr.execute_install(&mut plan, None, &[], true).unwrap();
    (warn, skip, m)
}

fn files(m: &Mod) -> Vec<&str> {
    m.files.iter().map(|s| s.as_str()).collect()
}

// ---------------------------------------------------------------- SPT 3.x
#[test]
fn detect_install() {
    let f = fx(3);
    assert!(looks_like_spt(&f.game));
    assert_eq!(f.mgr.spt.layout, 3);
    assert_eq!(f.mgr.spt.spt_version(), "3.11.3");
    assert!(!looks_like_spt(&f.dl));
}

#[test]
fn folder_without_exes_is_accepted() {
    let f = fx(3);
    let bare = f.base.join("NoExes");
    std::fs::create_dir_all(bare.join("BepInEx/plugins")).unwrap();
    std::fs::create_dir_all(bare.join("user/mods")).unwrap();
    assert!(has_mod_folders(&bare));
    assert!(!has_mod_folders(&f.dl));
    let mut mgr = ModManager::new(&bare, null_log());
    assert!(mgr.spt.server_exe().is_none());
    let mut plan = mgr.prepare_install(&make_zip(&f.dl.join("m.zip"), &[("BepInEx/plugins/M.dll", b"BepInEx")]), None).unwrap();
    assert_eq!(mgr.execute_install(&mut plan, None, &[], true).unwrap().files, vec!["BepInEx/plugins/M.dll"]);
}

#[test]
fn standard_client_and_server_mod() {
    let mut f = fx(3);
    let (_, skipped, m) = install(&mut f, "CoolMod-1.2.3.zip", &[
        ("BepInEx/plugins/Cool/Cool.dll", b"BepInEx"),
        ("user/mods/CoolServer/package.json", br#"{"name": "CoolMod", "version": "1.2.3", "author": "Someone", "sptVersion": "~3.11"}"#),
        ("user/mods/CoolServer/src/mod.js", b"x"),
        ("user/mods/CoolServer/config/config.json", b"{\"a\":1}"),
        ("README.md", b"hi"),
    ]);
    assert_eq!((m.name.as_str(), m.version.as_str(), m.spt_version.as_str()), ("CoolMod", "1.2.3", "~3.11"));
    assert_eq!(f.mgr.kind(&m), "Client + Server");
    assert!(skipped.contains(&"README.md".to_string()));
    assert!(f.game.join("BepInEx/plugins/Cool/Cool.dll").is_file());
    assert!(f.game.join("user/mods/CoolServer/src/mod.js").is_file());
    assert_eq!(m.files.len(), 4);
}

#[test]
fn unpacks_on_game_drive_and_moves_files() {
    let f = fx(3);
    let z = make_zip(&f.dl.join("Big.zip"), &[("BepInEx/plugins/Big/a.bundle", &[b'x'; 1000])]);
    let mut f = f;
    let mut plan = f.mgr.prepare_install(&z, None).unwrap();
    assert_eq!(plan.temp_dir.as_ref().unwrap().parent().unwrap(), f.mgr.work_dir());
    let src = plan.entries[0].0.clone();
    f.mgr.execute_install(&mut plan, None, &[], true).unwrap();
    assert!(!src.exists()); // moved, not copied
    assert_eq!(std::fs::read(f.game.join("BepInEx/plugins/Big/a.bundle")).unwrap().len(), 1000);
    drop(plan);
    f.mgr.clean_work_dir();
    assert!(!f.mgr.work_dir().exists());
}

#[test]
fn wrapper_folder_and_loose_dlls() {
    let mut f = fx(3);
    let (_, _, m) = install(&mut f, "x.zip", &[("Wrapper-v2/BepInEx/plugins/A.dll", b"BepInEx"), ("Wrapper-v2/readme.txt", b"r")]);
    assert_eq!(files(&m), vec!["BepInEx/plugins/A.dll"]);
    let (w, _, m) = install(&mut f, "Loose-1.0.zip", &[("Loose.dll", b"..BepInEx.."), ("README.txt", b"r")]);
    assert_eq!(files(&m), vec!["BepInEx/plugins/Loose.dll"]);
    assert!(!w.is_empty());
    assert_eq!((m.name.as_str(), m.version.as_str()), ("Loose", "1.0"));
    let (_, _, m) = install(&mut f, "Thing-2.1.0.zip", &[("Thing-2.1.0/Thing.dll", b"BepInEx"), ("Thing-2.1.0/assets/a.bundle", b"x")]);
    assert!(m.files.contains(&"BepInEx/plugins/Thing/Thing.dll".to_string()));
    assert!(m.files.contains(&"BepInEx/plugins/Thing/assets/a.bundle".to_string()));
}

#[test]
fn package_json_only_and_unknown() {
    let mut f = fx(3);
    let (_, _, m) = install(&mut f, "srv.zip", &[("MyServer/package.json", br#"{"name":"MyServer","version":"0.1.0"}"#),
        ("MyServer/src/mod.ts", b"x"), ("MyServer/node_modules/dep/package.json", b"{}")]);
    assert!(m.files.contains(&"user/mods/MyServer/src/mod.ts".to_string()));
    assert!(m.files.contains(&"user/mods/MyServer/node_modules/dep/package.json".to_string()));
    let z = make_zip(&f.dl.join("bad.zip"), &[("just/a/readme.txt", b"x")]);
    assert!(f.mgr.prepare_install(&z, None).is_err());
}

#[test]
fn zip_slip_backslash_and_case() {
    let mut f = fx(3);
    let (_, _, m) = install(&mut f, "evil.zip", &[("../../evil.txt", b"x"), ("BepInEx/plugins/ok.dll", b"BepInEx")]);
    assert!(!f.base.join("evil.txt").exists());
    assert_eq!(files(&m), vec!["BepInEx/plugins/ok.dll"]);
    let (_, _, m) = install(&mut f, "win.zip", &[("BepInEx\\plugins\\Win\\Win.dll", b"BepInEx")]);
    assert_eq!(files(&m), vec!["BepInEx/plugins/Win/Win.dll"]);
    let (_, _, m) = install(&mut f, "case.zip", &[("bepinex/Plugins/Case.dll", b"BepInEx")]);
    assert_eq!(files(&m), vec!["BepInEx/plugins/Case.dll"]);
}

#[test]
fn disable_enable_roundtrip() {
    let mut f = fx(3);
    let (_, _, m) = install(&mut f, "m.zip", &[("BepInEx/plugins/M/M.dll", b"BepInEx"), ("user/mods/M/package.json", br#"{"name":"M"}"#)]);
    f.mgr.set_enabled(&m.id, false).unwrap();
    assert!(!f.game.join("BepInEx/plugins/M").exists());
    assert!(!f.game.join("user/mods/M").exists());
    assert!(f.game.join("BepInEx/plugins").is_dir());
    assert!(f.game.join("user/mods").is_dir());
    assert!(f.mgr.storage(&m.id).join("BepInEx/plugins/M/M.dll").is_file());
    f.mgr.refresh();
    assert!(!f.mgr.get(&m.id).unwrap().enabled);
    f.mgr.set_enabled(&m.id, true).unwrap();
    assert!(f.game.join("BepInEx/plugins/M/M.dll").is_file());
    assert!(!f.mgr.storage(&m.id).exists());
}

#[test]
fn shared_file_kept_while_other_mod_enabled() {
    let mut f = fx(3);
    let (_, _, a) = install(&mut f, "a.zip", &[("BepInEx/plugins/A.dll", b"BepInEx"), ("BepInEx/plugins/Shared.dll", b"s")]);
    let (_, _, b) = install(&mut f, "b.zip", &[("BepInEx/plugins/B.dll", b"BepInEx"), ("BepInEx/plugins/Shared.dll", b"s")]);
    f.mgr.set_enabled(&a.id, false).unwrap();
    assert!(f.game.join("BepInEx/plugins/Shared.dll").is_file());
    f.mgr.uninstall(&b.id, false).unwrap();
    assert!(!f.game.join("BepInEx/plugins/Shared.dll").exists());
    f.mgr.set_enabled(&a.id, true).unwrap();
    assert!(f.game.join("BepInEx/plugins/Shared.dll").is_file());
}

#[test]
fn update_replaces_and_keeps_config() {
    let mut f = fx(3);
    let (_, _, old) = install(&mut f, "Upd-1.0.zip", &[("user/mods/Upd/package.json", br#"{"name":"Upd","version":"1.0.0"}"#),
        ("user/mods/Upd/old.js", b"old"), ("user/mods/Upd/config/config.json", br#"{"mine":true}"#)]);
    let z = make_zip(&f.dl.join("Upd-2.0.zip"), &[("user/mods/Upd/package.json", br#"{"name":"Upd","version":"2.0.0"}"#),
        ("user/mods/Upd/new.js", b"new"), ("user/mods/Upd/config/config.json", br#"{"default":true}"#)]);
    let mut plan = f.mgr.prepare_install(&z, None).unwrap();
    assert_eq!(plan.overlapping, vec![old.id.clone()]);
    let ov = plan.overlapping.clone();
    let new = f.mgr.execute_install(&mut plan, None, &ov, true).unwrap();
    let d = f.game.join("user/mods/Upd");
    assert!(!d.join("old.js").exists());
    assert!(d.join("new.js").exists());
    assert_eq!(std::fs::read_to_string(d.join("config/config.json")).unwrap(), r#"{"mine":true}"#);
    assert_eq!(f.mgr.mods.iter().map(|m| m.id.clone()).collect::<Vec<_>>(), vec![new.id]);
    assert_eq!(new.version, "2.0.0");
}

#[test]
fn detects_manual_installs_and_ignores_core() {
    let mut f = fx(3);
    w(&f.game.join("BepInEx/plugins/Manual.dll"), b"x");
    w(&f.game.join("user/mods/HandMade/package.json"), br#"{"name":"HandMade","version":"9.9.9"}"#);
    f.mgr.refresh();
    let mut names: Vec<String> = f.mgr.mods.iter().map(|m| m.name.clone()).collect();
    names.sort();
    assert_eq!(names, vec!["HandMade", "Manual"]);
    let hm = f.mgr.mods.iter().find(|m| m.name == "HandMade").unwrap();
    assert_eq!((hm.version.as_str(), hm.source.as_str()), ("9.9.9", "detected"));
    f.mgr.refresh();
    assert_eq!(f.mgr.mods.len(), 2);
    std::fs::remove_file(f.game.join("BepInEx/plugins/Manual.dll")).unwrap();
    f.mgr.refresh();
    assert_eq!(f.mgr.mods.iter().map(|m| m.name.clone()).collect::<Vec<_>>(), vec!["HandMade"]);
}

#[test]
fn profiles() {
    let mut f = fx(3);
    let (_, _, a) = install(&mut f, "a.zip", &[("BepInEx/plugins/A.dll", b"BepInEx")]);
    let (_, _, b) = install(&mut f, "b.zip", &[("BepInEx/plugins/B.dll", b"BepInEx")]);
    assert!(!f.mgr.preset_dirty());
    f.mgr.save_preset("Full", false);
    assert_eq!(f.mgr.active_preset, "Full");
    f.mgr.set_enabled(&b.id, false).unwrap();
    assert!(f.mgr.preset_dirty());
    f.mgr.save_preset("Lite", false);
    assert!(!f.mgr.preset_dirty());
    assert_eq!(f.mgr.preset_changes("Full").0, vec![b.id.clone()]);
    f.mgr.apply_preset("Full").unwrap();
    assert!(f.mgr.get(&b.id).unwrap().enabled);
    f.mgr.load();
    assert_eq!(f.mgr.active_preset, "Full");
    f.mgr.rename_preset("Full", "Everything").unwrap();
    assert_eq!(f.mgr.active_preset, "Everything");
    assert!(f.mgr.rename_preset("Everything", "Lite").is_err());
    f.mgr.delete_preset("Everything");
    assert_eq!(f.mgr.active_preset, "");
    let _ = a;
}

#[test]
fn update_keeps_mod_in_profiles() {
    let mut f = fx(3);
    install(&mut f, "U-1.0.zip", &[("BepInEx/plugins/U/U.dll", b"BepInEx")]);
    f.mgr.save_preset("Main", true);
    let z = make_zip(&f.dl.join("U-2.0.zip"), &[("BepInEx/plugins/U/U.dll", b"BepInEx2")]);
    let mut plan = f.mgr.prepare_install(&z, None).unwrap();
    let ov = plan.overlapping.clone();
    let new = f.mgr.execute_install(&mut plan, None, &ov, true).unwrap();
    assert_eq!(f.mgr.presets["Main"], vec![new.id]);
    assert!(!f.mgr.preset_dirty());
}

#[test]
fn single_dll_folder_source_and_rejections() {
    let mut f = fx(3);
    let dll = f.dl.join("Single.dll");
    w(&dll, b"BepInEx");
    let mut plan = f.mgr.prepare_install(&dll, None).unwrap();
    assert_eq!(f.mgr.execute_install(&mut plan, None, &[], true).unwrap().files, vec!["BepInEx/plugins/Single.dll"]);
    let folder = f.dl.join("Extracted");
    w(&folder.join("BepInEx/plugins/F.dll"), b"BepInEx");
    let mut plan = f.mgr.prepare_install(&folder, None).unwrap();
    assert!(plan.temp_dir.is_none());
    assert_eq!(f.mgr.execute_install(&mut plan, None, &[], true).unwrap().files, vec!["BepInEx/plugins/F.dll"]);
    assert!(folder.join("BepInEx/plugins/F.dll").exists()); // source untouched
    assert!(f.mgr.prepare_install(&f.game.join("BepInEx"), None).is_err());
}

#[test]
fn backup_profiles() {
    let f = fx(3);
    w(&f.game.join("user/profiles/abc.json"), b"{}");
    let out = f.mgr.backup_profiles().unwrap();
    let za = zip::ZipArchive::new(std::fs::File::open(out).unwrap()).unwrap();
    assert_eq!(za.file_names().map(|n| n.unwrap().to_string()).collect::<Vec<_>>(), vec!["profiles/abc.json"]);
}

#[test]
fn export_list_has_forge_links() {
    let mut f = fx(3);
    let z = make_zip(&f.dl.join("o.zip"), &[("BepInEx/plugins/ORBIT/ORBIT.dll", b"BepInEx")]);
    let mut plan = f.mgr.prepare_install(&z, Some(&ForgeMeta { id: 2706, name: "ORBIT".into(), version: "3.0.0".into(), ..Default::default() })).unwrap();
    f.mgr.execute_install(&mut plan, None, &[], true).unwrap();
    let out = f.mgr.export_preset("", &f.base.join("list.json")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(out).unwrap()).unwrap();
    assert_eq!(v["format_version"], 2);
    assert_eq!(v["mods"][0]["forge_id"], 2706);
}

// ---------------------------------------------------------------- combine & link
fn unitytoolkit_by_hand(game: &Path) {
    for r in ["BepInEx/plugins/UnityToolkit/UnityToolkit.dll", "BepInEx/plugins/UnityToolkit/UniTask.dll",
        "BepInEx/patchers/UnityToolkit/UnityToolkit-Prepatcher.dll"] {
        w(&game.join(r), b"x");
    }
}

#[test]
fn plugins_and_patchers_of_manual_install_become_one() {
    let mut f = fx(3);
    unitytoolkit_by_hand(&f.game);
    f.mgr.refresh();
    assert_eq!(f.mgr.mods.iter().map(|m| m.name.clone()).collect::<Vec<_>>(), vec!["UnityToolkit"]);
    assert_eq!(f.mgr.mods[0].files.len(), 3);
    let id = f.mgr.mods[0].id.clone();
    f.mgr.set_enabled(&id, false).unwrap();
    assert!(!f.game.join("BepInEx/patchers/UnityToolkit").exists());
    assert!(!f.game.join("BepInEx/plugins/UnityToolkit").exists());
}

#[test]
fn existing_split_entries_are_joined() {
    let mut f = fx(3);
    unitytoolkit_by_hand(&f.game);
    f.mgr.mods = vec![
        Mod { id: "p1".into(), name: "UnityToolkit".into(), source: "detected".into(), enabled: true,
            files: vec!["BepInEx/plugins/UnityToolkit/UnityToolkit.dll".into(), "BepInEx/plugins/UnityToolkit/UniTask.dll".into()], ..Default::default() },
        Mod { id: "p2".into(), name: "UnityToolkit".into(), source: "detected".into(), enabled: true,
            files: vec!["BepInEx/patchers/UnityToolkit/UnityToolkit-Prepatcher.dll".into()], ..Default::default() },
    ];
    f.mgr.presets.insert("Main".into(), vec!["p1".into(), "p2".into()]);
    f.mgr.save();
    f.mgr.refresh();
    assert_eq!(f.mgr.mods.len(), 1);
    assert_eq!(f.mgr.mods[0].files.len(), 3);
    assert_eq!(f.mgr.presets["Main"], vec![f.mgr.mods[0].id.clone()]);
}

#[test]
fn two_unrelated_plugins_are_not_linked() {
    let mut f = fx(3);
    w(&f.game.join("BepInEx/plugins/Alpha/Alpha.dll"), b"x");
    w(&f.game.join("BepInEx/plugins/AlphaBeta/AlphaBeta.dll"), b"x");
    f.mgr.refresh();
    assert_eq!(f.mgr.mods.len(), 2);
}

fn two_entries(f: &mut Fx) -> (String, String) {
    w(&f.game.join("BepInEx/plugins/ThingClient/a.dll"), b"x");
    w(&f.game.join("user/mods/OtherName-Server/package.json"), br#"{"name":"OtherName","version":"2.0"}"#);
    f.mgr.refresh();
    assert_eq!(f.mgr.mods.len(), 2);
    (f.mgr.mods[0].id.clone(), f.mgr.mods[1].id.clone())
}

#[test]
fn combine_enabled() {
    let mut f = fx(3);
    let (a, b) = two_entries(&mut f);
    f.mgr.save_preset("P", true);
    let merged = f.mgr.merge_mods(&[a, b], Some("Thing")).unwrap();
    assert_eq!(f.mgr.mods.len(), 1);
    assert_eq!(merged.name, "Thing");
    assert_eq!(f.mgr.kind(&merged), "Client + Server");
    assert_eq!(merged.version, "2.0");
    assert_eq!(f.mgr.presets["P"], vec![merged.id.clone()]);
    f.mgr.refresh();
    assert_eq!(f.mgr.mods.len(), 1);
    f.mgr.set_enabled(&merged.id, false).unwrap();
    assert!(!f.game.join("user/mods/OtherName-Server").exists());
    assert!(!f.game.join("BepInEx/plugins/ThingClient").exists());
}

#[test]
fn combine_mixed_and_all_disabled() {
    let mut f = fx(3);
    let (a, b) = two_entries(&mut f);
    f.mgr.set_enabled(&b, false).unwrap();
    let merged = f.mgr.merge_mods(&[a, b], None).unwrap();
    assert!(merged.enabled);
    assert!(f.game.join("user/mods/OtherName-Server/package.json").is_file());

    let mut f = fx(3);
    let (a, b) = two_entries(&mut f);
    f.mgr.set_enabled(&a, false).unwrap();
    f.mgr.set_enabled(&b, false).unwrap();
    let merged = f.mgr.merge_mods(&[a.clone(), b], Some("Thing")).unwrap();
    assert!(!merged.enabled);
    f.mgr.refresh();
    assert_eq!(f.mgr.mods.len(), 1);
    let id = f.mgr.mods[0].id.clone();
    f.mgr.set_enabled(&id, true).unwrap();
    assert!(f.game.join("BepInEx/plugins/ThingClient/a.dll").is_file());
    assert!(f.game.join("user/mods/OtherName-Server/package.json").is_file());
    assert!(f.mgr.merge_mods(&[a], None).is_err());
}

// ---------------------------------------------------------------- SPT 4.x
#[test]
fn spt4_layout_and_archives() {
    let mut f = fx(4);
    assert_eq!(f.mgr.spt.layout, 4);
    assert_eq!(f.mgr.server_mods_rel(), "SPT/user/mods");
    assert_eq!(f.mgr.spt.spt_version(), "4.0.2");
    assert_eq!(f.mgr.spt.server_exe().unwrap(), f.game.join("SPT/SPT.Server.exe"));
    let (w1, _, m) = install(&mut f, "New-1.0.0.zip", &[("SPT/user/mods/New/New.dll", b"SPTarkov.Server.Core"), ("BepInEx/plugins/New.dll", b"BepInEx")]);
    assert!(w1.is_empty());
    assert!(m.files.contains(&"SPT/user/mods/New/New.dll".to_string()));
    let (w2, _, m) = install(&mut f, "Old.zip", &[("user/mods/Old/package.json", br#"{"name":"Old"}"#)]);
    assert!(m.files.contains(&"SPT/user/mods/Old/package.json".to_string()));
    assert!(w2.iter().any(|x| x.contains("3.x")));
    let (_, _, m) = install(&mut f, "Srv-1.0.zip", &[("Srv/Srv.dll", b"..SPTarkov.Server.Core..")]);
    assert_eq!(files(&m), vec!["SPT/user/mods/Srv/Srv.dll"]);
}

#[test]
fn detect_spt4_server_mod() {
    let mut f = fx(4);
    w(&f.game.join("SPT/user/mods/Manual4/Manual4.dll"), b"x");
    f.mgr.refresh();
    assert_eq!(f.mgr.mods.iter().map(|m| m.name.clone()).collect::<Vec<_>>(), vec!["Manual4"]);
    assert_eq!(f.mgr.kind(&f.mgr.mods[0]), "Server");
}

// ---------------------------------------------------------------- SPT_Runtime (Linux)
fn runtime_game(base: &Path) -> PathBuf {
    let g = base.join("SPT");
    w(&g.join("BepInEx/plugins/spt/x"), b"");
    w(&g.join("EscapeFromTarkov.exe"), b"MZ");
    std::fs::create_dir_all(g.join("SPT_Runtime/user/mods")).unwrap();
    std::fs::create_dir_all(g.join("SPT_Runtime/SPT_Data")).unwrap();
    w(&g.join("SPT_Runtime/SPT.Server"), b"ELF");
    g
}

#[test]
fn runtime_subfolder() {
    let t = tempfile::tempdir().unwrap();
    let g = runtime_game(t.path());
    let dl = t.path().join("dl");
    std::fs::create_dir_all(&dl).unwrap();
    let mut mgr = ModManager::new(&g, null_log());
    assert_eq!(mgr.server_mods_rel(), "SPT_Runtime/user/mods");
    assert_eq!(mgr.spt.server_exe().unwrap(), g.join("SPT_Runtime/SPT.Server"));
    assert!(looks_like_spt(&g));
    // Orbit-style archive: client under BepInEx/, server under SPT_Runtime/
    let z = make_zip(&dl.join("Orbit-1.0.0.zip"), &[("BepInEx/plugins/Orbit/Orbit.dll", b"BepInEx"),
        ("SPT_Runtime/user/mods/Orbit/Orbit.Server.dll", b"SPTarkov.Server.Core"),
        ("SPT_Runtime/user/mods/Orbit/config/config.json", b"{}"), ("README.md", b"x")]);
    let mut plan = mgr.prepare_install(&z, None).unwrap();
    let mut d = plan.dest_rels();
    d.sort();
    assert_eq!(d, vec!["BepInEx/plugins/Orbit/Orbit.dll", "SPT_Runtime/user/mods/Orbit/Orbit.Server.dll", "SPT_Runtime/user/mods/Orbit/config/config.json"]);
    assert!(plan.warnings.is_empty());
    let m = mgr.execute_install(&mut plan, None, &[], true).unwrap();
    assert_eq!(mgr.kind(&m), "Client + Server");
    // SPT/ wrapped differently: still lands in SPT_Runtime
    let z = make_zip(&dl.join("W.zip"), &[("Client files/BepInEx/plugins/W.dll", b"BepInEx"),
        ("Server files/SPT/user/mods/W/W.dll", b"SPTarkov.Server.Core"), ("Server files/odd/odd.bin", b"x")]);
    let plan = mgr.prepare_install(&z, None).unwrap();
    assert!(plan.dest_rels().contains(&"SPT_Runtime/user/mods/W/W.dll".to_string()));
    assert!(plan.warnings.iter().any(|w| w.contains("will NOT be installed")));
    assert!(!g.join("user").exists());
}

#[test]
fn runtime_halves_linked_and_follow_disabled_state() {
    let t = tempfile::tempdir().unwrap();
    let g = runtime_game(t.path());
    w(&g.join("BepInEx/plugins/SAIN/SAIN.dll"), b"x");
    let srv = g.join("SPT_Runtime/user/mods/Solarint-SAIN-ServerMod");
    w(&srv.join("SAIN.Server.dll"), b"x");
    w(&g.join("BepInEx/plugins/Other.dll"), b"x");
    let mut mgr = ModManager::new(&g, null_log());
    mgr.refresh();
    let mut names: Vec<String> = mgr.mods.iter().map(|m| m.name.clone()).collect();
    names.sort();
    assert_eq!(names, vec!["Other", "SAIN"]);
    let sain = mgr.mods.iter().find(|m| m.name == "SAIN").unwrap().clone();
    assert_eq!(mgr.kind(&sain), "Client + Server");
    mgr.set_enabled(&sain.id, false).unwrap();
    assert!(!srv.exists());
    mgr.set_enabled(&sain.id, true).unwrap();
    assert!(srv.join("SAIN.Server.dll").is_file());

    // client disabled earlier, server half found later -> disabled too
    let t2 = tempfile::tempdir().unwrap();
    let g = runtime_game(t2.path());
    w(&g.join("BepInEx/plugins/SAIN/SAIN.dll"), b"x");
    let srv = g.join("SPT_Runtime/user/mods/Solarint-SAIN-ServerMod");
    w(&srv.join("SAIN.Server.dll"), b"x");
    let mut mgr = ModManager::new(&g, null_log());
    mgr.mods = vec![Mod { id: "abc".into(), name: "SAIN".into(), source: "detected".into(), enabled: true,
        files: vec!["BepInEx/plugins/SAIN/SAIN.dll".into()], ..Default::default() }];
    mgr.save();
    mgr.set_enabled("abc", false).unwrap();
    mgr.refresh();
    assert_eq!(mgr.mods.len(), 1);
    assert!(!srv.exists());
    mgr.set_enabled("abc", true).unwrap();
    assert!(srv.join("SAIN.Server.dll").is_file());
}

// ---------------------------------------------------------------- SPT version
fn fake_versioned_dll(path: &Path, version: &str) {
    let mut blob = b"MZ".to_vec();
    blob.extend(vec![0u8; 200]);
    blob.extend("ProductVersion".encode_utf16().flat_map(|u| u.to_le_bytes()));
    blob.extend([0, 0, 0, 0]);
    blob.extend(version.encode_utf16().flat_map(|u| u.to_le_bytes()));
    blob.extend(vec![0u8; 64]);
    w(path, &blob);
}

#[test]
fn spt_version_detection() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path().join("SPT");
    w(&r.join("EscapeFromTarkov.exe"), b"MZ");
    std::fs::create_dir_all(r.join("BepInEx/plugins/spt")).unwrap();
    std::fs::create_dir_all(r.join("SPT_Runtime/user/mods")).unwrap();
    assert_eq!(SptInstall::new(&r).spt_version(), "");
    fake_versioned_dll(&r.join("BepInEx/plugins/spt/spt-core.dll"), "1.0.0.0");
    assert_eq!(SptInstall::new(&r).spt_version(), ""); // library versions aren't SPT versions
    fake_versioned_dll(&r.join("SPT_Runtime/SPTarkov.Server.Core.dll"), "4.1.6+8c2f1e0");
    let (v, src) = SptInstall::new(&r).spt_version_info();
    assert_eq!(v, "4.1.6");
    assert!(src.contains("SPTarkov.Server.Core.dll"));
    w(&r.join("SPT_Runtime/SPT_Data/Server/somewhere/core.json"), br#"{"sptVersion": "4.0.2+abc"}"#);
    assert_eq!(SptInstall::new(&r).spt_version(), "4.0.2");
    let s = SptInstall::new(&r);
    s.set_version_override("4.1.6");
    assert_eq!(s.spt_version_info(), ("4.1.6".to_string(), "set in Settings".to_string()));
}

// ---------------------------------------------------------------- add-ons
struct Orbit {
    _t: tempfile::TempDir,
    root: PathBuf,
    dl: PathBuf,
    mgr: ModManager,
    orbit: Mod,
    cfg: PathBuf,
}

fn orbit() -> Orbit {
    let t = tempfile::tempdir().unwrap();
    let root = runtime_game(t.path());
    let dl = t.path().join("dl");
    std::fs::create_dir_all(&dl).unwrap();
    let mut mgr = ModManager::new(&root, null_log());
    let z = make_zip(&dl.join("ORBIT-3.0.0.zip"), &[("BepInEx/plugins/ORBIT/ORBIT.dll", b"BepInEx"),
        ("SPT_Runtime/user/mods/ORBIT/Orbit.Server.dll", b"SPTarkov.Server.Core"),
        ("SPT_Runtime/user/mods/ORBIT/config/config.json", br#"{"default": 1}"#)]);
    let mut plan = mgr.prepare_install(&z, None).unwrap();
    let orbit = mgr.execute_install(&mut plan, None, &[], true).unwrap();
    let cfg = root.join("SPT_Runtime/user/mods/ORBIT/config/config.json");
    Orbit { _t: t, root, dl, mgr, orbit, cfg }
}

impl Orbit {
    fn install(&mut self, name: &str, files: &[(&str, &[u8])], forge: Option<ForgeMeta>, keep: bool, check: impl Fn(&ctmm::manager::InstallPlan)) -> Mod {
        let z = make_zip(&self.dl.join(name), files);
        let mut plan = self.mgr.prepare_install(&z, forge.as_ref()).unwrap();
        check(&plan);
        let ov = plan.overlapping.clone();
        self.mgr.execute_install(&mut plan, None, &ov, keep).unwrap()
    }
    fn live_like(&mut self) -> Mod {
        let oid = self.orbit.id.clone();
        self.install("Live-Like-1.4.0.zip", &[("SPT_Runtime/user/mods/ORBIT/config/config.json", br#"{"livelike": 1}"#),
            ("SPT_Runtime/user/mods/ORBIT/config/routes/customs.json", b"[]")], None, true, move |p| {
            assert!(p.overlapping.is_empty()); // NOT an update of ORBIT
            assert_eq!(p.addon_of, vec![oid.clone()]);
        })
    }
    fn cfg(&self) -> String {
        std::fs::read_to_string(&self.cfg).unwrap()
    }
}

#[test]
fn manual_addon_keeps_main_mod_and_restores_original() {
    let mut o = orbit();
    let addon = o.live_like();
    assert!(o.mgr.get(&o.orbit.id).is_some());
    assert_eq!(addon.parent_id, o.orbit.id);
    assert_eq!(addon.overrides, vec!["SPT_Runtime/user/mods/ORBIT/config/config.json"]);
    assert_eq!(o.cfg(), r#"{"livelike": 1}"#);
    o.mgr.set_enabled(&addon.id, false).unwrap();
    assert_eq!(o.cfg(), r#"{"default": 1}"#);
    assert!(!o.root.join("SPT_Runtime/user/mods/ORBIT/config/routes").exists());
    o.mgr.set_enabled(&addon.id, true).unwrap();
    assert_eq!(o.cfg(), r#"{"livelike": 1}"#);
    o.mgr.uninstall(&addon.id, false).unwrap();
    assert_eq!(o.cfg(), r#"{"default": 1}"#);
    assert!(o.root.join("BepInEx/plugins/ORBIT/ORBIT.dll").is_file());
    assert!(!o.mgr.ov_store(&addon.id).exists());
}

#[test]
fn addon_with_its_own_dll_in_parent_folder() {
    let mut o = orbit();
    let fika = o.install("ORBIT-Fika-Addon-1.0.zip", &[("BepInEx/plugins/ORBIT/ORBIT.Fika.dll", b"BepInEx")], None, true, |_| {});
    assert_eq!(fika.parent_id, o.orbit.id);
    o.mgr.uninstall(&fika.id, false).unwrap();
    assert!(o.root.join("BepInEx/plugins/ORBIT/ORBIT.dll").is_file());
    assert!(!o.root.join("BepInEx/plugins/ORBIT/ORBIT.Fika.dll").exists());
}

fn update_with_addon(keep: bool, expect: &str) {
    let mut o = orbit();
    let addon = o.live_like();
    let (oid, aid) = (o.orbit.id.clone(), addon.id.clone());
    let new = o.install("ORBIT-3.1.0.zip", &[("BepInEx/plugins/ORBIT/ORBIT.dll", b"BepInEx v2"),
        ("SPT_Runtime/user/mods/ORBIT/Orbit.Server.dll", b"SPTarkov.Server.Core v2"),
        ("SPT_Runtime/user/mods/ORBIT/config/config.json", br#"{"default": 2}"#)], None, keep, move |p| {
        assert_eq!(p.overlapping, vec![oid.clone()]); // a real update of ORBIT
        assert!(p.addon_of.contains(&aid));           // the add-on is left alone
    });
    assert!(o.mgr.get(&o.orbit.id).is_none());
    assert_eq!(o.cfg(), r#"{"livelike": 1}"#);
    o.mgr.uninstall(&addon.id, false).unwrap();
    assert_eq!(o.cfg(), expect);
    assert_eq!(std::fs::read(o.root.join("BepInEx/plugins/ORBIT/ORBIT.dll")).unwrap(), b"BepInEx v2");
    assert_eq!(o.mgr.mods.len(), 1);
    assert_eq!(o.mgr.mods[0].id, new.id);
}

#[test]
fn updating_main_mod_with_addon() {
    update_with_addon(false, r#"{"default": 2}"#);
    update_with_addon(true, r#"{"default": 1}"#); // the user's own ORBIT config survives
}

#[test]
fn forge_addon_never_replaces_parent() {
    let mut o = orbit();
    let oid = o.orbit.id.clone();
    o.mgr.mods.iter_mut().find(|m| m.id == oid).unwrap().forge_id = 2706;
    o.mgr.save();
    let meta = |v: &str| ForgeMeta { addon_id: 135, parent_forge_id: 2706, name: "Live-Like".into(), version: v.into(), ..Default::default() };
    let a = o.install("whatever.zip", &[("BepInEx/plugins/ORBIT/ORBIT.dll", b"BepInEx weird")], Some(meta("1.4.0")), true, |_| {});
    assert!(o.mgr.get(&oid).is_some());
    assert_eq!((a.parent_id.as_str(), a.forge_addon_id, a.forge_id), (oid.as_str(), 135, 0));
    let aid = a.id.clone();
    o.install("whatever2.zip", &[("BepInEx/plugins/ORBIT/ORBIT.dll", b"BepInEx weirder")], Some(meta("1.5.0")), true, move |p| {
        assert_eq!(p.overlapping, vec![aid.clone()]);
    });
    assert!(o.mgr.get(&oid).is_some());
}

#[test]
fn plain_update_still_detected() {
    let mut o = orbit();
    let oid = o.orbit.id.clone();
    o.install("ORBIT-3.0.1.zip", &[("BepInEx/plugins/ORBIT/ORBIT.dll", b"BepInEx v3"),
        ("SPT_Runtime/user/mods/ORBIT/Orbit.Server.dll", b"srv v3")], None, true, move |p| {
        assert_eq!(p.overlapping, vec![oid.clone()]);
    });
}

// ---------------------------------------------------------------- find_installed
#[test]
fn find_installed_rules() {
    let mut f = fx(3);
    let (_, _, sain) = install(&mut f, "SAIN-4.5.1.zip", &[("BepInEx/plugins/SAIN/SAIN.dll", b"BepInEx")]);
    f.mgr.link_forge(&sain.id, 791, "");
    assert_eq!(f.mgr.find_installed(791, &["SAIN - Solarint's AI Modifications", "SAIN"]).unwrap().id, sain.id);
    assert!(f.mgr.find_installed(9999, &["SAIN - Some Preset Pack For Hard Bots", "SAIN"]).is_none());
    let (_, _, a) = install(&mut f, "A.zip", &[("BepInEx/plugins/Thing.dll", b"BepInEx")]);
    let (_, _, b) = install(&mut f, "B.zip", &[("BepInEx/plugins/Thing Extended.dll", b"BepInEx")]);
    f.mgr.rename(&a.id, "Thing");
    f.mgr.rename(&b.id, "Thing Extended");
    assert_eq!(f.mgr.find_installed(1, &["Thing Extended", "Thing"]).unwrap().id, b.id);
    assert_eq!(f.mgr.find_installed(2, &["Thing", "Thing"]).unwrap().id, a.id);
}

// ---------------------------------------------------------------- add-ons from mod lists
#[test]
fn addon_finds_hand_installed_parent_by_name() {
    // main mod installed by hand (not linked to the Forge); the add-on has its own folder
    let mut f = fx(4);
    let (_, _, orbit) = install(&mut f, "ORBIT.zip", &[("BepInEx/plugins/ORBIT/ORBIT.dll", b"BepInEx")]);
    f.mgr.rename(&orbit.id, "ORBIT");
    assert_eq!(f.mgr.get(&orbit.id).unwrap().forge_id, 0);
    let z = make_zip(&f.dl.join("fika.zip"), &[("BepInEx/plugins/ORBIT-Fika/OrbitFika.dll", b"BepInEx")]);
    let meta = ForgeMeta { addon_id: 123, parent_forge_id: 2706, parent_name: "ORBIT".into(), name: "ORBIT Fika Add-on".into(),
                           version: "1.2.0".into(), ..Default::default() };
    let mut plan = f.mgr.prepare_install(&z, Some(&meta)).unwrap();
    assert_eq!(plan.addon_of, vec![orbit.id.clone()]);
    assert!(plan.overlapping.is_empty());
    let a = f.mgr.execute_install(&mut plan, None, &[], true).unwrap();
    assert_eq!(a.parent_id, orbit.id);
    assert_eq!(f.mgr.get(&orbit.id).unwrap().forge_id, 2706); // main mod now linked too
    // and a later list import finds it by id
    assert_eq!(f.mgr.find_installed(2706, &[]).unwrap().id, orbit.id);
}

#[test]
fn addon_without_known_parent_stays_standalone() {
    let mut f = fx(4);
    let z = make_zip(&f.dl.join("x.zip"), &[("BepInEx/plugins/Lonely/Lonely.dll", b"BepInEx")]);
    let meta = ForgeMeta { addon_id: 5, parent_forge_id: 999, parent_name: "Not Installed".into(), name: "Lonely".into(), ..Default::default() };
    let mut plan = f.mgr.prepare_install(&z, Some(&meta)).unwrap();
    let a = f.mgr.execute_install(&mut plan, None, &[], true).unwrap();
    assert!(a.parent_id.is_empty());
}

// ---------------------------------------------------------------- rename to CTMM
#[test]
fn old_data_folder_is_moved_to_ctmm() {
    let tmp = tempfile::tempdir().unwrap();
    let game = make_spt(&tmp.path().join("SPT"), 4);
    // a setup made by version 2.0 or older
    {
        let mut mgr = ModManager::new(&game, null_log());
        let z = make_zip(&tmp.path().join("a.zip"), &[("BepInEx/plugins/A/A.dll", b"BepInEx")]);
        let mut plan = mgr.prepare_install(&z, None).unwrap();
        let m = mgr.execute_install(&mut plan, None, &[], true).unwrap();
        mgr.set_enabled(&m.id, false).unwrap();
    }
    std::fs::rename(game.join("CTMM"), game.join("CavanModManager")).unwrap();
    assert!(!game.join("CTMM").exists());
    // the old folder is still used while it hasn't been moved...
    assert_eq!(SptInstall::new(&game).data_dir(), game.join("CavanModManager"));
    // ...and opening the folder moves it, keeping mods, on/off state and disabled files
    let mgr = ModManager::new(&game, null_log());
    assert!(game.join("CTMM/manifest.json").is_file() && !game.join("CavanModManager").exists());
    assert_eq!(mgr.mods.len(), 1);
    assert!(!mgr.mods[0].enabled);
    assert!(mgr.storage(&mgr.mods[0].id).join("BepInEx/plugins/A/A.dll").is_file());
}

// ---------------------------------------------------------------- SPT's own files aren't mods
#[test]
fn spt_and_tushonka_core_files_are_not_mods() {
    let tmp = tempfile::tempdir().unwrap();
    let game = make_spt(&tmp.path().join("SPT"), 4);
    let plugins = game.join("BepInEx/plugins");
    for (dir, files) in [
        ("SPTushonka", vec!["sptushonka-core.dll", "sptushonka-custom.dll", "sptushonka-singleplayer.dll"]),
        ("CoreRenamed", vec!["x-core.dll", "x-common.dll", "x-reflection.dll", "x-debugging.dll"]),
        ("RealMod", vec!["RealMod.dll"]),
    ] {
        for f in files {
            w(&plugins.join(dir).join(f), b"BepInEx");
        }
    }
    w(&game.join("BepInEx/patchers/sptushonka-prepatch.dll"), b"BepInEx");
    w(&game.join("BepInEx/patchers/SP-Tushonka.Patcher.dll"), b"BepInEx");
    let mut mgr = ModManager::new(&game, null_log());
    mgr.refresh();
    let names: Vec<&str> = mgr.mods.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, vec!["RealMod"], "{names:?}");
    assert!(ctmm::manager::is_core_name("SPTushonka") && ctmm::manager::is_core_name("sp-tushonka.dll"));
    assert!(!ctmm::manager::is_core_name("SAIN") && !ctmm::manager::is_core_name("SPTRealism"));
}

#[test]
fn old_sptushonka_entry_is_dropped_and_its_files_restored() {
    let tmp = tempfile::tempdir().unwrap();
    let game = make_spt(&tmp.path().join("SPT"), 4);
    let core = game.join("BepInEx/plugins/SPTushonka/sptushonka-core.dll");
    w(&core, b"BepInEx");
    // an older version listed it as a mod, and it was turned off (files moved out of the game)
    let mut mgr = ModManager::new(&game, null_log());
    mgr.mods.push(Mod { id: "core1".into(), name: "SPTushonka".into(), enabled: true, source: "detected".into(),
                        files: vec!["BepInEx/plugins/SPTushonka/sptushonka-core.dll".into()], ..Default::default() });
    mgr.set_enabled("core1", false).unwrap();
    mgr.presets.insert("P".into(), vec!["core1".into()]);
    mgr.save();
    assert!(!core.exists());
    let mut mgr = ModManager::new(&game, null_log());
    mgr.refresh();
    assert!(core.is_file(), "SPT's file is back in place");
    assert!(mgr.mods.is_empty());
    assert!(mgr.presets["P"].is_empty());
}
