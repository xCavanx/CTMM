//! The window: sidebar, pages, status bar, background jobs, the install queue and launching SPT.

pub mod dialogs;
pub mod filedlg;
mod forge_page;
mod mods;
mod share;
pub mod theme;

use ctmm::config::AppConfig;
use ctmm::forge::{self, ForgeError, ForgeVersion, UpdateInfo};
use ctmm::manager::{ForgeMeta, InstallPlan, Mod, ModManager};
use ctmm::spt::{self, SptInstall};
use ctmm::util::*;
use ctmm::{modlist, modpack, runner};
use dialogs::{Ask, Dialog};
use egui::{Key, Modifiers, RichText};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use theme::*;

/// Runs on the UI thread with the app (sent back from worker threads).
pub type Cb = Box<dyn FnOnce(&mut App) + Send>;
/// Runs on the UI thread (dialog buttons, queue hooks).
pub type UiCb = Cb;

/// WAYLAND_DISPLAY, hidden from winit at start-up (see main.rs) and put back once the window is open.
pub static SAVED_WAYLAND_DISPLAY: std::sync::OnceLock<std::ffi::OsString> = std::sync::OnceLock::new();

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn try_lock<T>(m: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    match m.try_lock() {
        Ok(g) => Some(g),
        Err(std::sync::TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Mods,
    Browse,
    Share,
}

pub struct LogLine {
    pub time: String,
    pub msg: String,
    pub level: Level,
}

#[derive(Default, Clone)]
pub struct Progress {
    pub label: String,
    pub done: u64,
    pub total: u64,
    pub bytes: bool,
}

/// Handed to background work: progress, cancel flag.
pub struct JobCtx {
    pub progress: Arc<Mutex<Progress>>,
    pub cancel: Arc<AtomicBool>,
    pub egui: egui::Context,
}

impl JobCtx {
    pub fn prog(&self, done: u64, total: u64) {
        {
            let mut p = lock(&self.progress);
            p.done = done;
            p.total = total;
        }
        self.egui.request_repaint_after(Duration::from_millis(60));
    }
    pub fn set_label(&self, label: &str, bytes: bool) {
        let mut p = lock(&self.progress);
        p.label = label.to_string();
        p.bytes = bytes;
    }
}

/// A download from the Forge waiting in the install queue.
#[derive(Clone, Debug)]
pub struct ForgeJob {
    pub mod_id: u64,
    pub addon_id: u64,
    pub parent_forge_id: u64,
    /// Add-ons: name of the main mod (found by name if it isn't linked to the Forge).
    pub parent_name: String,
    pub name: String,
    pub author: String,
    pub url: String,
    pub version: ForgeVersion,
    pub auto: bool,
}

pub enum QueueItem {
    Path(PathBuf),
    Forge(ForgeJob),
}

/// What the UI shows, copied from the manager after every change (so drawing never waits on a job).
#[derive(Default, Clone)]
pub struct Snap {
    pub mods: Vec<Mod>,
    pub kinds: HashMap<String, &'static str>,
    pub presets: BTreeMap<String, Vec<String>>,
    pub active: String,
    pub dirty: bool,
    pub changes: usize,
    pub spt_version: String,
    pub server_mods_rel: String,
    pub has_folders: bool,
    pub can_server: bool,
    pub can_game: bool,
}

impl Snap {
    pub fn get(&self, id: &str) -> Option<&Mod> {
        self.mods.iter().find(|m| m.id == id)
    }
    pub fn kind(&self, id: &str) -> &'static str {
        self.kinds.get(id).copied().unwrap_or("Other")
    }
    pub fn addons_of(&self, id: &str) -> Vec<&Mod> {
        self.mods.iter().filter(|m| m.parent_id == id).collect()
    }
}

pub struct App {
    pub cfg: AppConfig,
    pub mgr: Option<Arc<Mutex<ModManager>>>,
    pub spt: Option<SptInstall>,
    pub snap: Snap,
    pub page: Page,
    pub log: Arc<Mutex<Vec<LogLine>>>,
    pub log_fn: LogFn,
    log_alert: Arc<AtomicBool>,
    pub show_log: bool,
    tx: Sender<Cb>,
    rx: Receiver<Cb>,
    pub egui: egui::Context,
    pub busy: Option<String>,
    pub progress: Arc<Mutex<Progress>>,
    pub cancel: Arc<AtomicBool>,
    pub cancel_label: Option<String>,
    pub pending: VecDeque<QueueItem>,
    pub queue_hooks: Vec<UiCb>,
    pub updates: HashMap<String, UpdateInfo>,
    pub dialogs: Vec<Dialog>,
    pub server: Option<runner::ServerStatus>,
    server_polling: Arc<AtomicBool>,
    last_poll: Instant,
    pub mods_ui: mods::ModsState,
    pub forge_ui: forge_page::ForgeState,
    needs_sync: bool,
    window_size: Option<egui::Vec2>,
    pub file_dialog_open: bool,
    /// A newer CTMM release, when the update check found one.
    pub app_update: Option<ctmm::update::Release>,
    play_waiting: Arc<AtomicBool>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, initial_files: Vec<PathBuf>) -> Self {
        if let Some(w) = SAVED_WAYLAND_DISPLAY.get() {
            std::env::set_var("WAYLAND_DISPLAY", w);
        }
        let cfg = AppConfig::load();
        theme::setup(&cc.egui_ctx, cfg.ui_scale);
        let (tx, rx) = channel();
        let log: Arc<Mutex<Vec<LogLine>>> = Arc::new(Mutex::new(vec![]));
        let log_alert = Arc::new(AtomicBool::new(false));
        let log_fn: LogFn = {
            let log = log.clone();
            let alert = log_alert.clone();
            let ctx = cc.egui_ctx.clone();
            Arc::new(move |msg: &str, level: Level| {
                eprintln!("[{}] {msg}", match level { Level::Info => "info", Level::Ok => "ok", Level::Warn => "warn", Level::Error => "error" });
                let mut l = lock(&log);
                l.push(LogLine { time: chrono::Local::now().format("%H:%M:%S").to_string(), msg: msg.to_string(), level });
                let n = l.len();
                if n > 2000 {
                    l.drain(..n - 1500);
                }
                if level == Level::Error {
                    alert.store(true, Ordering::Relaxed);
                }
                ctx.request_repaint();
            })
        };
        let mut app = App {
            cfg,
            mgr: None,
            spt: None,
            snap: Snap::default(),
            page: Page::Mods,
            log,
            log_fn,
            log_alert,
            show_log: false,
            tx,
            rx,
            egui: cc.egui_ctx.clone(),
            busy: None,
            progress: Arc::new(Mutex::new(Progress::default())),
            cancel: Arc::new(AtomicBool::new(false)),
            cancel_label: None,
            pending: VecDeque::new(),
            queue_hooks: vec![],
            updates: HashMap::new(),
            dialogs: vec![],
            server: None,
            server_polling: Arc::new(AtomicBool::new(false)),
            last_poll: Instant::now() - Duration::from_secs(10),
            mods_ui: Default::default(),
            forge_ui: Default::default(),
            needs_sync: false,
            window_size: None,
            file_dialog_open: false,
            play_waiting: Arc::new(AtomicBool::new(false)),
            app_update: None,
        };
        app.startup(initial_files);
        if app.cfg.check_app_updates && !APP_REPO.is_empty() {
            app.check_app_update(false);
        }
        app
    }

    pub fn log(&self, msg: impl AsRef<str>, level: Level) {
        (self.log_fn)(msg.as_ref(), level)
    }

    // ------------------------------------------------------------------ dialogs
    pub fn info(&mut self, title: &str, text: impl Into<String>) {
        self.dialogs.push(Dialog::Ask(Ask::info(title, text)));
    }
    pub fn error(&mut self, title: &str, text: impl Into<String>) {
        self.dialogs.push(Dialog::Ask(Ask::error(title, text)));
    }
    /// Yes/Cancel question.
    pub fn confirm(&mut self, title: &str, text: impl Into<String>, yes: &str, on_yes: impl FnOnce(&mut App) + Send + 'static) {
        self.dialogs.push(Dialog::Ask(Ask::question(title, text).button(yes, true, on_yes).cancel("Cancel")));
    }

    // ------------------------------------------------------------------ jobs
    /// Run `work` on a thread while the app shows it as busy; `done` runs afterwards on the UI thread.
    pub fn job<T: Send + 'static>(&mut self, label: &str, work: impl FnOnce(&JobCtx) -> Result<T> + Send + 'static,
                                  done: impl FnOnce(&mut App, T) + Send + 'static) {
        self.job_ex(label, true, None, work, done, |_| {});
    }

    /// `exclusive`: shows progress and blocks other changes. `cancel`: label for a Cancel button.
    pub fn job_ex<T: Send + 'static>(&mut self, label: &str, exclusive: bool, cancel: Option<&str>,
                                     work: impl FnOnce(&JobCtx) -> Result<T> + Send + 'static,
                                     done: impl FnOnce(&mut App, T) + Send + 'static,
                                     fail: impl FnOnce(&mut App) + Send + 'static) {
        let cancel_flag = if exclusive {
            self.busy = Some(label.to_string());
            *lock(&self.progress) = Progress { label: label.to_string(), ..Default::default() };
            self.cancel.store(false, Ordering::SeqCst);
            self.cancel_label = cancel.map(str::to_string);
            self.cancel.clone()
        } else {
            Arc::new(AtomicBool::new(false))
        };
        let jc = JobCtx {
            progress: if exclusive { self.progress.clone() } else { Arc::new(Mutex::new(Progress::default())) },
            cancel: cancel_flag,
            egui: self.egui.clone(),
        };
        let tx = self.tx.clone();
        let ctx = self.egui.clone();
        let label = label.to_string();
        std::thread::spawn(move || {
            let res = std::panic::catch_unwind(AssertUnwindSafe(|| work(&jc)));
            let cb: Cb = Box::new(move |app: &mut App| {
                if exclusive {
                    app.end_busy();
                }
                match res {
                    Ok(Ok(t)) => done(app, t),
                    Ok(Err(e)) => {
                        app.job_failed(&label, &e.to_string(), exclusive);
                        fail(app);
                    }
                    Err(p) => {
                        let what = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                        app.job_failed(&label, &format!("Internal error: {what}"), exclusive);
                        fail(app);
                    }
                }
            });
            let _ = tx.send(cb);
            ctx.request_repaint();
        });
    }

    /// A quick network call that doesn't block anything else.
    pub fn net<T: Send + 'static>(&mut self, work: impl FnOnce() -> forge::FResult<T> + Send + 'static,
                                  done: impl FnOnce(&mut App, T) + Send + 'static,
                                  fail: impl FnOnce(&mut App, String) + Send + 'static) {
        let tx = self.tx.clone();
        let ctx = self.egui.clone();
        std::thread::spawn(move || {
            let res = std::panic::catch_unwind(AssertUnwindSafe(work));
            let cb: Cb = Box::new(move |app: &mut App| match res {
                Ok(Ok(t)) => done(app, t),
                Ok(Err(e)) => fail(app, e.to_string()),
                Err(_) => fail(app, "Internal error".into()),
            });
            let _ = tx.send(cb);
            ctx.request_repaint();
        });
    }

    /// Send something to run on the UI thread later (from any thread).
    pub fn sender(&self) -> (Sender<Cb>, egui::Context) {
        (self.tx.clone(), self.egui.clone())
    }

    fn end_busy(&mut self) {
        self.busy = None;
        self.cancel_label = None;
        *lock(&self.progress) = Progress::default();
        self.sync();
    }

    fn job_failed(&mut self, label: &str, e: &str, show: bool) {
        if e.to_lowercase().contains("cancelled") {
            self.log(format!("{label}: cancelled."), Level::Warn);
            return;
        }
        self.log(format!("{label} failed: {}", e.lines().next().unwrap_or("")), Level::Error);
        if show {
            self.error("Something went wrong", format!("{label} failed:\n\n{e}"));
        }
    }

    /// Ask for a file/folder off the UI thread.
    pub fn pick(&mut self, req: filedlg::Req, then: impl FnOnce(&mut App, Vec<PathBuf>) + Send + 'static) {
        if self.file_dialog_open {
            return;
        }
        self.file_dialog_open = true;
        let (tx, ctx) = self.sender();
        std::thread::spawn(move || {
            let res = filedlg::ask(&req);
            let _ = tx.send(Box::new(move |app: &mut App| {
                app.file_dialog_open = false;
                match res {
                    Ok(Some(p)) if !p.is_empty() => then(app, p),
                    Ok(_) => {}
                    Err(e) => app.error("No file dialog", e),
                }
            }));
            ctx.request_repaint();
        });
    }

    // ------------------------------------------------------------------ manager
    pub fn require_mgr(&mut self) -> bool {
        if self.mgr.is_none() {
            self.info("No SPT folder", "Choose your SPT folder first (Change folder, bottom left).");
            return false;
        }
        true
    }

    /// For changes made right here: refuses while a job is running.
    pub fn idle(&mut self) -> bool {
        if let Some(b) = &self.busy {
            self.log(format!("Please wait until “{b}” has finished."), Level::Warn);
            return false;
        }
        self.require_mgr()
    }

    /// Lock the manager on the UI thread (only when idle).
    pub fn with_mgr<R>(&mut self, f: impl FnOnce(&mut ModManager) -> R) -> Option<R> {
        let m = self.mgr.clone()?;
        let Some(mut g) = try_lock(&m) else {
            self.log("Busy — try again in a moment.", Level::Warn);
            return None;
        };
        Some(f(&mut g))
    }

    pub fn mgr_arc(&self) -> Arc<Mutex<ModManager>> {
        self.mgr.clone().expect("manager")
    }

    /// Copy the manager's state for drawing; auto-saves the active profile.
    pub fn sync(&mut self) {
        let Some(m) = self.mgr.clone() else {
            self.snap = Snap::default();
            return;
        };
        let Some(mut g) = try_lock(&m) else {
            self.needs_sync = true;
            return;
        };
        self.needs_sync = false;
        if !g.active_preset.is_empty() && self.cfg.autosave_profile && self.busy.is_none() && g.preset_dirty() {
            let a = g.active_preset.clone();
            g.save_preset(&a, true);
        }
        let spt = &g.spt;
        let can = |which: runner::Which| {
            let custom = if which == runner::Which::Server { &self.cfg.server_command } else { &self.cfg.game_command };
            let exe = if which == runner::Which::Server { spt.server_exe() } else { spt.launcher_exe() };
            !custom.trim().is_empty() || exe.is_some() || runner::find_script(spt, which).is_some()
        };
        let (on, off) = if g.active_preset.is_empty() { (vec![], vec![]) } else { g.preset_changes(&g.active_preset) };
        self.snap = Snap {
            kinds: g.mods.iter().map(|x| (x.id.clone(), g.kind(x))).collect(),
            mods: g.mods.clone(),
            presets: g.presets.clone(),
            active: g.active_preset.clone(),
            dirty: !on.is_empty() || !off.is_empty(),
            changes: on.len() + off.len(),
            spt_version: spt.spt_version(),
            server_mods_rel: g.server_mods_rel(),
            has_folders: spt::has_mod_folders(g.root()),
            can_server: can(runner::Which::Server),
            can_game: can(runner::Which::Game),
        };
        drop(g);
        let snap = &self.snap;
        self.updates.retain(|k, _| snap.get(k).is_some());
        self.mods_ui.selected.retain(|k| snap.get(k).is_some());
        self.forge_ui.installed_changed();
    }

    fn startup(&mut self, initial: Vec<PathBuf>) {
        self.log(format!("Welcome to {APP_NAME} ({APP_FULL_NAME}) v{APP_VERSION}"), Level::Ok);
        let gd = self.cfg.game_dir.clone();
        if !gd.is_empty() && Path::new(&gd).is_dir() {
            self.set_game_dir(PathBuf::from(gd), false);
        } else if let Some(found) = spt::autodetect() {
            self.log(format!("Found SPT at {}", found.display()), Level::Ok);
            self.set_game_dir(found, true);
        } else {
            self.log("No SPT install found automatically — click “Change folder” (bottom left) to pick your SPT folder.", Level::Warn);
        }
        if !initial.is_empty() {
            self.queue_paths(initial);
        }
        // debug builds only: queue a download from a test server ("url|name|version|auto")
        #[cfg(debug_assertions)]
        if let Ok(spec) = std::env::var("CTMM_TEST_FORGE_JOB") {
            let p: Vec<&str> = spec.split('|').collect();
            if p.len() >= 3 {
                let version = ForgeVersion { version: p[2].into(), link: p[0].into(), ..Default::default() };
                self.queue_forge(vec![ForgeJob { mod_id: 0, addon_id: 0, parent_forge_id: 0, parent_name: String::new(), name: p[1].into(), author: String::new(),
                    url: String::new(), version, auto: p.get(3) == Some(&"auto") }]);
            }
        }
    }

    pub fn set_game_dir(&mut self, path: PathBuf, save: bool) {
        let mgr = ModManager::new(&path, self.log_fn.clone());
        mgr.spt.set_version_override(&self.cfg.spt_version);
        if self.busy.is_none() {
            mgr.clean_work_dir();
        }
        self.spt = Some(mgr.spt.clone());
        self.mgr = Some(Arc::new(Mutex::new(mgr)));
        self.updates.clear();
        self.server = None;
        self.last_poll = Instant::now() - Duration::from_secs(10);
        self.mods_ui.selected.clear();
        self.forge_ui.versions_cache.clear();
        if save {
            self.cfg.game_dir = path.to_string_lossy().to_string();
            self.cfg.save();
        }
        self.sync();
        self.refresh(true);
    }

    pub fn refresh(&mut self, quiet: bool) {
        if self.mgr.is_none() || self.busy.is_some() {
            return;
        }
        let m = self.mgr_arc();
        self.job("Reading mods", move |_| {
            let mut g = lock(&m);
            g.refresh();
            Ok(g.mods.len())
        }, move |app, n| {
            if !quiet {
                app.log(format!("Found {n} mods."), Level::Info);
            }
        });
    }

    pub fn choose_game_dir(&mut self) {
        let start = if self.cfg.game_dir.is_empty() { dirs::home_dir().unwrap_or_default() } else { PathBuf::from(&self.cfg.game_dir) };
        self.pick(filedlg::Req::new(filedlg::Kind::Dir, "Select your SPT folder", start), |app, p| {
            let p = p[0].clone();
            let p2 = p.clone();
            let go = move |app: &mut App| {
                app.set_game_dir(p.clone(), true);
                app.log(format!("SPT folder set to {}", p.display()), Level::Ok);
                if !(app.snap.can_server && app.snap.can_game) {
                    app.log("No SPT server/launcher (.exe or server.sh/launcher.sh) found in this folder — that's fine for managing mods. To use PLAY, set launch commands in Settings.", Level::Info);
                }
            };
            if !spt::has_mod_folders(&p2) {
                let text = format!("{}\n\nhas no BepInEx or user/mods folder, so it doesn't look like an SPT folder.\n\nUse it anyway? (The folders are created when you install a mod.)", p2.display());
                app.dialogs.push(Dialog::Ask(Ask::warn("Not an SPT folder?", text).button("Use it anyway", true, go).cancel("Cancel")));
            } else {
                go(app);
            }
        });
    }

    // ------------------------------------------------------------------ install queue
    pub fn queue_paths(&mut self, paths: Vec<PathBuf>) {
        if !self.require_mgr() {
            return;
        }
        self.pending.extend(paths.into_iter().map(QueueItem::Path));
    }

    pub fn queue_forge(&mut self, jobs: Vec<ForgeJob>) {
        if !self.require_mgr() {
            return;
        }
        self.pending.extend(jobs.into_iter().map(QueueItem::Forge));
    }

    /// Start the next queued install when nothing else is going on.
    fn pump(&mut self) {
        if self.busy.is_some() || !self.dialogs.is_empty() || self.file_dialog_open || self.mgr.is_none() {
            return;
        }
        match self.pending.pop_front() {
            Some(QueueItem::Forge(job)) => self.forge_install(job),
            Some(QueueItem::Path(p)) => {
                let ext = ext_lower(&p);
                if ext == ".json" {
                    self.import_list_file(&p);
                } else if ext == ".zip" && modpack::read_manifest(&p).is_some() {
                    self.import_pack_file(&p);
                } else {
                    let m = self.mgr_arc();
                    let label = format!("Reading {}", file_name(&p));
                    self.job(&label, move |_| lock(&m).prepare_install(&p, None), |app, plan| app.review_install(plan));
                }
            }
            None => {
                for h in std::mem::take(&mut self.queue_hooks) {
                    h(self);
                }
            }
        }
    }

    fn forge_install(&mut self, job: ForgeJob) {
        let label = format!("Downloading {} {}", job.name, job.version.version);
        let m = self.mgr_arc();
        let j = job.clone();
        let lbl = label.clone();
        enum Res {
            Plan(Box<InstallPlan>),
            Browser(String, String),
            Failed(Option<PathBuf>, String),
        }
        self.job_ex(&label, true, Some("Cancel download"), move |jc| {
            jc.set_label(&lbl, true);
            let work_dir = lock(&m).work_dir();
            let size = j.version.size;
            let prog = |d: u64, t: u64| jc.prog(d, if t > 0 { t } else { size });
            let fallback = format!("{}-{}.zip", safe_folder_name(&j.name), j.version.version);
            let path = match forge::download_to_temp(&j.version.link, &fallback, &work_dir, &prog, &jc.cancel) {
                Ok(p) => p,
                Err(ForgeError::NeedsBrowser(msg, url)) => return Ok(Res::Browser(url, msg)),
                Err(e) => return Err(e.into()),
            };
            let sz = std::fs::metadata(&path).map(|x| x.len()).unwrap_or(0);
            let g = lock(&m);
            (g.log)(&format!("Downloaded {} ({}).", file_name(&path), human_size(sz)), Level::Info);
            jc.set_label(&format!("Unpacking {}", j.name), false);
            let meta = ForgeMeta { id: j.mod_id, addon_id: j.addon_id, parent_forge_id: j.parent_forge_id, parent_name: j.parent_name.clone(), url: j.url.clone(),
                name: j.name.clone(), version: j.version.version.clone(), author: j.author.clone(), download_dir: path.parent().map(Path::to_path_buf) };
            match g.prepare_install(&path, Some(&meta)) {
                Ok(mut plan) => {
                    plan.download_dir = path.parent().map(Path::to_path_buf);
                    plan.auto_install = j.auto;
                    Ok(Res::Plan(Box::new(plan)))
                }
                Err(e) => {
                    // keep the download so it can be installed by hand / with another tool
                    let dl = filedlg::downloads_dir();
                    let keep_dir = if dl.is_dir() { dl } else { g.data_dir() };
                    let kept = keep_dir.join(file_name(&path));
                    let kept = move_file(&path, &kept).ok().map(|_| kept);
                    if let Some(p) = path.parent() {
                        let _ = std::fs::remove_dir_all(p);
                    }
                    Ok(Res::Failed(kept, e.to_string()))
                }
            }
        }, move |app, res| match res {
            Res::Plan(plan) => app.review_install(*plan),
            Res::Failed(kept, msg) => {
                app.log(format!("Couldn't unpack {}: {}", job.name, msg.lines().next().unwrap_or("")), Level::Error);
                match kept {
                    Some(k) => {
                        let text = format!("{msg}\n\nThe download was kept here:\n{}", k.display());
                        app.dialogs.push(Dialog::Ask(Ask::error("Couldn't install", text).button("Open folder", true, move |_| {
                            let _ = open_path(k.parent().unwrap_or(&k));
                        }).cancel("Close")));
                    }
                    None => app.error("Couldn't install", msg),
                }
            }
            Res::Browser(url, msg) => {
                app.log(format!("{}: the download has to happen in the browser.", job.name), Level::Warn);
                let text = format!("{msg}\n\nOpen the download in your browser now? When it has finished, use “+ Add mods” and pick the downloaded file.");
                app.dialogs.push(Dialog::Ask(Ask::question("Download in the browser", text).button("Open in browser", true, move |_| {
                    let _ = open_url(&url);
                }).cancel("Skip")));
            }
        }, |_| {});
    }

    fn review_install(&mut self, plan: InstallPlan) {
        if (!self.cfg.confirm_installs || plan.auto_install) && plan.warnings.is_empty() {
            let name = plan.name.clone();
            let replace = plan.overlapping.clone();
            self.log(format!("Installing {} {} without asking (change in Settings).", plan.name, plan.version).replace("  ", " "), Level::Info);
            let keep = self.cfg.keep_configs;
            self.do_install(plan, name, replace, keep);
            return;
        }
        let cfg = self.cfg.clone();
        if let Some(d) = self.with_mgr(move |g| dialogs::InstallDlg::new(g, plan, &cfg)) {
            self.dialogs.push(Dialog::Install(Box::new(d)));
        }
    }

    pub fn do_install(&mut self, plan: InstallPlan, name: String, replace: Vec<String>, keep_configs: bool) {
        let m = self.mgr_arc();
        let label = format!("Installing {name}");
        self.job(&label, move |_| {
            let mut plan = plan;
            let r = lock(&m).execute_install(&mut plan, Some(&name), &replace, keep_configs);
            plan.cleanup();
            r
        }, |app, md| {
            app.mods_ui.select_only(&md.id);
        });
    }

    // ------------------------------------------------------------------ mod lists & packs
    pub fn import_list_file(&mut self, path: &Path) {
        let data = match modlist::read_list(path) {
            Ok(d) => d,
            Err(e) => return self.error("Not a mod list", e.to_string()),
        };
        let n = data["mods"].as_array().map(|a| a.len()).unwrap_or(0);
        let m = self.mgr_arc();
        let data2 = data.clone();
        self.job(&format!("Looking up {n} mods on the Forge"), move |_| {
            let g = lock(&m);
            let spt = g.spt.spt_version();
            Ok(modlist::resolve(&g, &data2, &spt))
        }, move |app, entries| {
            let here = app.snap.spt_version.clone();
            app.dialogs.push(Dialog::ImportList(Box::new(dialogs::ImportListDlg::new(&data, entries, &here))));
        });
    }

    pub fn finish_list_import(&mut self, entries: Vec<modlist::Entry>, profile: String, switch: bool) {
        let Some(res) = self.with_mgr(|g| {
            let ids = modlist::profile_ids(g, &entries);
            let missing: Vec<String> = entries.iter().filter(|e| e.dependency_of.is_empty() && !ids.iter().any(|i| g.get(i).map(|m| {
                (e.forge_id != 0 && m.forge_id == e.forge_id) || (e.addon_id != 0 && m.forge_addon_id == e.addon_id) || norm_name(&m.name) == norm_name(&e.name)
            }).unwrap_or(false))).map(|e| e.name.clone()).collect();
            let mut final_name = profile.clone();
            if !profile.is_empty() {
                let mut k = 2;
                while g.presets.contains_key(&final_name) && g.active_preset != final_name {
                    final_name = format!("{profile} ({k})");
                    k += 1;
                }
                g.presets.insert(final_name.clone(), ids.clone());
                g.save();
                (g.log)(&format!("Saved profile '{final_name}' with {} mods.", ids.len()), Level::Ok);
            }
            (ids.len(), missing, final_name)
        }) else { return };
        let (n, missing, final_name) = res;
        self.sync();
        let mut msg = format!("Mod list imported: {n} mod(s) installed.");
        if !missing.is_empty() {
            msg += "\n\nNot installed (download these yourself):\n";
            msg += &missing.iter().take(20).map(|m| format!("• {m}")).collect::<Vec<_>>().join("\n");
        }
        if !profile.is_empty() && switch {
            msg += &format!("\n\nSwitched to profile “{final_name}”.");
            self.info("Mod list imported", msg);
            self.switch_profile_now(final_name);
        } else {
            self.info("Mod list imported", msg);
        }
    }

    pub fn import_pack_file(&mut self, path: &Path) {
        let Some(man) = modpack::read_manifest(path) else {
            return self.error("Not a mod pack", format!("{} isn't a mod pack. To install a normal mod archive, use “+ Add mods”.", file_name(path)));
        };
        let mods = man["mods"].as_array().cloned().unwrap_or_default();
        let on = mods.iter().filter(|m| m["enabled"].as_bool().unwrap_or(true)).count();
        let names = mods.iter().take(12).map(|m| m["name"].as_str().unwrap_or("?").to_string()).collect::<Vec<_>>().join(", ")
            + if mods.len() > 12 { " …" } else { "" };
        let profs: Vec<String> = man["profiles"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
        let here = self.snap.spt_version.clone();
        let made_for = man["spt_version"].as_str().unwrap_or("").to_string();
        let mm = |v: &str| v.split('.').take(2).collect::<Vec<_>>().join(".");
        let warn = if !made_for.is_empty() && !here.is_empty() && mm(&made_for) != mm(&here) {
            format!("\n\n⚠ Made with SPT {made_for}, you have SPT {here} — some mods may not be compatible.")
        } else { String::new() };
        let title = man["title"].as_str().map(str::to_string).unwrap_or_else(|| archive_stem(path));
        let created: String = man["created"].as_str().unwrap_or("?").chars().take(16).collect();
        let msg = format!("“{title}” — created {created}{}\n\n{} mods ({on} enabled): {names}{}\n\nMods you already have are replaced by the pack's version (including their config files).{warn}\n\nInstall this mod pack?",
            if made_for.is_empty() { String::new() } else { format!(" with SPT {made_for}") }, mods.len(),
            if profs.is_empty() { String::new() } else { format!("\nProfiles: {}", profs.join(", ")) });
        let path = path.to_path_buf();
        let n = mods.len();
        self.dialogs.push(Dialog::Ask(Ask::question("Install mod pack", msg).button("Install", true, move |app| {
            let m = app.mgr_arc();
            let label = format!("Installing mod pack ({n} mods)");
            app.job_ex(&label, true, Some("Cancel"), move |jc| {
                let mut g = lock(&m);
                modpack::import_modpack(&mut g, &path, true, true, &|d, t| jc.prog(d, t), &jc.cancel)
            }, |app, res| {
                let mut extra = String::new();
                if !res.profiles.is_empty() {
                    extra += &format!("\nProfiles added: {}", res.profiles.join(", "));
                }
                if !res.skipped.is_empty() {
                    extra += &format!("\nSkipped (no files): {}", res.skipped.join(", "));
                }
                app.info("Mod pack installed", format!("Installed {} mods from the pack.{extra}", res.installed.len()));
            }, |_| {});
        }).cancel("Cancel")));
    }

    pub fn export_pack_to(&mut self, ids: Vec<String>, opts: modpack::ExportOptions) {
        let fname = format!("{}-{}.zip", safe_folder_name(&opts.title).replace(' ', "-"), chrono::Local::now().format("%Y-%m-%d"));
        let start = filedlg::downloads_dir().join(fname);
        self.pick(filedlg::Req::new(filedlg::Kind::Save, "Save mod pack", start).filter("Mod pack", &["zip"]), move |app, p| {
            let mut out = p[0].clone();
            if ext_lower(&out) != ".zip" {
                out.set_extension("zip");
            }
            let m = app.mgr_arc();
            let n = ids.len();
            app.job_ex(&format!("Packing {n} mods"), true, Some("Cancel"), move |jc| {
                let g = lock(&m);
                modpack::export_modpack(&g, &ids, &out, &opts, &|d, t| jc.prog(d, t), &jc.cancel)
            }, move |app, out| {
                let size = human_size(std::fs::metadata(&out).map(|x| x.len()).unwrap_or(0));
                let text = format!("Saved {n} mods ({size}) to:\n\n{}\n\nYour friend can unzip it into their SPT folder (README.txt inside explains where things go), or use “+ Add mods ▾ → Mod pack” in this app.", out.display());
                app.dialogs.push(Dialog::Ask(Ask::ok("Mod pack saved", text).button("Open folder", true, move |_| {
                    let _ = open_path(out.parent().unwrap_or(&out));
                }).cancel("Close")));
            }, |_| {});
        });
    }

    pub fn export_list(&mut self) {
        if !self.require_mgr() {
            return;
        }
        let name = self.snap.active.clone();
        let safe = safe_folder_name(if name.is_empty() { "my-mods" } else { &name }).replace(' ', "-");
        let start = filedlg::downloads_dir().join(format!("{safe}.spt-modlist.json"));
        self.pick(filedlg::Req::new(filedlg::Kind::Save, "Export mod list", start).filter("Mod list", &["json"]), move |app, p| {
            let mut path = p[0].clone();
            if ext_lower(&path) != ".json" {
                path.set_extension("json");
            }
            let Some(r) = app.with_mgr(|g| {
                let r = g.export_preset(&name, &path);
                let ids: Vec<String> = if name.is_empty() { g.mods.iter().filter(|m| m.enabled).map(|m| m.id.clone()).collect() } else { g.presets.get(&name).cloned().unwrap_or_default() };
                let mods: Vec<&Mod> = ids.iter().filter_map(|i| g.get(i)).collect();
                let linked = mods.iter().filter(|m| m.forge_id != 0 || m.forge_addon_id != 0).count();
                (r, mods.len(), linked)
            }) else { return };
            match r {
                (Err(e), _, _) => app.error("Couldn't save", format!("Couldn't save the file:\n{e}")),
                (Ok(out), n, linked) => {
                    let what = if name.is_empty() { "your enabled mods".to_string() } else { format!("profile “{name}”") };
                    let note = if linked == n { String::new() } else {
                        format!("\n\n{} of them aren't linked to the Forge yet (installed by hand); on import they're looked up by name. Run “Check for updates” first to link them.", n - linked)
                    };
                    app.info("Mod list exported", format!("Exported {what} ({n} mods) to:\n\n{}\n\nIt's a small file with no mods inside. Your friend opens it with “Import mod list”, and the app downloads and installs the mods from the Forge.{note}", out.display()));
                }
            }
        });
    }

    pub fn import_list(&mut self) {
        if !self.require_mgr() {
            return;
        }
        self.pick(filedlg::Req::new(filedlg::Kind::File, "Import mod list", filedlg::downloads_dir()).filter("Mod list", &["json"]), |app, p| {
            app.queue_paths(p);
        });
    }

    pub fn import_pack(&mut self) {
        if !self.require_mgr() {
            return;
        }
        self.pick(filedlg::Req::new(filedlg::Kind::File, "Open a mod pack", filedlg::downloads_dir()).filter("Mod pack", &["zip"]), |app, p| {
            let p = p[0].clone();
            if modpack::read_manifest(&p).is_none() {
                app.error("Not a mod pack", format!("{} isn't a mod pack. To install a normal mod archive, use “+ Add mods”.", file_name(&p)));
            } else {
                app.queue_paths(vec![p]);
            }
        });
    }

    pub fn install_files(&mut self) {
        if !self.require_mgr() {
            return;
        }
        self.pick(filedlg::Req::new(filedlg::Kind::Files, "Choose mod archive(s)", filedlg::downloads_dir()).filter("Mod archives", &filedlg::ARCHIVE_EXTS), |app, p| {
            app.queue_paths(p);
        });
    }

    pub fn install_folder(&mut self) {
        if !self.require_mgr() {
            return;
        }
        self.pick(filedlg::Req::new(filedlg::Kind::Dir, "Choose an extracted mod folder", filedlg::downloads_dir()), |app, p| {
            app.queue_paths(p);
        });
    }

    pub fn backup_profiles(&mut self) {
        if !self.idle() {
            return;
        }
        let m = self.mgr_arc();
        self.job("Backing up profiles", move |_| lock(&m).backup_profiles(), |app, p| {
            let text = format!("Profiles backed up to:\n\n{}", p.display());
            app.dialogs.push(Dialog::Ask(Ask::ok("Backup done", text).button("Open folder", true, move |_| {
                let _ = open_path(p.parent().unwrap_or(&p));
            }).cancel("Close")));
        });
    }

    pub fn copy_mod_list(&mut self) {
        if let Some(t) = self.with_mgr(|g| g.mod_list_text()) {
            self.egui.copy_text(t);
            self.log("Mod list copied to the clipboard.", Level::Ok);
        }
    }

    // ------------------------------------------------------------------ profiles
    pub fn save_profile(&mut self) {
        if !self.idle() {
            return;
        }
        let active = self.snap.active.clone();
        if active.is_empty() {
            return self.save_profile_as();
        }
        self.with_mgr(|g| g.save_preset(&active, false));
        self.sync();
    }

    pub fn save_profile_as(&mut self) {
        if !self.idle() {
            return;
        }
        let n = self.snap.presets.len() + 1;
        self.dialogs.push(Dialog::Prompt(dialogs::Prompt::new("New profile", "Name for this profile (e.g. Hardcore, Vanilla+, Testing).\nIt remembers which mods are on.",
            &format!("Profile {n}"), "Save", |app, name| {
                if app.snap.presets.contains_key(&name) {
                    let n2 = name.clone();
                    app.confirm("Replace profile?", format!("Replace the existing profile “{name}” with the mods enabled now?"), "Replace", move |app| {
                        app.with_mgr(|g| g.save_preset(&n2, false));
                        app.sync();
                    });
                } else {
                    app.with_mgr(|g| g.save_preset(&name, false));
                    app.sync();
                }
            })));
    }

    pub fn switch_profile(&mut self, name: String) {
        if !self.idle() || !self.snap.presets.contains_key(&name) {
            return;
        }
        let active = self.snap.active.clone();
        let dirty = self.snap.dirty && !self.cfg.autosave_profile;
        if name == active && !dirty {
            return;
        }
        if !active.is_empty() && dirty && name != active {
            let (a1, n1, n2) = (active.clone(), name.clone(), name.clone());
            let text = format!("You have unsaved changes in “{active}”.\n\nSave them before switching to “{name}”?");
            self.dialogs.push(Dialog::Ask(Ask::question("Unsaved changes", text)
                .button("Save and switch", true, move |app| {
                    app.with_mgr(|g| g.save_preset(&a1, false));
                    app.switch_profile_now(n1);
                })
                .button("Don't save", false, move |app| app.switch_profile_now(n2))
                .cancel("Cancel")));
        } else if name == active {
            let text = format!("Undo your unsaved changes and go back to “{name}” as it was saved?");
            self.confirm("Undo changes?", text, "Undo changes", move |app| app.switch_profile_now(name));
        } else {
            self.switch_profile_now(name);
        }
    }

    pub fn switch_profile_now(&mut self, name: String) {
        let Some((on, off)) = self.with_mgr(|g| g.preset_changes(&name)) else { return };
        if on.is_empty() && off.is_empty() {
            self.with_mgr(|g| {
                g.active_preset = name.clone();
                g.save();
            });
            self.log(format!("Switched to profile '{name}' (nothing to change)."), Level::Ok);
            self.sync();
            return;
        }
        let m = self.mgr_arc();
        self.job(&format!("Switching to {name}"), move |_| lock(&m).apply_preset(&name), |_, _| {});
    }

    pub fn rename_profile(&mut self) {
        if !self.idle() || self.snap.active.is_empty() {
            return;
        }
        let old = self.snap.active.clone();
        self.dialogs.push(Dialog::Prompt(dialogs::Prompt::new("Rename profile", "New name:", &old.clone(), "Rename", move |app, new| {
            if new == old {
                return;
            }
            match app.with_mgr(|g| g.rename_preset(&old, &new)) {
                Some(Err(e)) => app.error("Couldn't rename", e.to_string()),
                Some(Ok(())) => {
                    app.log(format!("Renamed profile '{old}' to '{new}'."), Level::Ok);
                    app.sync();
                }
                None => {}
            }
        })));
    }

    pub fn delete_profile(&mut self) {
        if !self.idle() || self.snap.active.is_empty() {
            return;
        }
        let name = self.snap.active.clone();
        let text = format!("Delete the profile “{name}”?\n\nYour mods stay installed; only the saved profile is removed.");
        self.confirm("Delete profile?", text, "Delete", move |app| {
            app.with_mgr(|g| g.delete_preset(&name));
            app.log(format!("Deleted profile '{name}'."), Level::Ok);
            app.sync();
        });
    }

    pub fn toggle_autosave(&mut self) {
        self.cfg.autosave_profile = !self.cfg.autosave_profile;
        self.cfg.save();
        self.log(if self.cfg.autosave_profile { "Profiles now save automatically." } else { "Auto-save off — press Save now (Ctrl+S) to update a profile." }, Level::Info);
        self.sync();
    }

    // ------------------------------------------------------------------ updates
    pub fn job_for_update(&self, m: &Mod, upd: &UpdateInfo) -> ForgeJob {
        if m.forge_addon_id != 0 {
            let parent = self.snap.get(&m.parent_id);
            return ForgeJob { mod_id: 0, addon_id: m.forge_addon_id, parent_forge_id: parent.map(|p| p.forge_id).unwrap_or(0), parent_name: parent.map(|p| p.name.clone()).unwrap_or_default(),
                name: m.name.clone(), author: m.author.clone(),
                url: if m.forge_url.is_empty() { format!("{}/addon/{}", forge::FORGE_SITE, m.forge_addon_id) } else { m.forge_url.clone() },
                version: upd.latest.clone(), auto: false };
        }
        ForgeJob { mod_id: m.forge_id, addon_id: 0, parent_forge_id: 0, parent_name: String::new(), name: m.name.clone(), author: m.author.clone(),
            url: if m.forge_url.is_empty() { format!("{}/mod/{}", forge::FORGE_SITE, m.forge_id) } else { m.forge_url.clone() },
            version: upd.latest.clone(), auto: false }
    }

    pub fn check_updates(&mut self) {
        if !self.idle() {
            return;
        }
        let spt = self.snap.spt_version.clone();
        let snapshot: Vec<(String, String, String, u64)> = self.snap.mods.iter().filter(|m| m.forge_addon_id == 0)
            .map(|m| (m.id.clone(), m.name.clone(), m.version.clone(), m.forge_id)).collect();
        let addon_snap: Vec<(String, String, String, u64, String)> = self.snap.mods.iter().filter(|m| m.forge_addon_id != 0)
            .map(|m| (m.id.clone(), m.name.clone(), m.version.clone(), m.forge_addon_id,
                      self.snap.get(&m.parent_id).map(|p| p.version.clone()).unwrap_or_default())).collect();
        let total = snapshot.len() + addon_snap.len();
        self.job("Checking the Forge for updates", move |jc| {
            let mut links: HashMap<String, (u64, String)> = HashMap::new();
            let todo: Vec<_> = snapshot.iter().take(80).filter(|(_, n, _, f)| *f == 0 && !norm_name(n).is_empty()).collect();
            for (i, (mid, name, _, _)) in todo.iter().enumerate() {
                jc.prog(i as u64, todo.len() as u64);
                if jc.cancel.load(Ordering::Relaxed) {
                    break;
                }
                let Ok((res, _, _)) = forge::search(name, "", None, 1, 5, false) else { continue };
                let n = norm_name(name);
                if let Some(fm) = res.into_iter().find(|f| n == norm_name(&f.name) || n == norm_name(&f.short_name()) || n == norm_name(&f.slug)) {
                    links.insert(mid.clone(), (fm.id, fm.detail_url));
                }
            }
            let mut pairs: Vec<(String, u64, String)> = vec![];
            for (mid, _, ver, fid) in &snapshot {
                let fid = if *fid != 0 { *fid } else { links.get(mid).map(|x| x.0).unwrap_or(0) };
                if fid != 0 && !ver.is_empty() {
                    pairs.push((mid.clone(), fid, ver.clone()));
                }
            }
            let ups = forge::check_updates(&pairs.iter().map(|(_, f, v)| (*f, v.clone())).collect::<Vec<_>>(), &spt)?;
            let mut by_mod: HashMap<String, UpdateInfo> = pairs.iter().filter_map(|(mid, fid, _)| ups.get(fid).map(|u| (mid.clone(), u.clone()))).collect();
            for (mid, _, ver, aid, parent_ver) in &addon_snap {
                let Ok(vs) = forge::addon_versions(*aid) else { continue };
                let (best, ok) = forge::best_addon_version(&vs, parent_ver);
                if let Some(b) = best {
                    if ok && !ver.is_empty() && forge::newer(&b.version, ver) {
                        by_mod.insert(mid.clone(), UpdateInfo { current: ver.clone(), latest: b });
                    }
                }
            }
            Ok((links, by_mod, pairs.len() + addon_snap.len()))
        }, move |app, (links, by_mod, checked)| {
            if !links.is_empty() {
                app.with_mgr(|g| {
                    for (mid, (fid, url)) in &links {
                        if g.get(mid).map(|m| m.forge_id == 0).unwrap_or(false) {
                            g.link_forge(mid, *fid, url);
                        }
                    }
                });
                app.sync();
            }
            app.updates = by_mod.clone();
            let unchecked = total.saturating_sub(checked);
            let note = if unchecked > 0 { format!("\n\n{unchecked} mod(s) couldn't be checked (not found on the Forge by name, or their installed version is unknown).") } else { String::new() };
            app.log(format!("Update check: {} update(s) for {checked} mod(s) checked.", by_mod.len()), if by_mod.is_empty() { Level::Ok } else { Level::Warn });
            if by_mod.is_empty() {
                app.info("No updates", format!("All {checked} checked mods are up to date.{note}"));
                return;
            }
            let lines = by_mod.iter().filter_map(|(mid, u)| app.snap.get(mid).map(|m| format!("• {}: {} → {}", m.name, u.current, u.latest.version)))
                .collect::<Vec<_>>().join("\n");
            let text = format!("Updates available:\n\n{lines}{note}\n\nDownload and install them now?");
            app.dialogs.push(Dialog::Ask(Ask::question("Updates available", text).button("Update all", true, move |app| {
                app.page = Page::Mods;
                let jobs: Vec<ForgeJob> = by_mod.iter().filter_map(|(mid, u)| app.snap.get(mid).map(|m| app.job_for_update(m, u))).collect();
                app.queue_forge(jobs);
            }).cancel("Not now")));
        });
    }

    // ------------------------------------------------------------------ launching
    fn plan(&mut self, which: runner::Which) -> Option<runner::Plan> {
        let spt = self.spt.clone()?;
        let what = if which == runner::Which::Server { "server" } else { "launcher" };
        match runner::plan_for(which, &self.cfg, &spt) {
            Err(e) => {
                self.error("Can't start", e.to_string());
                None
            }
            Ok(None) => {
                let script = if which == runner::Which::Server { "server.sh" } else { "launcher.sh" };
                let text = format!("The manager doesn't know how to start the SPT {what}: there's no {script} or SPT {what} .exe in your SPT folder.\n\nEnter the command you normally use under Settings → Custom {what} command.");
                self.dialogs.push(Dialog::Ask(Ask::warn("Nothing to start", text).button("Open Settings", true, |app| app.open_settings()).cancel("Close")));
                None
            }
            Ok(Some(p)) => Some(p),
        }
    }

    pub fn launch(&mut self, which: runner::Which, after_start: Option<UiCb>) -> bool {
        if !self.require_mgr() {
            return false;
        }
        let Some(spt) = self.spt.clone() else { return false };
        if which == runner::Which::Server {
            let st = runner::server_status(&spt);
            if st.running {
                let text = format!("The SPT server is already running ({}).\n\nRestart it?", st.detail);
                self.server = Some(st);
                let mut ask = Ask::question("Server already running", text).button("Restart", true, move |app| {
                    app.stop_server(Some(Box::new(move |app: &mut App| { app.launch(runner::Which::Server, after_start); })));
                });
                ask = ask.cancel("Leave it running");
                self.dialogs.push(Dialog::Ask(ask));
                return false;
            }
        }
        let Some(plan) = self.plan(which) else { return false };
        match runner::start(&plan, &self.cfg, &spt) {
            Err(e) => {
                self.error("Couldn't start", format!("Couldn't start the {}:\n{e}", if which == runner::Which::Server { "server" } else { "launcher" }));
                false
            }
            Ok((mut child, how)) => {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                let what = if which == runner::Which::Server { "server" } else { "launcher" };
                self.log(format!("Started the SPT {what}: {}{}", plan.describe(), if how.is_empty() { String::new() } else { format!(" — output in {how}") }), Level::Ok);
                if which == runner::Which::Server {
                    self.last_poll = Instant::now() - Duration::from_millis(1500);
                }
                if let Some(f) = after_start {
                    f(self);
                }
                true
            }
        }
    }

    pub fn play(&mut self) {
        if !self.require_mgr() {
            return;
        }
        if !self.snap.can_game {
            self.launch(runner::Which::Game, None);
            return;
        }
        let Some(spt) = self.spt.clone() else { return };
        let st = runner::server_status(&spt);
        if st.running || !self.snap.can_server {
            if st.running {
                self.log("Server already running — starting the launcher.", Level::Info);
            }
            self.launch(runner::Which::Game, None);
            return;
        }
        self.launch(runner::Which::Server, Some(Box::new(|app: &mut App| app.wait_then_launcher())));
    }

    /// Open the launcher as soon as the server answers (or after the max wait).
    fn wait_then_launcher(&mut self) {
        let Some(spt) = self.spt.clone() else { return };
        if self.play_waiting.swap(true, Ordering::SeqCst) {
            return;
        }
        self.log("Waiting for the server to come up before opening the launcher…", Level::Info);
        let wait = Duration::from_secs(self.cfg.play_wait_seconds.max(5) as u64);
        let (tx, ctx) = self.sender();
        let flag = self.play_waiting.clone();
        std::thread::spawn(move || {
            let deadline = Instant::now() + wait;
            let (host, port) = runner::server_port(&spt);
            let up = loop {
                std::thread::sleep(Duration::from_millis(1500));
                if runner::port_open(&host, port) {
                    break true;
                }
                if Instant::now() > deadline {
                    break false;
                }
            };
            let root = spt.root.clone();
            let _ = tx.send(Box::new(move |app: &mut App| {
                flag.store(false, Ordering::SeqCst);
                if app.spt.as_ref().map(|s| s.root != root).unwrap_or(true) {
                    return;
                }
                if up {
                    app.log(format!("Server is up on port {port}."), Level::Ok);
                } else {
                    app.log("Server didn't answer in time — opening the launcher anyway.", Level::Warn);
                }
                app.launch(runner::Which::Game, None);
            }));
            ctx.request_repaint();
        });
    }

    pub fn stop_server(&mut self, then: Option<UiCb>) {
        if !self.require_mgr() {
            return;
        }
        let Some(spt) = self.spt.clone() else { return };
        let spt2 = spt.clone();
        self.job_ex("Stopping the SPT server", true, None, move |_| Ok(runner::stop_server(&spt2, Duration::from_secs(10))), move |app, (n, gone)| {
            if n == 0 {
                let st = runner::server_status(&spt);
                if st.port_open {
                    app.dialogs.push(Dialog::Ask(Ask::warn("Server not identified", format!("Something is still answering on port {}, but it isn't a server this app can identify. Close it yourself (e.g. the window it runs in).", st.port)).cancel("OK")));
                } else {
                    app.log("No SPT server was running.", Level::Info);
                }
            } else if gone {
                app.log(format!("Stopped the SPT server ({n} process{}).", if n != 1 { "es" } else { "" }), Level::Ok);
            } else {
                app.log("Some server processes didn't stop.", Level::Error);
                app.dialogs.push(Dialog::Ask(Ask::warn("Server still running", "Some SPT server processes are still running. Try again, or close the server window yourself.").cancel("OK")));
            }
            app.last_poll = Instant::now() - Duration::from_secs(10);
            if gone || n == 0 {
                if let Some(f) = then {
                    f(app);
                }
            }
        }, |_| {});
    }

    fn poll_server(&mut self) {
        let Some(spt) = self.spt.clone() else {
            self.server = None;
            return;
        };
        if self.last_poll.elapsed() < Duration::from_secs(3) || self.server_polling.swap(true, Ordering::SeqCst) {
            return;
        }
        self.last_poll = Instant::now();
        let (tx, ctx) = self.sender();
        let flag = self.server_polling.clone();
        std::thread::spawn(move || {
            let st = runner::server_status(&spt);
            let root = spt.root.clone();
            let _ = tx.send(Box::new(move |app: &mut App| {
                flag.store(false, Ordering::SeqCst);
                if app.spt.as_ref().map(|s| s.root == root).unwrap_or(false) {
                    app.server = Some(st);
                }
            }));
            ctx.request_repaint();
        });
    }

    // ------------------------------------------------------------------ CTMM's own version
    pub fn show_about(&mut self) {
        let built = match ctmm::update::repo() {
            "" => "Built on this computer, so it doesn't check for new versions by itself.".to_string(),
            r => format!("Built from github.com/{r}. New versions are checked for on start (Settings)."),
        };
        let latest = match &self.app_update {
            Some(u) => format!("\n\nv{} is available.", u.version),
            None => String::new(),
        };
        let text = format!("{APP_NAME} v{APP_VERSION} — {APP_FULL_NAME}\nA mod manager for SPT (Single Player Tarkov) on Windows and Linux.\n\n{built}{latest}\n\nReleased under the MIT License.");
        let mut ask = Ask::info("About CTMM", text);
        if let Some(u) = self.app_update.clone() {
            ask = ask.button("What's new", true, move |app| app.show_app_update(u));
        } else if !ctmm::update::repo().is_empty() {
            ask = ask.button("Check for updates", true, |app| app.check_app_update(true));
        }
        if let Some(url) = ctmm::update::releases_url() {
            ask = ask.button("All releases", false, move |_| { let _ = open_url(&url); });
        }
        self.dialogs.push(Dialog::Ask(ask.cancel("Close")));
    }

    /// Look for a newer CTMM. `manual`: the user asked, so say what came of it.
    pub fn check_app_update(&mut self, manual: bool) {
        self.net(ctmm::update::check, move |app, found| match found {
            Some(u) => {
                app.log(format!("CTMM v{} is available (you have v{APP_VERSION}) — see the badge under the CTMM name.", u.version), Level::Info);
                app.app_update = Some(u.clone());
                if manual {
                    app.show_app_update(u);
                }
            }
            None => {
                app.app_update = None;
                if manual {
                    app.dialogs.push(Dialog::Ask(Ask::ok("Up to date", format!("You have the latest version, v{APP_VERSION}.")).cancel("OK")));
                }
            }
        }, move |app, e| {
            if manual {
                app.error("Couldn't check for updates", e);
            } else {
                app.log(e, Level::Warn);
            }
        });
    }

    pub fn show_app_update(&mut self, u: ctmm::update::Release) {
        // the notes are Markdown: drop heading marks and bold for plain text
        let mut notes: String = u.notes.lines().map(|l| l.trim_start_matches('#').trim_start().replace("**", "")).collect::<Vec<_>>().join("\n");
        if notes.chars().count() > 2500 {
            notes = notes.chars().take(2500).collect::<String>() + " …";
        }
        let text = format!("You have v{APP_VERSION}.{}", if notes.trim().is_empty() { String::new() } else { format!("\n\nWhat's new:\n\n{}", notes.trim()) });
        let url = u.url.clone();
        self.dialogs.push(Dialog::Ask(Ask::question(&format!("CTMM v{} is available", u.version), text)
            .button("Download", true, move |_| { let _ = open_url(&url); })
            .cancel("Later")));
    }

    pub fn open_settings(&mut self) {
        let cfg = self.cfg.clone();
        let d = self.with_mgr_opt(|g| dialogs::SettingsDlg::new(&cfg, g));
        self.dialogs.push(Dialog::Settings(Box::new(d)));
    }

    fn with_mgr_opt<R>(&mut self, f: impl FnOnce(Option<&ModManager>) -> R) -> R {
        match self.mgr.clone() {
            Some(m) => match try_lock(&m) {
                Some(g) => f(Some(&g)),
                None => f(None),
            },
            None => f(None),
        }
    }

    // ------------------------------------------------------------------ drawing
    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            ui.add(egui::Image::new(egui::include_image!("../../assets/icon.png")).fit_to_exact_size(egui::vec2(38.0, 38.0)));
            ui.label(RichText::new("CTMM").family(bold_family()).size(26.0).color(FG));
        });
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            ui.label(RichText::new("CAVAN TUSHONKA MOD MANAGER").family(bold_family()).size(10.5).color(ACCENT));
        });
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            let r = ui.add(egui::Label::new(RichText::new(format!("v{APP_VERSION}")).size(11.5).color(MUTED)).sense(egui::Sense::click()))
                .on_hover_text("About CTMM");
            if r.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if r.clicked() {
                self.show_about();
            }
            if let Some(u) = self.app_update.clone() {
                let b = egui::Button::new(RichText::new(format!("⬆ v{} available", u.version)).size(11.5).family(bold_family()).color(ACCENT_FG))
                    .fill(ACCENT).corner_radius(10).min_size(egui::vec2(0.0, 18.0));
                if ui.add(b).on_hover_text("A newer CTMM is out — click for what's new").clicked() {
                    self.show_app_update(u);
                }
            }
        });
        ui.add_space(18.0);
        let n = self.snap.mods.len();
        for (page, label, badge, key) in [(Page::Mods, "Mods", if n > 0 { n.to_string() } else { String::new() }, "Ctrl+1"),
                                          (Page::Browse, "Browse Forge", String::new(), "Ctrl+2"),
                                          (Page::Share, "Share & Backup", String::new(), "Ctrl+3")] {
            if nav_item(ui, self.page == page, label, &badge).on_hover_text(key).clicked() {
                self.page = page;
            }
        }

        // bottom part
        egui::Panel::bottom("side_bottom").resizable(false).show_separator_line(false).frame(egui::Frame::new().inner_margin(egui::Margin { left: 0, right: 0, top: 0, bottom: 12 }))
            .show(ui, |ui| self.sidebar_bottom(ui));
    }

    fn sidebar_bottom(&mut self, ui: &mut egui::Ui) {
        let has = self.mgr.is_some();
        ui.label(small("SPT FOLDER"));
        let mut lines: Vec<(String, egui::Color32)> = vec![];
        if !has {
            lines.push(("No SPT folder selected".into(), WARN));
        } else {
            let v = &self.snap.spt_version;
            lines.push((if v.is_empty() { "SPT version unknown (Settings)".into() } else { format!("SPT {v}") }, FG));
            lines.push((format!("Server mods: {}", self.snap.server_mods_rel), MUTED));
            if !self.snap.has_folders {
                lines.push(("⚠ no BepInEx or user/mods folder here".into(), WARN));
            } else if !(self.snap.can_server && self.snap.can_game) {
                lines.push(("Launch: set commands in Settings".into(), MUTED));
            }
        }
        ui.spacing_mut().item_spacing.y = 3.0;
        for (t, c) in lines {
            ui.add(egui::Label::new(RichText::new(t).color(c).size(12.5)).wrap());
        }
        if let Some(spt) = &self.spt {
            let p = spt.root.display().to_string();
            let r = ui.add(egui::Label::new(RichText::new(short_path(&p, 30)).color(FG).size(12.5)).sense(egui::Sense::click()))
                .on_hover_text(format!("{p}\n(click to open the folder)"));
            if r.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if r.clicked() {
                let _ = open_path(&spt.root);
            }
        }
        ui.horizontal(|ui| {
            if link(ui, "Change folder").clicked() {
                self.choose_game_dir();
            }
            ui.label(muted("·"));
            if link(ui, "Settings").clicked() {
                self.open_settings();
            }
        });
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.add_space(8.0);
        card().inner_margin(egui::Margin::same(10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let running = self.server.as_ref().map(|s| s.running).unwrap_or(false);
            if running {
                ui.label(RichText::new(format!("● Running · port {}", self.server.as_ref().map(|s| s.port).unwrap_or(0))).color(OK))
                    .on_hover_text(self.server.as_ref().map(|s| s.detail.clone()).unwrap_or_default());
            } else {
                ui.label(RichText::new("○ Server stopped").color(MUTED));
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().button_padding = egui::vec2(8.0, 3.0);
                if ui.add_enabled(has, egui::Button::new(if running { "Restart" } else { "Start server" })).clicked() {
                    self.launch(runner::Which::Server, None);
                }
                if ui.add_enabled(has && running, egui::Button::new("Stop")).clicked() {
                    self.stop_server(None);
                }
            });
            if ui.add_enabled(has, egui::Button::new("Open launcher")).on_hover_text("Start the SPT launcher (the server must be running)").clicked() {
                self.launch(runner::Which::Game, None);
            }
        });
        ui.add_space(8.0);
        let play = egui::Button::new(RichText::new("▶  PLAY").family(bold_family()).size(19.0).color(if has { ACCENT_FG } else { DISABLED }))
            .fill(if has { ACCENT } else { PANEL2 }).min_size(egui::vec2(ui.available_width(), 46.0)).corner_radius(8);
        let r = ui.add_enabled(has, play).on_hover_text("Start the server, wait until it answers, then open the launcher");
        if r.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if r.clicked() {
            self.play();
        }
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            let busy = self.busy.clone();
            let p = lock(&self.progress).clone();
            match &busy {
                Some(b) => {
                    let label = if p.label.is_empty() { b.clone() } else { p.label.clone() };
                    ui.add(egui::Spinner::new().size(14.0).color(ACCENT));
                    let text = if p.total > 0 && p.bytes {
                        format!("{label} — {} of {}", human_size(p.done), human_size(p.total))
                    } else if p.bytes && p.done > 0 {
                        format!("{label} — {}", human_size(p.done))
                    } else {
                        format!("{label}…")
                    };
                    ui.label(RichText::new(text).color(FG));
                    if p.total > 0 {
                        let frac = (p.done as f32 / p.total as f32).clamp(0.0, 1.0);
                        ui.add(egui::ProgressBar::new(frac).desired_width(180.0).desired_height(8.0).fill(ACCENT));
                    }
                    if let Some(c) = self.cancel_label.clone() {
                        if ui.small_button(c).clicked() {
                            self.cancel.store(true, Ordering::SeqCst);
                            self.log("Cancelling…", Level::Warn);
                        }
                    }
                }
                None => {
                    let queued = self.pending.len();
                    ui.label(RichText::new(if queued > 0 { format!("{queued} waiting to install") } else { "Ready".into() }).color(MUTED));
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let arrow = if self.show_log { "▾" } else { "▴" };
                if ui.add(egui::Button::new(RichText::new(format!("Activity {arrow}")).size(12.5)).frame(false)).clicked() {
                    self.show_log = !self.show_log;
                }
                if let Some(l) = lock(&self.log).last() {
                    let c = if l.level == Level::Info { MUTED } else { level_color(l.level) };
                    ui.add(egui::Label::new(RichText::new(&l.msg).color(c).size(12.5)).truncate());
                }
            });
        });
    }

    fn log_drawer(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(section("Activity"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Hide").clicked() {
                    self.show_log = false;
                }
                if ui.small_button("Clear").clicked() {
                    lock(&self.log).clear();
                }
                if ui.small_button("Copy").clicked() {
                    let t = lock(&self.log).iter().map(|l| format!("{} {}", l.time, l.msg)).collect::<Vec<_>>().join("\n");
                    self.egui.copy_text(t);
                }
            });
        });
        egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.spacing_mut().interact_size.y = 16.0;
            for l in lock(&self.log).iter() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&l.time).monospace().color(DISABLED).size(11.5));
                    ui.label(RichText::new(&l.msg).color(level_color(l.level)).size(13.0));
                });
            }
        });
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if !self.dialogs.is_empty() {
            return;
        }
        let (p1, p2, p3, save, f5) = ctx.input_mut(|i| (
            i.consume_key(Modifiers::COMMAND, Key::Num1),
            i.consume_key(Modifiers::COMMAND, Key::Num2),
            i.consume_key(Modifiers::COMMAND, Key::Num3),
            i.consume_key(Modifiers::COMMAND, Key::S),
            i.consume_key(Modifiers::NONE, Key::F5),
        ));
        if p1 { self.page = Page::Mods; }
        if p2 { self.page = Page::Browse; }
        if p3 { self.page = Page::Share; }
        if save { self.save_profile(); }
        if f5 { self.refresh(false); }
    }

    fn handle_drops(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if !dropped.is_empty() {
            self.log(format!("Dropped {} file(s) — installing.", dropped.len()), Level::Info);
            self.page = Page::Mods;
            self.queue_paths(dropped);
        }
    }
}

