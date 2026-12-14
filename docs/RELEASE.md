## Vitrina 0.2.3

Widgets de escritorio estilo macOS para **Windows 10/11** y Linux (Wayland).

### Cambios en 0.2.3
- **Iconos reales** de Claude, Codex y Antigravity en el widget «Límites de IA»: se toman de las apps
  instaladas en el equipo (Windows) o de sus webs oficiales, y se guardan en caché. Codex cambia de
  versión clara a oscura según el tema.

### Cambios en 0.2.2
- **Windows arranca antes**: Windows retrasa unos 10 s los programas de inicio; al instalar, Vitrina quita
  ese retraso para tu usuario (lo restaura al desinstalar si lo puso ella), y dibuja con DirectX 12
  (Vulkan como respaldo), así los widgets aparecen en menos de un segundo tras el escritorio.
- **Linux con la app de escritorio de Claude**: el widget de IA lee ahora su historial de uso en Linux
  (`~/.config/Claude`, y también las versiones Flatpak y Snap), igual que en Windows.

### Lo que trae la serie 0.2
- **Versión para Windows**: widgets en el escritorio (sobre el fondo y debajo de las ventanas), galería,
  menú contextual, vidrio con tu fondo de pantalla difuminado, tema claro/oscuro del sistema, monitor con
  GPU NVIDIA, música de cualquier reproductor, instalación por usuario sin administrador.
- **Widget «Límites de IA»** (pequeño, mediano y grande): lo que te queda en la ventana de 5 horas y en la
  semanal de **Claude**, **Codex** y **Antigravity**. Se actualiza al abrir Vitrina, cada 5 minutos y en
  cuanto detecta que abres o usas una de esas apps; clic en el widget para actualizar al momento.
- Windows: los widgets ya no se esconden detrás del escritorio al encender el PC o al salir de un juego.

### Descargas
- `Vitrina-windows-x64.zip`: descomprime y abre `Vitrina.exe` (instala o actualiza la copia instalada).
- `vitrina-linux-x86_64.tar.gz`: descomprime y ejecuta `./instalar.sh` (KDE Plasma 6, Hyprland, Sway, niri…; glibc ≥ 2.34).
