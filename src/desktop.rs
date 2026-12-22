//! Linux app-menu entry and desktop icon, made by the program itself (`CTMM --install`, or the
//! button in Settings), so the single downloaded file is all that's needed.

use crate::util::*;
use std::path::{Path, PathBuf};

const NAME: &str = "ctmm";
/// Menu entry made by versions up to 2.0.
const OLD_NAME: &str = "cavan-spt-mod-manager";
const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

fn data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn apps_dir() -> PathBuf {
    data_home().join("applications")
}

fn icons_dir() -> PathBuf {
    data_home().join("icons/hicolor/256x256/apps")
}

/// The user's desktop folder (`xdg-user-dir DESKTOP`, else ~/Desktop), if it exists.
fn desktop_dir() -> Option<PathBuf> {
    let from_xdg = std::process::Command::new("xdg-user-dir").arg("DESKTOP").output().ok()
        .filter(|o| o.status.success())
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
        .filter(|p| !p.as_os_str().is_empty());
    let d = from_xdg.or_else(|| dirs::desktop_dir()).or_else(|| dirs::home_dir().map(|h| h.join("Desktop")))?;
    d.is_dir().then_some(d)
}

/// Quote a path for a .desktop file's Exec line.
fn exec_quote(p: &Path) -> String {
    let s = p.to_string_lossy();
    let mut out = String::from("\"");
    for c in s.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

fn entry_text(exe: &Path) -> String {
    let dir = exe.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    format!("[Desktop Entry]
Type=Application
Version=1.0
Name={APP_NAME}
GenericName={APP_FULL_NAME}
Comment=Install and manage Single Player Tarkov (SPT) mods
Exec={} %F
Path={dir}
Icon={NAME}
Terminal=false
Categories=Game;Utility;
Keywords=SPT;Tarkov;mods;BepInEx;CTMM;Cavan;
MimeType=application/zip;application/x-7z-compressed;application/vnd.rar;application/x-rar;
StartupWMClass={NAME}
", exec_quote(exe))
}

#[cfg(unix)]
fn make_executable(p: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(md) = std::fs::metadata(p) {
        let mut perm = md.permissions();
        perm.set_mode(perm.mode() | 0o755);
        let _ = std::fs::set_permissions(p, perm);
    }
}

#[cfg(not(unix))]
fn make_executable(_p: &Path) {}

fn refresh_menu() {
    let _ = std::process::Command::new("update-desktop-database").arg(apps_dir())
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
}

fn remove_entries() {
    let desktop = desktop_dir();
    for n in [NAME, OLD_NAME] {
        let _ = std::fs::remove_file(apps_dir().join(format!("{n}.desktop")));
        let _ = std::fs::remove_file(icons_dir().join(format!("{n}.png")));
        if let Some(d) = &desktop {
            let _ = std::fs::remove_file(d.join(format!("{n}.desktop")));
        }
    }
}

/// Is there an app-menu entry for this program file?
pub fn is_installed() -> bool {
    let Ok(txt) = std::fs::read_to_string(apps_dir().join(format!("{NAME}.desktop"))) else { return false };
    match std::env::current_exe() {
        Ok(exe) => txt.contains(&exec_quote(&exe)),
        Err(_) => true,
    }
}

/// Add the app-menu entry and desktop icon for the running program. Returns a message for the user.
pub fn install() -> Result<String> {
    if IS_WINDOWS {
        return err("The app-menu entry is for Linux.");
    }
    let exe = std::env::current_exe().map_err(|e| MmError(format!("Couldn't find this program's file: {e}")))?;
    let exe = exe.canonicalize().unwrap_or(exe);
    make_executable(&exe);
    remove_entries();
    std::fs::create_dir_all(apps_dir())?;
    std::fs::create_dir_all(icons_dir())?;
    std::fs::write(icons_dir().join(format!("{NAME}.png")), ICON_PNG)?;
    let text = entry_text(&exe);
    let menu = apps_dir().join(format!("{NAME}.desktop"));
    std::fs::write(&menu, &text)?;
    make_executable(&menu);
    let mut msg = format!("Added {APP_NAME} to your app menu (under Games).");
    if let Some(d) = desktop_dir() {
        let icon = d.join(format!("{NAME}.desktop"));
        if std::fs::write(&icon, &text).is_ok() {
            make_executable(&icon);
            // GNOME needs desktop launchers marked as trusted; KDE only needs the exec bit
            let _ = std::process::Command::new("gio").args(["set", &icon.to_string_lossy(), "metadata::trusted", "true"])
                .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
            msg = format!("Added {APP_NAME} to your app menu (under Games) and put an icon on your desktop.");
        }
    }
    refresh_menu();
    Ok(format!("{msg}\nIt starts {}. If you move that file, add it again.", exe.display()))
}

/// Remove the app-menu entry and desktop icon (also the ones from before the rename).
pub fn uninstall() -> String {
    remove_entries();
    refresh_menu();
    "Removed the app-menu entry and desktop icon.".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_line_is_quoted() {
        assert_eq!(exec_quote(Path::new("/home/a b/CTMM")), "\"/home/a b/CTMM\"");
        assert_eq!(exec_quote(Path::new("/x/$y\"z")), "\"/x/\\$y\\\"z\"");
        let t = entry_text(Path::new("/opt/My Apps/CTMM-linux-x86_64"));
        assert!(t.contains("Exec=\"/opt/My Apps/CTMM-linux-x86_64\" %F"));
        assert!(t.contains("Path=/opt/My Apps\n") && t.contains("Icon=ctmm\n") && t.contains("StartupWMClass=ctmm\n"));
    }
}