fn nav_item(ui: &mut egui::Ui, selected: bool, label: &str, badge: &str) -> egui::Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 38.0), egui::Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, 8.0, CARD);
        p.rect_filled(egui::Rect::from_min_size(rect.min + egui::vec2(0.0, 8.0), egui::vec2(3.0, rect.height() - 16.0)), 2.0, ACCENT);
    } else if resp.hovered() {
        p.rect_filled(rect, 8.0, hover_fill());
    }
    let color = if selected { FG } else if resp.hovered() { FG } else { MUTED };
    let font = if selected { egui::FontId::new(15.0, bold_family()) } else { egui::FontId::proportional(15.0) };
    p.text(rect.left_center() + egui::vec2(16.0, 0.0), egui::Align2::LEFT_CENTER, label, font, color);
    if !badge.is_empty() {
        let g = p.layout_no_wrap(badge.to_string(), egui::FontId::proportional(11.5), if selected { ACCENT_FG } else { FG });
        let bw = g.size().x + 14.0;
        let br = egui::Rect::from_center_size(rect.right_center() - egui::vec2(12.0 + bw / 2.0, 0.0), egui::vec2(bw, 20.0));
        p.rect_filled(br, 10.0, if selected { ACCENT } else { PANEL2 });
        p.galley(br.center() - g.size() / 2.0, g, FG);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn hover_fill() -> egui::Color32 {
    HOVER
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // results from background work
        while let Ok(cb) = self.rx.try_recv() {
            cb(self);
        }
        if self.needs_sync && self.busy.is_none() {
            self.sync();
        }
        if self.log_alert.swap(false, Ordering::Relaxed) {
            self.show_log = true;
        }
        self.poll_server();
        self.pump();
        self.handle_drops(&ctx);
        self.shortcuts(&ctx);
        if let Some(r) = ctx.input(|i| i.viewport().inner_rect) {
            self.window_size = Some(r.size());
        }

        egui::Panel::left("side").exact_size(232.0).resizable(false)
            .frame(egui::Frame::new().fill(SIDE).inner_margin(egui::Margin { left: 12, right: 12, top: 0, bottom: 0 }))
            .show(ui, |ui| self.sidebar(ui));
        egui::Panel::bottom("status").exact_size(32.0).resizable(false)
            .frame(egui::Frame::new().fill(SIDE).inner_margin(egui::Margin::symmetric(14, 0)))
            .show(ui, |ui| self.status_bar(ui));
        if self.show_log {
            egui::Panel::bottom("log").resizable(true).default_size(180.0).min_size(90.0)
                .frame(egui::Frame::new().fill(hex_panel()).inner_margin(egui::Margin::symmetric(14, 8)))
                .show(ui, |ui| self.log_drawer(ui));
        }
        egui::CentralPanel::default_margins().frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin { left: 22, right: 22, top: 16, bottom: 10 }))
            .show(ui, |ui| match self.page {
                Page::Mods => mods::page(self, ui),
                Page::Browse => forge_page::page(self, ui),
                Page::Share => share::page(self, ui),
            });

        // file drag hover overlay
        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let rect = ctx.content_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("drop")));
            painter.rect_filled(rect, 0.0, egui::Color32::from_black_alpha(170));
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, "Drop mod archives to install them", egui::FontId::new(24.0, bold_family()), ACCENT_HI);
        }

        dialogs::show(self, &ctx);

        if self.busy.is_some() || self.play_waiting.load(Ordering::Relaxed) {
            ctx.request_repaint_after(Duration::from_millis(250));
        } else {
            ctx.request_repaint_after(Duration::from_secs(3));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(s) = self.window_size {
            self.cfg.geometry = format!("{}x{}", s.x.round() as i64, s.y.round() as i64);
            self.cfg.save();
        }
        if let Some(m) = &self.mgr {
            if self.busy.is_none() {
                if let Some(g) = try_lock(m) {
                    g.clean_work_dir();
                }
            }
        }
    }
}

fn hex_panel() -> egui::Color32 {
    hex_rgb(0x111315)
}

fn hex_rgb(rgb: u32) -> egui::Color32 {
    egui::Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}
