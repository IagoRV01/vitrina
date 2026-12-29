//! Vitrina — widgets de escritorio estilo macOS para Linux (Wayland) y Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]
// each platform leaves some shared helpers unused
#![allow(dead_code)]
mod ai;
mod app;
mod config;
mod data;
mod draw;
mod gpu;
#[cfg_attr(target_os = "linux", path = "hw_linux.rs")]
#[cfg_attr(windows, path = "hw_win.rs")]
mod hw;
// its parsing is tested with made-up computers on any system
#[cfg(all(test, not(target_os = "linux")))]
mod hw_linux;
mod icons;
mod ipc;
mod layout;
mod plat;
#[cfg_attr(target_os = "linux", path = "sys_linux.rs")]
#[cfg_attr(windows, path = "sys_win.rs")]
mod sys;
mod t3;
mod text;
mod theme;
mod ui;
mod util;
#[cfg(target_os = "linux")]
mod wallpaper;
mod widgets;

const HELP: &str = "Vitrina — widgets de escritorio estilo macOS

Uso:
  vitrina              abre la galería de widgets (arranca Vitrina si no está en marcha)
  vitrina --daemon     arranca en segundo plano sin abrir la galería (inicio de sesión)
  vitrina ctl ORDEN    envía una orden a la Vitrina en marcha:
                       edit | close | reload | quit | refresh | add TIPO [pequeno|mediano|grande]
                       theme auto|claro|oscuro | glass on|off
  vitrina --version";

#[cfg(windows)]
const HELP_OS: &str = "
  vitrina --instalar        instala en %LOCALAPPDATA%\\Programs\\Vitrina (menú Inicio + inicio con Windows)
  vitrina --desinstalar     lo quita (añade --todo para borrar también los ajustes y notas)

Configuración y datos: %APPDATA%\\Vitrina (config.toml, notas.md, recordatorios.md, eventos.txt)";
#[cfg(not(windows))]
const HELP_OS: &str = "

Configuración y datos: ~/.config/vitrina/ (config.toml, notas.md, recordatorios.md, eventos.txt)";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(windows)]
    if !args.is_empty() {
        plat::attach_console();
    }
    match args.first().map(|s| s.as_str()).unwrap_or("") {
        "-h" | "--help" | "ayuda" => println!("{HELP}{HELP_OS}"),
        "-V" | "--version" => println!("vitrina {}", env!("CARGO_PKG_VERSION")),
        "--daemon" | "daemon" => {
            if ipc::send("ping").is_ok() {
                return;
            }
            plat::run(false);
        }
        "ctl" => {
            let msg = args[1..].join(" ");
            match ipc::send(&msg) {
                Ok(r) => println!("{r}"),
                Err(e) => {
                    eprintln!("Vitrina no está en marcha ({e})");
                    std::process::exit(1);
                }
            }
        }
        #[cfg(windows)]
        "--instalar" | "--install" => match plat::install() {
            Ok(exe) => {
                println!("Vitrina instalada en {}", exe.display());
                util::spawn(&exe.to_string_lossy(), &[]);
            }
            Err(e) => {
                eprintln!("No se pudo instalar: {e}");
                std::process::exit(1);
            }
        },
        #[cfg(windows)]
        "--desinstalar" | "--uninstall" => {
            plat::uninstall(args.iter().any(|a| a == "--todo" || a == "--all"));
            println!("Vitrina desinstalada");
        }
        _ => {
            // Windows: the downloaded exe installs itself on first use, then runs from there
            #[cfg(windows)]
            if !plat::is_installed_copy() && std::env::var_os("VITRINA_PORTABLE").is_none() {
                match plat::install() {
                    Ok(exe) => {
                        util::spawn(&exe.to_string_lossy(), &[]);
                        return;
                    }
                    Err(e) => util::log(&format!("instalación: {e}; se ejecuta sin instalar")),
                }
            }
            if ipc::send("edit").is_ok() {
                return;
            }
            plat::run(true);
        }
    }
}
