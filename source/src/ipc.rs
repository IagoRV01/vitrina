//! Single-instance control channel: `vitrina ctl <orden>` talks to the running daemon.
//! Linux: a Unix socket in $XDG_RUNTIME_DIR. Windows: a loopback TCP port written, with a
//! random token, to %LOCALAPPDATA%\Vitrina\control.txt (only the user can read it).
use crate::data::Msg;
use crate::plat::Tx;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::time::Duration;

#[cfg(unix)]
mod imp {
    use super::*;
    use std::os::unix::net::{UnixListener, UnixStream};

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

    pub fn serve(tx: Tx) -> Result<(), String> {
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
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::net::{TcpListener, TcpStream};

    fn info_path() -> PathBuf {
        crate::util::runtime_dir().join("control.txt")
    }

    /// (port, token, pid) of the running instance.
    fn info() -> Option<(u16, String, u32)> {
        let s = std::fs::read_to_string(info_path()).ok()?;
        let mut it = s.split_whitespace();
        Some((it.next()?.parse().ok()?, it.next()?.to_string(), it.next()?.parse().ok()?))
    }

    pub fn send(cmd: &str) -> Result<String, String> {
        let (port, token, pid) = info().ok_or("no hay fichero de control")?;
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(800)).map_err(|e| e.to_string())?;
        s.set_read_timeout(Some(Duration::from_secs(3))).ok();
        // let the daemon bring its gallery to the front when we ask for it
        crate::plat::allow_foreground(pid);
        s.write_all(format!("{token} {cmd}\n").as_bytes()).map_err(|e| e.to_string())?;
        let mut r = BufReader::new(s);
        let mut line = String::new();
        r.read_line(&mut line).map_err(|e| e.to_string())?;
        Ok(line.trim().to_string())
    }

    pub fn serve(tx: Tx) -> Result<(), String> {
        if send("ping").is_ok() {
            return Err("ya hay una Vitrina en marcha".into());
        }
        let l = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
        let port = l.local_addr().map_err(|e| e.to_string())?.port();
        let token = format!("{:016x}{:016x}", crate::util::random_u64(), crate::util::random_u64());
        let _ = std::fs::create_dir_all(crate::util::runtime_dir());
        std::fs::write(info_path(), format!("{port} {token} {}\n", std::process::id())).map_err(|e| e.to_string())?;
        std::thread::Builder::new()
            .name("ipc".into())
            .spawn(move || {
                for c in l.incoming().flatten() {
                    let mut c = c;
                    c.set_read_timeout(Some(Duration::from_secs(2))).ok();
                    let mut line = String::new();
                    {
                        let mut r = BufReader::new(&c);
                        if r.read_line(&mut line).is_err() {
                            continue;
                        }
                    }
                    let Some((tok, cmd)) = line.trim().split_once(' ') else { continue };
                    if tok != token {
                        continue;
                    }
                    let cmd = cmd.trim().to_string();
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
        if info().map(|(_, _, pid)| pid == std::process::id()).unwrap_or(false) {
            let _ = std::fs::remove_file(info_path());
        }
    }
}

pub use imp::{cleanup, send, serve};
