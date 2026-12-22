//! Unpacking mod archives: zip (incl. Deflate64/LZMA/zstd), tar(.gz), 7z built in;
//! 7-Zip / bsdtar / unrar as a fallback (e.g. .rar).

use crate::util::*;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A safe destination for an archive member, or None if it tries to escape `dest`.
pub fn safe_target(dest: &Path, member: &str) -> Option<PathBuf> {
    let member = member.replace('\\', "/");
    let parts: Vec<&str> = member.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    if parts.is_empty() || parts.iter().any(|p| *p == "..") || parts[0].contains(':') {
        return None;
    }
    let mut t = dest.to_path_buf();
    for p in parts {
        t.push(p);
    }
    Some(t)
}

fn is_zip(p: &Path) -> bool {
    let mut b = [0u8; 4];
    File::open(p).and_then(|mut f| f.read_exact(&mut b)).is_ok() && &b == b"PK\x03\x04"
        || File::open(p).ok().and_then(|f| zip::ZipArchive::new(BufReader::new(f)).ok()).is_some()
}

fn extract_zip(src: &Path, dest: &Path) -> std::result::Result<(), String> {
    let f = File::open(src).map_err(|e| e.to_string())?;
    let mut za = zip::ZipArchive::new(BufReader::new(f)).map_err(|e| e.to_string())?;
    for i in 0..za.len() {
        let mut entry = za.by_index(i).map_err(|e| e.to_string())?;
        let name = match entry.name() {
            Ok(n) => n.into_owned(),
            Err(_) => String::from_utf8_lossy(entry.name_raw()).into_owned(),
        };
        let Some(target) = safe_target(dest, &name) else { continue };
        if entry.is_dir() || name.ends_with('/') || name.ends_with('\\') {
            std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
            continue;
        }
        if entry.is_symlink() {
            continue;
        }
        if let Some(p) = target.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let mut out = File::create(&target).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut out).map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(())
}

