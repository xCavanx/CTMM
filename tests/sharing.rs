//! Mod packs, mod lists and the server runner.

use ctmm::config::AppConfig;
use ctmm::manager::{ForgeMeta, Mod, ModManager};
use ctmm::modpack::{self, ExportOptions};
use ctmm::runner::{self, Which};
use ctmm::spt::SptInstall;
use ctmm::util::*;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

fn w(p: &Path, d: &[u8]) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, d).unwrap();
}

fn make_zip(path: &Path, files: &[(&str, &[u8])]) -> PathBuf {
    let mut zw = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (n, d) in files {
        zw.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(d).unwrap();
    }
    zw.finish().unwrap();
    path.to_path_buf()
}

fn spt(root: &Path, kind: &str) -> ModManager {
    w(&root.join("EscapeFromTarkov.exe"), b"MZ");
    std::fs::create_dir_all(root.join("BepInEx/plugins/spt")).unwrap();
    std::fs::create_dir_all(root.join("BepInEx/config")).unwrap();
    match kind {
        "runtime" => { std::fs::create_dir_all(root.join("SPT_Runtime/user/mods")).unwrap(); w(&root.join("SPT_Runtime/SPT.Server"), b"x"); }
        "spt4" => { std::fs::create_dir_all(root.join("SPT/user/mods")).unwrap(); w(&root.join("SPT/SPT.Server.exe"), b"MZ"); }
        _ => { std::fs::create_dir_all(root.join("user/mods")).unwrap(); w(&root.join("SPT.Server.exe"), b"MZ"); }
    }
    ModManager::new(root, null_log())
}

fn install(m: &mut ModManager, dl: &Path, name: &str, files: &[(&str, &[u8])], forge: Option<ForgeMeta>) -> Mod {
    let mut plan = m.prepare_install(&make_zip(&dl.join(name), files), forge.as_ref()).unwrap();
    m.execute_install(&mut plan, None, &[], true).unwrap()
}

