# Vitrina

Widgets de escritorio estilo macOS para **Linux (Wayland)** y **Windows 10/11**. Rust + wgpu, con su
propio renderizador 2D (SDF) y tipografía Inter embebida; sin toolkits de interfaz.

Widgets: Reloj (ciudad y reloj mundial), Calendario, Tiempo (Open-Meteo), Monitor del sistema
(CPU, todas las GPU, RAM, discos y temperaturas), Baterías, Notas, Recordatorios, Música, Fotos y **Límites de IA**
(lo que te queda de Claude, Codex y Antigravity en la ventana de 5 horas y en la semanal, también de las
cuentas que uses en T3 Code).

- Abre «Vitrina»/«Widgets» (o ejecuta `vitrina`) para la galería: clic o arrastre para añadir, «−» para quitar.
- Arrastra los widgets en el escritorio; se alinean con los demás.
- Si cambia la resolución o la escala (Sunshine, otro monitor…) se recolocan solos, y cada pantalla recuerda su orden.
- Clic derecho en un widget: tamaño, ciudad, eliminar, fondo de vidrio, tema.

## Instalar

**Windows**: descarga `Vitrina-windows-x64.zip` de Releases, descomprime y abre `Vitrina.exe`. Se instala
para tu usuario (sin administrador) en `%LOCALAPPDATA%\Programs\Vitrina`, aparece en el menú Inicio y
arranca con Windows. Se desinstala desde Configuración → Aplicaciones. Datos en `%APPDATA%\Vitrina`.

**Linux** (KDE Plasma 6, Hyprland, Sway, niri…; GNOME no tiene layer-shell): descarga
`vitrina-linux-x86_64.tar.gz`, descomprime y ejecuta `./instalar.sh`. Datos en `~/.config/vitrina/`.

## Límites de IA

Lee, sin modificar nada, los inicios de sesión que ya tienes en el equipo:
Claude Code (`~/.claude/.credentials.json`) o la app de escritorio de Claude en Windows, Codex
(`~/.codex`) y Antigravity (mientras está abierto). Los tokens solo se envían al servicio que los emitió.

Si usas **T3 Code**, añade todas sus cuentas con los límites que T3 guarda en `~/.t3/caches` (no toca sus
inicios de sesión). Dos cuentas con el mismo nombre se numeran; si las renombras en T3, sale el nombre.

Compilar: ver `docs/ARQUITECTURA.md`.
