//! Vitrina — widgets de escritorio estilo macOS para Linux (Wayland).
mod app;
mod config;
mod data;
mod draw;
mod gpu;
mod icons;
mod ipc;
mod text;
mod theme;
mod ui;
mod util;
mod widgets;

const HELP: &str = "Vitrina — widgets de escritorio estilo macOS

Uso:
  vitrina              abre la galería de widgets (arranca Vitrina si no está en marcha)
  vitrina --daemon     arranca en segundo plano sin abrir la galería (inicio de sesión)
  vitrina ctl ORDEN    envía una orden a la Vitrina en marcha:
                       edit | close | reload | quit | add TIPO [pequeno|mediano|grande]
                       theme auto|claro|oscuro | glass on|off
  vitrina --version

Configuración y datos: ~/.config/vitrina/ (config.toml, notas.md, recordatorios.md, eventos.txt)";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(|s| s.as_str()).unwrap_or("") {
        "-h" | "--help" | "ayuda" => println!("{HELP}"),
        "-V" | "--version" => println!("vitrina {}", env!("CARGO_PKG_VERSION")),
        "--daemon" | "daemon" => {
            if ipc::send("ping").is_ok() {
                return;
            }
            app::run(false);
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
        _ => {
            if ipc::send("edit").is_ok() {
                return;
            }
            app::run(true);
        }
    }
}