fn populate(m: &mut ModManager, dl: &Path) -> (Mod, Mod, Mod) {
    let a = install(m, dl, "SAIN-4.5.1.zip", &[("BepInEx/plugins/SAIN/SAIN.dll", b"BepInEx-sain"),
        ("BepInEx/plugins/SAIN/Presets/hard.json", br#"{"hard": true}"#), ("SPT/user/mods/SAIN-Server/SAIN.Server.dll", b"SPTarkov.Server.Core")],
        Some(ForgeMeta { id: 791, url: "https://sp-mod.com/mod/791/sain".into(), ..Default::default() }));
    let b = install(m, dl, "Loot-1.0.zip", &[("BepInEx/plugins/Loot.dll", b"BepInEx-loot")], None);
    let c = install(m, dl, "Big-2.0.zip", &[("BepInEx/plugins/Big/models.bundle", &[0u8; 4096])], None);
    m.set_enabled(&b.id, false).unwrap();
    m.save_preset("Hardcore", true);
    (a, b, c)
}

fn no() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}
fn opts(server: Option<&str>, configs: bool) -> ExportOptions {
    ExportOptions { title: "My mods".into(), include_profiles: true, include_configs: configs, server_folder: server.map(String::from) }
}
fn names(zip: &Path) -> Vec<String> {
    let za = zip::ZipArchive::new(std::fs::File::open(zip).unwrap()).unwrap();
    za.file_names().map(|n| n.unwrap().to_string()).collect()
}

#[test]
fn modpack_roundtrip_to_other_layout_and_unzip_by_hand() {
    let t = tempfile::tempdir().unwrap();
    let dl = t.path().join("dl");
    std::fs::create_dir_all(&dl).unwrap();
    let mut src = spt(&t.path().join("Src"), "runtime");
    populate(&mut src, &dl);
    w(&src.root().join("BepInEx/config/me.sol.sain.cfg"), b"Difficulty = Hard");
    w(&src.root().join("BepInEx/config/BepInEx.cfg"), b"core");
    let ids: Vec<String> = src.mods.iter().map(|m| m.id.clone()).collect();
    let pack = modpack::export_modpack(&src, &ids, &t.path().join("pack.zip"), &opts(None, true), &|_, _| {}, &no()).unwrap();
    let n = names(&pack);
    assert!(n.contains(&"SPT_Runtime/user/mods/SAIN-Server/SAIN.Server.dll".to_string()));
    assert!(n.contains(&"BepInEx/plugins/SAIN/SAIN.dll".to_string()));
    assert!(n.contains(&"_disabled/BepInEx/plugins/Loot.dll".to_string()));
    assert!(n.contains(&"BepInEx/config/me.sol.sain.cfg".to_string()));
    assert!(!n.iter().any(|x| x.ends_with("BepInEx.cfg")));
    assert!(n.contains(&"README.txt".to_string()));
    let man = modpack::read_manifest(&pack).unwrap();
    assert_eq!(man["mods"].as_array().unwrap().len(), 3);
    {   // big assets are stored, not deflated
        let mut za = zip::ZipArchive::new(std::fs::File::open(&pack).unwrap()).unwrap();
        assert_eq!(za.by_name("BepInEx/plugins/Big/models.bundle").unwrap().compression(), zip::CompressionMethod::Stored);
        let mut readme = String::new();
        za.by_name("README.txt").unwrap().read_to_string(&mut readme).unwrap();
        assert!(readme.contains("SPT_Runtime/user/mods"));
    }
    // a friend with standard SPT 4 imports it
    let mut dst = spt(&t.path().join("Dst"), "spt4");
    let r = modpack::import_modpack(&mut dst, &pack, true, true, &|_, _| {}, &no()).unwrap();
    assert_eq!((r.installed.len(), r.profiles.clone()), (3, vec!["Hardcore".to_string()]));
    assert_eq!(std::fs::read(dst.root().join("SPT/user/mods/SAIN-Server/SAIN.Server.dll")).unwrap(), b"SPTarkov.Server.Core");
    assert_eq!(std::fs::read_to_string(dst.root().join("BepInEx/config/me.sol.sain.cfg")).unwrap(), "Difficulty = Hard");
    let sain = dst.mods.iter().find(|m| m.name == "SAIN").unwrap();
    assert_eq!((sain.version.as_str(), sain.forge_id), ("4.5.1", 791));
    let loot = dst.mods.iter().find(|m| m.name == "Loot").unwrap().clone();
    assert!(!loot.enabled);
    assert!(dst.storage(&loot.id).join("BepInEx/plugins/Loot.dll").is_file());
    let mut hard: Vec<String> = dst.presets["Hardcore"].iter().map(|i| dst.get(i).unwrap().name.clone()).collect();
    hard.sort();
    assert_eq!(hard, vec!["Big", "SAIN"]);
    assert_eq!(std::fs::read_dir(dst.work_dir()).unwrap().count(), 0);
    // importing twice keeps one copy, renames profiles
    modpack::import_modpack(&mut dst, &pack, true, true, &|_, _| {}, &no()).unwrap();
    assert_eq!(dst.mods.len(), 3);
    assert!(dst.presets.contains_key("Hardcore (pack)"));
    // a friend just unzips the enabled-mods pack (server folder renamed for standard SPT 4)
    let en: Vec<String> = src.mods.iter().filter(|m| m.enabled).map(|m| m.id.clone()).collect();
    let share = modpack::export_modpack(&src, &en, &t.path().join("share"), &opts(Some("SPT"), true), &|_, _| {}, &no()).unwrap();
    assert_eq!(share.extension().unwrap(), "zip");
    let n = names(&share);
    assert!(n.contains(&"SPT/user/mods/SAIN-Server/SAIN.Server.dll".to_string()));
    assert!(!n.iter().any(|x| x.starts_with("_disabled")));
    let n3 = names(&modpack::export_modpack(&src, &en, &t.path().join("spt3.zip"), &opts(Some(""), false), &|_, _| {}, &no()).unwrap());
    assert!(n3.contains(&"user/mods/SAIN-Server/SAIN.Server.dll".to_string()));
    assert!(!n3.iter().any(|x| x.contains("config/")));
}

#[test]
fn modpack_v1_and_unsafe_and_cancel() {
    let t = tempfile::tempdir().unwrap();
    let mut m = spt(&t.path().join("Dst"), "spt4");
    let v1 = make_zip(&t.path().join("v1.zip"), &[("mods/001-A/game/BepInEx/plugins/A.dll", b"a"),
        ("mods/001-A/server/user/mods/A/A.dll", b"srv"),
        ("cavan-modpack.json", br#"{"format":"cavan-spt-modpack","format_version":1,"mods":[{"key":"001-A","name":"A","version":"1.0","files":["game/BepInEx/plugins/A.dll","server/user/mods/A/A.dll"]}]}"#)]);
    let r = modpack::import_modpack(&mut m, &v1, true, true, &|_, _| {}, &no()).unwrap();
    let mut f = m.get(&r.installed[0]).unwrap().files.clone();
    f.sort();
    assert_eq!(f, vec!["BepInEx/plugins/A.dll", "SPT/user/mods/A/A.dll"]);
    let evil = make_zip(&t.path().join("evil.zip"), &[("../../evil.txt", b"x"), ("BepInEx/plugins/Ok.dll", b"ok"),
        ("cavan-modpack.json", br#"{"format":"cavan-spt-modpack","format_version":2,"mods":[{"key":"k","name":"Ok","files":["../../evil.txt","BepInEx/plugins/Ok.dll"]}]}"#)]);
    let r = modpack::import_modpack(&mut m, &evil, true, true, &|_, _| {}, &no()).unwrap();
    assert_eq!(m.get(&r.installed[0]).unwrap().files, vec!["BepInEx/plugins/Ok.dll"]);
    assert!(!t.path().join("evil.txt").exists());
    assert!(modpack::read_manifest(&make_zip(&t.path().join("n.zip"), &[("BepInEx/plugins/A.dll", b"x")])).is_none());
    let ids: Vec<String> = m.mods.iter().map(|x| x.id.clone()).collect();
    let cancel = Arc::new(AtomicBool::new(true));
    assert!(modpack::export_modpack(&m, &ids, &t.path().join("x.zip"), &opts(None, false), &|_, _| {}, &cancel).is_err());
    assert!(!t.path().join("x.zip").exists() && !t.path().join("x.zip.part").exists());
}

#[test]
fn modlist_resolve_offline_when_everything_is_installed() {
    let t = tempfile::tempdir().unwrap();
    let dl = t.path().join("dl");
    std::fs::create_dir_all(&dl).unwrap();
    let mut m = spt(&t.path().join("S"), "runtime");
    populate(&mut m, &dl);
    let out = m.export_preset("", &t.path().join("list.json")).unwrap();
    let data = ctmm::modlist::read_list(&out).unwrap();
    let entries = ctmm::modlist::resolve(&m, &data, "4.1.6"); // all installed: no network needed
    assert!(entries.iter().all(|e| e.status == ctmm::modlist::Status::Installed));
    assert_eq!(ctmm::modlist::profile_ids(&m, &entries).len(), 2);
    assert!(ctmm::modlist::read_list(&make_zip(&t.path().join("bad.json"), &[])).is_err());
}

#[test]
fn modlist_lists_addons_under_their_main_mod() {
    let t = tempfile::tempdir().unwrap();
    let dl = t.path().join("dl");
    std::fs::create_dir_all(&dl).unwrap();
    let mut m = spt(&t.path().join("S"), "runtime");
    let mut add = |m: &mut ModManager, zip: &str, file: &str, meta: ForgeMeta| {
        let z = make_zip(&dl.join(zip), &[(file, b"BepInEx")]);
        let mut p = m.prepare_install(&z, Some(&meta)).unwrap();
        m.execute_install(&mut p, None, &[], true).unwrap()
    };
    // main mods A and B, add-ons listed (in the file) after both
    add(&mut m, "a.zip", "BepInEx/plugins/A/A.dll", ForgeMeta { id: 1, name: "Alpha".into(), version: "1.0.0".into(), ..Default::default() });
    add(&mut m, "b.zip", "BepInEx/plugins/B/B.dll", ForgeMeta { id: 2, name: "Bravo".into(), version: "1.0.0".into(), ..Default::default() });
    let ab = add(&mut m, "ab.zip", "BepInEx/plugins/AB/AB.dll", ForgeMeta { addon_id: 11, parent_forge_id: 1, name: "Alpha Extra".into(), version: "1.0.0".into(), ..Default::default() });
    let bb = add(&mut m, "bb.zip", "BepInEx/plugins/BB/BB.dll", ForgeMeta { addon_id: 22, parent_forge_id: 2, name: "Bravo Extra".into(), version: "1.0.0".into(), ..Default::default() });
    assert!(!ab.parent_id.is_empty() && !bb.parent_id.is_empty());
    let out = m.export_preset("", &t.path().join("list.json")).unwrap();
    let data = ctmm::modlist::read_list(&out).unwrap();
    let names: Vec<String> = ctmm::modlist::resolve(&m, &data, "").into_iter().map(|e| e.name).collect();
    assert_eq!(names, vec!["Alpha", "Alpha Extra", "Bravo", "Bravo Extra"]);
}

// ---------------------------------------------------------------- runner (Linux, real processes)
#[cfg(target_os = "linux")]
mod run {
    use super::*;

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    fn setup() -> (tempfile::TempDir, PathBuf, u16) {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("SPT");
        w(&root.join("EscapeFromTarkov.exe"), b"MZ");
        std::fs::create_dir_all(root.join("BepInEx/plugins")).unwrap();
        std::fs::create_dir_all(root.join("user/mods")).unwrap();
        let port = free_port();
        w(&root.join("SPT_Data/Server/configs/http.json"), format!(r#"{{"ip":"127.0.0.1","port":{port}}}"#).as_bytes());
        // a fake server that listens on the SPT port until killed (python3 or nc)
        let listen = format!("python3 -c \"import socket,time; s=socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(('127.0.0.1',{port})); s.listen(); time.sleep(120)\"");
        w(&root.join("server.sh"), format!("#!/bin/bash\necho starting\n{listen}\n").as_bytes());
        w(&root.join("launcher.sh"), b"#!/bin/bash\necho launcher\n");
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(root.join("server.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        (t, root, port)
    }

    fn wait_for(mut f: impl FnMut() -> bool) -> bool {
        for _ in 0..80 {
            if f() { return true; }
            std::thread::sleep(Duration::from_millis(100));
        }
        false
    }

    #[test]
    fn scripts_plans_and_ports() {
        let (_t, root, port) = setup();
        let s = SptInstall::new(&root);
        assert_eq!(runner::find_script(&s, Which::Server).unwrap(), root.join("server.sh"));
        let mut cfg = AppConfig::default();
        let p = runner::plan_for(Which::Server, &cfg, &s).unwrap().unwrap();
        assert_eq!(p.source, "script");
        let p = runner::plan_for(Which::Game, &cfg, &s).unwrap().unwrap();
        assert!(matches!(&p.cmd, runner::Cmd::Argv(a) if a[0] == "bash")); // not executable -> bash
        cfg.server_command = "my-server --dir {game_dir}".into();
        let p = runner::plan_for(Which::Server, &cfg, &s).unwrap().unwrap();
        assert_eq!(p.source, "custom");
        assert!(p.shell_line().contains(&root.display().to_string()));
        assert_eq!(runner::server_port(&s), ("127.0.0.1".to_string(), port));
        assert!(runner::find_terminal("definitely-not-a-terminal-xyz").is_none());
    }

    #[test]
    fn start_detect_stop_without_and_with_terminal() {
        let _g = SERVER_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        if archive_has("python3").is_none() { return; }
        let (t, root, _) = setup();
        let s = SptInstall::new(&root);
        let mut cfg = AppConfig { server_in_terminal: false, ..Default::default() };
        assert!(!runner::server_status(&s).running);
        let plan = runner::plan_for(Which::Server, &cfg, &s).unwrap().unwrap();
        let (mut child, how) = runner::start(&plan, &cfg, &s).unwrap();
        assert!(how.contains("log file"));
        assert!(wait_for(|| runner::server_status(&s).port_open));
        let st = runner::server_status(&s);
        assert!(st.running && st.pids.contains(&child.id()));
        let (n, gone) = runner::stop_server(&s, Duration::from_secs(6));
        assert!(n >= 2 && gone);
        let _ = child.wait();
        assert!(!runner::server_status(&s).running);
        // terminal mode, with a fake "terminal" that just runs the command
        let fake = t.path().join("fake-term");
        w(&fake, b"#!/bin/bash\nexec \"$@\"\n");
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        cfg.server_in_terminal = true;
        cfg.terminal = fake.display().to_string();
        let (mut child, how) = runner::start(&plan, &cfg, &s).unwrap();
        assert!(how.contains("terminal"));
        assert!(wait_for(|| runner::server_status(&s).port_open));
        assert!(runner::pid_file(&s).is_file());
        let (_, gone) = runner::stop_server(&s, Duration::from_secs(6));
        assert!(gone);
        let _ = child.wait();
        assert!(!runner::server_status(&s).running);
    }

    #[test]
    fn detects_external_server_but_not_editors() {
        let _g = SERVER_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let (_t, root, _) = setup();
        let s = SptInstall::new(&root);
        let mut srv = std::process::Command::new("bash").args(["-c", "exec -a /games/SPT/SPT.Server sleep 60"]).spawn().unwrap();
        let mut editor = std::process::Command::new("bash").args(["-c", "exec -a less sleep 60", "x", "SPT.Server.json"]).spawn().unwrap();
        assert!(wait_for(|| runner::server_status(&s).pids.contains(&srv.id())));
        assert!(!runner::server_status(&s).pids.contains(&editor.id()));
        runner::stop_server(&s, Duration::from_secs(4));
        assert!(wait_for(|| srv.try_wait().unwrap().is_some()));
        assert!(editor.try_wait().unwrap().is_none());
        let _ = editor.kill();
        let _ = editor.wait();
    }

    /// Server detection is system-wide, so these tests mustn't run at the same time.
    static SERVER_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn archive_has(n: &str) -> Option<PathBuf> {
        ctmm::archive::which(n)
    }
}
