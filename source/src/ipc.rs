//! Single-instance control socket: `vitrina ctl <orden>` talks to the running daemon.
use crate::data::Msg;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

pub fn sock_path() -> PathBuf {
    crate::util::runtime_dir().join("vitrina.sock")
}

pub fn send(cmd: &str) -> Result<String, String> {
    let mut s = UnixStream::connect(sock_path()).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok();
    s.write_all(format!("{cmd}\n").as_bytes()).map_err(|e| e.to_string())?;
    let mut r = BufReader::new(s);
    let mut line = String::new();
    r.read_line(&mut line).map_err(|e| e.to_string())?;
    Ok(line.trim().to_string())
}

pub fn serve(tx: Sender<Msg>) -> Result<(), String> {
    let p = sock_path();
    if p.exists() {
        if UnixStream::connect(&p).is_ok() {
            return Err("ya hay una Vitrina en marcha".into());
        }
        let _ = std::fs::remove_file(&p);
    }
    let l = UnixListener::bind(&p).map_err(|e| e.to_string())?;
    std::thread::Builder::new()
        .name("ipc".into())
        .spawn(move || {
            for c in l.incoming().flatten() {
                let mut c = c;
                let mut line = String::new();
                {
                    let mut r = BufReader::new(&c);
                    if r.read_line(&mut line).is_err() {
                        continue;
                    }
                }
                let cmd = line.trim().to_string();
                let _ = c.write_all(b"ok\n");
                if cmd != "ping" && tx.send(Msg::Ipc(cmd)).is_err() {
                    return;
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn cleanup() {
    let _ = std::fs::remove_file(sock_path());
}