fn extract_tar(src: &Path, dest: &Path) -> std::result::Result<(), String> {
    let low = file_name(src).to_lowercase();
    let f = File::open(src).map_err(|e| e.to_string())?;
    let reader: Box<dyn Read> = if low.ends_with(".gz") || low.ends_with(".tgz") {
        Box::new(flate2::read::GzDecoder::new(BufReader::new(f)))
    } else {
        Box::new(BufReader::new(f))
    };
    let mut ar = tar::Archive::new(reader);
    for entry in ar.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let kind = entry.header().entry_type();
        let path = entry.path().map_err(|e| e.to_string())?.to_string_lossy().into_owned();
        let Some(target) = safe_target(dest, &path) else { continue };
        if kind.is_dir() {
            std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
        } else if kind.is_file() {
            if let Some(p) = target.parent() {
                std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
            }
            let mut out = File::create(&target).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn looks_like_tar(src: &Path) -> bool {
    let low = file_name(src).to_lowercase();
    low.ends_with(".tar") || low.ends_with(".tar.gz") || low.ends_with(".tgz")
}

fn is_7z(src: &Path) -> bool {
    let mut b = [0u8; 6];
    File::open(src).and_then(|mut f| f.read_exact(&mut b)).is_ok() && b == [b'7', b'z', 0xBC, 0xAF, 0x27, 0x1C]
}

pub fn find_7zip() -> Option<PathBuf> {
    for n in ["7z", "7zz", "7za", "7zr"] {
        if let Some(p) = which(n) {
            return Some(p);
        }
    }
    if IS_WINDOWS {
        for var in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(base) = std::env::var_os(var) {
                let p = PathBuf::from(base).join("7-Zip").join("7z.exe");
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    None
}

/// Find a program on PATH.
pub fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let exts: Vec<String> = if IS_WINDOWS { vec![".exe".into(), ".bat".into(), ".cmd".into(), String::new()] } else { vec![String::new()] };
    for dir in std::env::split_paths(&path) {
        for ext in &exts {
            let p = dir.join(format!("{name}{ext}"));
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let p = Path::new(name);
    if p.is_absolute() && p.is_file() {
        return Some(p.to_path_buf());
    }
    None
}

pub fn no_window(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

fn clear_dir(d: &Path) {
    if let Ok(rd) = std::fs::read_dir(d) {
        for e in rd.flatten() {
            let p = e.path();
            let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        }
    }
}

fn sanitize_tree(root: &Path) {
    for e in walkdir::WalkDir::new(root).into_iter().flatten() {
        if e.path_is_symlink() {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn dir_has_files(d: &Path) -> bool {
    std::fs::read_dir(d).map(|mut r| r.next().is_some()).unwrap_or(false)
}

pub fn extract_archive(src: &Path, dest: &Path, log: &LogFn) -> Result<()> {
    let mut errors: Vec<String> = vec![];
    let built_in: Option<std::result::Result<(), String>> = if is_zip(src) {
        Some(extract_zip(src, dest))
    } else if is_7z(src) {
        Some(sevenz_rust2::decompress_file(src, dest).map_err(|e| e.to_string()))
    } else if looks_like_tar(src) {
        Some(extract_tar(src, dest))
    } else {
        None
    };
    match built_in {
        Some(Ok(())) => {
            sanitize_tree(dest);
            return Ok(());
        }
        Some(Err(e)) => {
            if e.contains("No space left") {
                return err(format!("Ran out of disk space while unpacking {}.", file_name(src)));
            }
            log(&format!("Built-in unpacker couldn't read {} ({e}); trying 7-Zip / bsdtar…", file_name(src)), Level::Warn);
            errors.push(format!("built-in unpacker: {e}"));
            clear_dir(dest);
        }
        None => {}
    }
    let mut tools: Vec<Vec<String>> = vec![];
    if let Some(sz) = find_7zip() {
        tools.push(vec![sz.to_string_lossy().into(), "x".into(), "-y".into(), "-bd".into(),
            format!("-o{}", dest.display()), src.to_string_lossy().into()]);
    }
    if ext_lower(src) == ".rar" {
        if let Some(u) = which("unrar") {
            tools.push(vec![u.to_string_lossy().into(), "x".into(), "-o+".into(), "-y".into(),
                src.to_string_lossy().into(), format!("{}{}", dest.display(), std::path::MAIN_SEPARATOR)]);
        }
    }
    for n in if IS_WINDOWS { vec!["tar"] } else { vec!["bsdtar", "tar"] } {
        if let Some(p) = which(n) {
            tools.push(vec![p.to_string_lossy().into(), "-xf".into(), src.to_string_lossy().into(), "-C".into(),
                dest.to_string_lossy().into()]);
        }
    }
    for t in tools {
        let mut cmd = Command::new(&t[0]);
        cmd.args(&t[1..]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        no_window(&mut cmd);
        let name = file_name(Path::new(&t[0]));
        match cmd.output() {
            Ok(out) if out.status.success() && dir_has_files(dest) => {
                sanitize_tree(dest);
                return Ok(());
            }
            Ok(out) => {
                let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
                let why = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().chars().take(160).collect::<String>();
                errors.push(format!("{name}: exit {}{}", out.status.code().unwrap_or(-1),
                    if why.is_empty() { String::new() } else { format!(" ({why})") }));
                clear_dir(dest);
            }
            Err(e) => errors.push(format!("{name}: {e}")),
        }
    }
    let hint = if IS_WINDOWS {
        "Installing 7-Zip (https://www.7-zip.org) lets the manager open .rar and unusual archives."
    } else {
        "Installing 7-Zip lets the manager open .rar and unusual archives: `sudo pacman -S 7zip` (CachyOS/Arch)."
    };
    let detail = if errors.is_empty() { String::new() } else { format!("\n\nTried: {}", errors.join("; ")) };
    err(format!("Could not extract '{}'.\n{hint}{detail}", file_name(src)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    pub fn make_zip(path: &Path, files: &[(&str, &[u8])]) {
        let f = File::create(path).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        for (n, d) in files {
            zw.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            zw.write_all(d).unwrap();
        }
        zw.finish().unwrap();
    }

    #[test]
    fn zip_slip_and_backslashes() {
        let t = tempfile::tempdir().unwrap();
        let z = t.path().join("a.zip");
        make_zip(&z, &[("../../evil.txt", b"x"), ("BepInEx\\plugins\\Win.dll", b"y"), ("ok/a.txt", b"z")]);
        let dest = t.path().join("out");
        std::fs::create_dir(&dest).unwrap();
        extract_archive(&z, &dest, &null_log()).unwrap();
        assert!(!t.path().join("evil.txt").exists());
        assert!(dest.join("BepInEx/plugins/Win.dll").is_file());
        assert!(dest.join("ok/a.txt").is_file());
    }

    #[test]
    fn tar_gz() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("m.tar.gz");
        {
            let f = File::create(&p).unwrap();
            let gz = flate2::write::GzEncoder::new(f, flate2::Compression::default());
            let mut b = tar::Builder::new(gz);
            let data = b"hello";
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            b.append_data(&mut h, "BepInEx/plugins/T.dll", &data[..]).unwrap();
            b.into_inner().unwrap().finish().unwrap();
        }
        let dest = t.path().join("out");
        std::fs::create_dir(&dest).unwrap();
        extract_archive(&p, &dest, &null_log()).unwrap();
        assert_eq!(std::fs::read(dest.join("BepInEx/plugins/T.dll")).unwrap(), b"hello");
    }
}
