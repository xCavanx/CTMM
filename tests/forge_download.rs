//! Download tests against a tiny local HTTP server (never touches sp-mod.com download links).

use ctmm::forge::{self, ForgeError};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

fn zip_bytes() -> Vec<u8> {
    let mut cur = std::io::Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut cur);
        zw.start_file("BepInEx/plugins/Fake/Fake.dll", zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(b"BepInEx").unwrap();
        zw.finish().unwrap();
    }
    cur.into_inner()
}

fn server() -> String {
    std::env::set_var("NO_PROXY", "127.0.0.1,localhost");
    std::env::set_var("no_proxy", "127.0.0.1,localhost");
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            std::thread::spawn(move || {
                let mut s = s;
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                loop {
                    let mut h = String::new();
                    if r.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" { break; }
                }
                let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
                let z = zip_bytes();
                let resp: Vec<u8> = match path.as_str() {
                    "/redirect" => b"HTTP/1.1 302 Found\r\nLocation: /files/real\r\nContent-Length: 0\r\n\r\n".to_vec(),
                    "/files/real" => [format!("HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"Fake Mod 1.2.0.zip\"\r\nContent-Length: {}\r\n\r\n", z.len()).into_bytes(), z].concat(),
                    "/noname" => [format!("HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Length: {}\r\n\r\n", z.len()).into_bytes(), z].concat(),
                    "/page" => b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 50\r\n\r\n<!DOCTYPE html><html><body>Mega page</body></html>".to_vec(),
                    p if p.starts_with("/huge/") => {
                        let size: u64 = p[6..].parse().unwrap();
                        let mut v = format!("HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Length: {size}\r\n\r\n").into_bytes();
                        for _ in 0..200 { v.extend(&z); }
                        v
                    }
                    _ => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec(),
                };
                let _ = s.write_all(&resp);
            });
        }
    });
    addr
}

fn no_cancel() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

#[test]
fn downloads() {
    let base = server();
    let t = tempfile::tempdir().unwrap();
    let dir = t.path();
    // redirect + Content-Disposition name + progress
    let last = std::sync::Mutex::new((0u64, 0u64));
    let p = forge::download(&format!("{base}/redirect"), dir, "x.zip", &|d, tot| *last.lock().unwrap() = (d, tot), &no_cancel()).unwrap();
    assert_eq!(p.file_name().unwrap(), "Fake Mod 1.2.0.zip");
    assert_eq!(std::fs::read(&p).unwrap(), zip_bytes());
    assert_eq!(*last.lock().unwrap(), (zip_bytes().len() as u64, zip_bytes().len() as u64));
    // fallback name
    let p = forge::download(&format!("{base}/noname"), dir, "Fallback-1.0.zip", &|_, _| {}, &no_cancel()).unwrap();
    assert_eq!(p.file_name().unwrap(), "Fallback-1.0.zip");
    // a web page instead of a file
    match forge::download(&format!("{base}/page"), &dir.join("p"), "x.zip", &|_, _| {}, &no_cancel()) {
        Err(ForgeError::NeedsBrowser(_, url)) => assert!(url.ends_with("/page")),
        other => panic!("expected NeedsBrowser, got {other:?}"),
    }
    // over 10 GB refused; 6 GB allowed (cancelled after the first chunk); cut-off detected
    match forge::download(&format!("{base}/huge/{}", 11u64 << 30), &dir.join("h"), "x.zip", &|_, _| {}, &no_cancel()) {
        Err(ForgeError::Msg(m)) => assert!(m.contains("limit") || m.contains("disk space"), "{m}"),
        other => panic!("{other:?}"),
    }
    let cancel = Arc::new(AtomicBool::new(true));
    match forge::download(&format!("{base}/huge/{}", 10u64 << 20), &dir.join("c"), "x.zip", &|_, _| {}, &cancel) {
        Err(ForgeError::Cancelled) => {}
        other => panic!("expected Cancelled, got {other:?}"),
    }
    match forge::download(&format!("{base}/huge/{}", 10u64 << 20), &dir.join("t"), "x.zip", &|_, _| {}, &no_cancel()) {
        Err(ForgeError::Msg(m)) => assert!(m.contains("cut off"), "{m}"),
        other => panic!("expected cut off, got {other:?}"),
    }
    // http error
    assert!(forge::download(&format!("{base}/missing"), dir, "x.zip", &|_, _| {}, &no_cancel()).is_err());
    // download_to_temp cleans up after a failure
    let tmpbase = dir.join("work");
    assert!(forge::download_to_temp(&format!("{base}/page"), "x.zip", &tmpbase, &|_, _| {}, &no_cancel()).is_err());
    assert_eq!(std::fs::read_dir(&tmpbase).unwrap().count(), 0);
    let p = forge::download_to_temp(&format!("{base}/redirect"), "x.zip", &tmpbase, &|_, _| {}, &no_cancel()).unwrap();
    assert_eq!(p.parent().unwrap().parent().unwrap(), tmpbase);
}
