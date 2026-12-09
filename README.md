# Vitrina

Widgets de escritorio estilo macOS para Linux (Wayland). Rust + wlr-layer-shell + wgpu (Vulkan), con
su propio renderizador 2D (SDF) y tipografía Inter embebida; sin toolkits de interfaz.

Widgets: Reloj (ciudad y reloj mundial), Calendario, Tiempo (Open-Meteo), Monitor del sistema
(CPU/GPU/RAM/temperatura), Baterías (mandos, ratones…), Notas, Recordatorios, Música (MPRIS) y Fotos.

- `vitrina` abre la galería («Editar widgets»): clic o arrastre para añadir, «−» para quitar.
- Arrastra los widgets en el escritorio; se alinean con los demás.
- Clic derecho en un widget: tamaño, ajustes (ciudad), eliminar, fondo de vidrio (desenfoque de KWin), tema.
- Datos en `~/.config/vitrina/` (`config.toml`, `notas.md`, `recordatorios.md`, `eventos.txt`).

Funciona en compositores con wlr-layer-shell (KDE Plasma 6, Hyprland, Sway, niri…). GNOME no lo soporta.

Compilar: `scripts/build_bc250.sh` (podman en la BC-250) o `cargo build --release` en `source/`.
Instalar (sin root): `scripts/user/instalar.sh vitrina`. Más detalles en `docs/`.
