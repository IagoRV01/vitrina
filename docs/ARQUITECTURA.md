# Vitrina — guía para agentes

Widgets de escritorio estilo macOS (Sonoma) para Linux/Wayland y Windows 10/11. Equipos del usuario:
la BC-250 (Bazzite 43, KDE Plasma 6.5 / KWin Wayland, RADV, 1920x1080 escala 1, `ssh pc2`) y su PC
con Windows 11 (4K al 150 %, dos RTX 5060 Ti, tema oscuro).

## Estructura
- `source/` crate Rust (`vitrina`). Fuentes Inter (OFL) embebidas en `source/fonts/`. Icono en
  `source/res/vitrina.ico` (lo genera `scripts/make_icon.py`; `build.rs` lo incrusta en el .exe).
- Linux: `scripts/build_bc250.sh` sincroniza `source/` a `~/vitrina-build/src` en la BC-250 y compila
  en la imagen podman `vitrina-builder` (Debian trixie; `scripts/build/Containerfile`) → `./target/vitrina`.
  `scripts/build_release_linux.sh` compila la release en Ubuntu 22.04 (`vitrina-builder-rel`, glibc 2.35,
  para que funcione en más distros) → `target/release/vitrina-linux-x86_64`.
- Windows: `cargo +stable-x86_64-pc-windows-msvc build --release` en `source/` con
  `CARGO_TARGET_DIR=debug/cargo-win` (la toolchain por defecto del PC es GNU: usar la MSVC). Copiar a
  `target/windows/Vitrina.exe`.
- `scripts/win_test.sh start|ctl|shot NOMBRE [over]|log|stop` prueba en Windows **sin molestar**:
  ventanas en -32000 (fuera de pantalla, nunca activas), datos en `debug/winhome` (`VITRINA_HOME`),
  `VITRINA_PORTABLE=1` evita la autoinstalación. `shot` guarda el último fotograma sobre el fondo de
  pantalla en `frames/`.
- `scripts/install_bc250.sh` instala `./target/vitrina` en la BC-250 con `scripts/user/instalar.sh`.
  `scripts/restart_bc250.sh [top]` relanza el binario de prueba como unidad `vitrina-test`;
  `scripts/shot.sh NOMBRE` captura la BC-250. `scripts/fake_mpris.py` reproductor MPRIS falso.
- `scripts/package_release.sh` arma `target/release/*.zip|*.tar.gz` y `gh release create`.

## Módulos (`source/src`)
- `app.rs` estado común (`App`, modos, `Key`, `Cursor`, botones con códigos evdev).
- `plat/` back-ends de ventanas; cada uno da `Plat`, `Surf`, `Tx`, `run()` y los ganchos
  `set_cursor`, `plat_mode_changed`, `plat_tick`, `update_regions`, `present`, `set_desk_top`, `shot`.
  - `plat/wayland.rs`: dos superficies layer-shell a pantalla completa: **desk** (capa Bottom, región de
    entrada = widgets) y **over** (Overlay, solo en menú/galería/ajustes). Desenfoque `org_kde_kwin_blur`
    (hay que recrear el objeto para que KWin relea la región). Callbacks de frame: tapado no pinta.
  - `plat/win.rs`: dos ventanas *layered* (WS_EX_LAYERED|TOOLWINDOW) del área de trabajo del monitor
    principal. desk: justo encima de la ventana del escritorio de Explorer (la que contiene
    SHELLDLL_DefView: Progman o un WorkerW) y debajo de las apps; WM_WINDOWPOSCHANGING y `plat_tick` (cada
    segundo) la recolocan ahí. ¡No usar HWND_BOTTOM: queda debajo de Progman y se ve solo tras pulsar
    Windows! Nunca se activa (MA_NOACTIVATE). over: TOPMOST, toma el teclado. Se pinta fuera de pantalla con wgpu, se lee el
    fotograma (BGRA premultiplicado) y se entrega con `UpdateLayeredWindow`; los píxeles con alfa 0 dejan
    pasar los clics, por eso el overlay pinta un «suelo» casi invisible. El wndproc **no toca `App`**:
    encola eventos que el bucle aplica (evita reentradas). Vidrio: no hay desenfoque del compositor, así
    que se difumina el fondo de pantalla (imagen `IMG_WALL`) y se dibuja detrás de las tarjetas.
    También instalación/desinstalación (`%LOCALAPPDATA%\Programs\Vitrina`, menú Inicio, clave Run,
    entrada en Aplicaciones instaladas, `Explorer\Serialize` StartupDelayInMSec/WaitForIdleState = 0 para
    que Explorer no retrase el arranque; se marcan como «Creado…» y solo esos se borran al desinstalar).
    GPU: DX12 primero (Vulkan de respaldo; `VITRINA_VULKAN=1` lo fuerza). Primer fotograma ≈ 0,8 s. Abrir el .exe descargado lo instala y lo lanza.
- `ui.rs` modos (`Normal`, `Menu`, `Edit` = galería, `Settings`), entrada, colocación, órdenes IPC.
- `widgets.rs` dibujo de cada widget. Tamaños: pequeño 170, mediano 364x170, grande 364x364.
- `ai.rs` límites de IA (solo lectura, nunca escribe en ficheros de otras apps):
  - Claude: `~/.claude/.credentials.json` (`claudeAiOauth.accessToken`, `expiresAt` ms) →
    `GET api.anthropic.com/api/oauth/usage` con `anthropic-beta: oauth-2025-04-20` (`five_hour` /
    `seven_day`: `utilization` 0–100, `resets_at`). No renueva tokens caducados (rotarían los de Claude
    Code). Si no hay credenciales: la app de escritorio guarda muestras en `plan-usage-history.json`
    (`%LOCALAPPDATA%\Claude-Data\<id>\` en Windows; `~/.config/Claude[...]`, Flatpak `~/.var/app/*claude*`
    o Snap en Linux: `claude_history_files()`) (`samples[].u.fh` / `.sd` en %, `t` ms),
    sin hora de reinicio (se estima: «≤»).
  - Codex: `~/.codex/auth.json` (`tokens.access_token`, `tokens.account_id`) →
    `GET chatgpt.com/backend-api/wham/usage` (`rate_limit.primary_window|secondary_window`:
    `used_percent`, `limit_window_seconds`, `reset_at`). Si falla: último `rate_limits` de
    `~/.codex/sessions/AAAA/MM/DD/rollout-*.jsonl` (`primary/secondary`, `window_minutes`, `resets_at`).
  - Antigravity: `~/.gemini/antigravity/daemon/hub_*.json` (`pid`, `httpPort`, `httpsPort`, `csrfToken`)
    → `POST /exa.language_server_pb.LanguageServerService/RetrieveUserQuotaSummary` (luego
    `GetUserStatus`) con `X-Codeium-Csrf-Token` y `Connect-Protocol-Version: 1`. Solo responde con
    Antigravity abierto; HTTPS con certificado propio (verificador local). Formato sin probar en vivo
    (el usuario no lo tenía abierto): `ag_buckets` busca cualquier `remainingFraction` y clasifica por
    texto (week/7d → semanal). Tests en `ai.rs`.
  - Iconos (`load_icons`): Windows lee los del paquete MSIX instalado (raíz de
    `HKCU\...\AppModel\Repository\Packages\<Claude_|OpenAI.Codex_>*` → `PackageRootFolder\assets`);
    si no, los descarga de claude.ai / openai.com / antigravity.google a `<cache>/iconos/` (14 días).
    El repo es público: no incluir logos en él. Imágenes `IMG_AI + índice*2 + oscuro`.
  - Caché de la última lectura en `<cache>/ia.json` (y la última respuesta de Antigravity sin datos
    personales en `<cache>/antigravity-*.json`). Cada app se relee al arrancar, cada 5 min y, como mucho
    una vez por minuto, cuando cambian sus ficheros (`signature()`); clic en el widget = actualizar ya.
  - Claude en Windows sin Claude Code con sesión: el historial de la app de escritorio solo se escribe
    cuando esa app consulta el uso (a veces horas). El token cifrado de la app de escritorio NO se usa
    (descifrarlo fue bloqueado como acceso no autorizado). `claude auth status` con la sesión caducada
    borra los tokens muertos: no ejecutarlo en máquinas del usuario.
- `data.rs` hilos y tipos comunes: tiempo (Open-Meteo), fotos, carátulas, ficheros de texto.
  `sys_linux.rs` (/proc, hwmon, power_supply, MPRIS) y `sys_win.rs` (GetSystemTimes, GlobalMemoryStatusEx,
  GetSystemPowerStatus, sesiones multimedia GSMTC con WinRT) se eligen con `#[path]` en `main.rs`.
- `hw_win.rs` / `hw_linux.rs` (módulo `hw`): todas las GPU y discos. Ver «Hardware».
- `draw.rs`, `shader.wgsl`, `gpu.rs` (canvas de superficie en Wayland o fuera de pantalla con lectura en
  Windows; DX12/Vulkan en Windows), `text.rs`, `theme.rs` (KDE: kdeglobals; Windows: AppsUseLightTheme),
  `config.rs`, `ipc.rs` (Unix socket / TCP 127.0.0.1 con token en `%LOCALAPPDATA%\Vitrina\control.txt`),
  `util.rs` (rutas por sistema; `VITRINA_HOME` las redirige para pruebas).

## Órdenes de control (`vitrina ctl ...`)
`edit`, `close`, `reload`, `quit`, `refresh`, `add TIPO [pequeno|mediano|grande]` (TIPO: nombre o
`reloj|calendario|tiempo|monitor|baterias|notas|recordatorios|musica|fotos|ia`), `theme auto|claro|oscuro`,
`glass on|off`, y para pruebas: `click X Y [right]`, `drag X0 Y0 X1 Y1`, `scroll X Y DY`, `move X Y`,
`type TEXTO`, `key esc|enter|back`, `menu ID`, `settings ID`, `layer top|bottom`, `shot desk|over FICHERO`
(solo Windows). Coordenadas lógicas.

- `t3.rs` cuentas de **T3 Code** (`~/.t3/caches/*.json`, un fichero por proveedor; `T3CODE_HOME`): se usa
  `usageLimits.windows` (`kind` session/weekly, `usedPercent`, `resetsAt`), `auth.label` (plan) y el nombre
  puesto en `userdata/settings.json`. Nunca se abren `userdata/secrets` ni la base de datos; el correo no se
  guarda ni se muestra (`ai::fingerprint`). `combine()` une por cuenta (workspaceId = organización de Claude
  / `account_id` de Codex) lo que lee `ai.rs` y lo de T3 y se queda con lo más reciente; varias entradas de
  T3 con el mismo inicio de sesión salen una vez; nombres repetidos se numeran. T3 solo refresca mientras
  está abierto: Vitrina mira sus ficheros cada 15 s. Antigravity tiene dos cupos (`groups`): Gemini y «3p».

## Cambios de resolución (0.3.3): `layout.rs`
- `fit_widgets(tamaño lógico)` coloca todo cuando cambian resolución, escala, barra de tareas o monitor
  principal (Sunshine, Escritorio remoto). `config.toml` guarda en `disposiciones` cada tamaño de pantalla que
  el usuario ha ordenado; vuelve exacto. En los demás se calcula desde el más parecido y NO se guarda.
- Los grupos de widgets vecinos se mueven juntos y conservan su distancia al borde. Si no caben, encogen
  (`App::zoom`, hasta 0,4; solo Windows: en Wayland `MIN_ZOOM` es 1) y, si no, se recolocan uno a uno.
- Windows: el DPI se lee del monitor (`monitor_dpi`), nunca con `GetDpiForWindow`: a una ventana *layered* que
  nadie mueve Windows le deja el DPI anterior (por eso quedaban pequeños al volver de Sunshine). Además
  `plat_tick` compara pantalla y DPI cada segundo, porque los avisos pueden llegar antes de tiempo.
- Prueba fuera de pantalla: `scripts/win_test.sh ctl pantalla 1920 1032 96` (ancho, alto, PPP; `0` = la real).
  Cada cambio deja en el registro `pantalla W×H: widgets al N %`.

## Hardware (0.3.2): el monitor enseña lo que tenga cada equipo
- `data::sys_loop` lee cada 2 s y vuelve a buscar GPU y discos cada 30 s. `Sys.gpus` y `Sys.disks` son listas;
  no volver a resumirlas en «la GPU más ocupada». El registro escribe `equipo: GPU: … · discos: …`.
- Windows: D3DKMT (lo que usa el Administrador de tareas), igual para NVIDIA, AMD e Intel. Se descartan los
  adaptadores de software, indirectos y los que repiten dirección PCI (pantallas virtuales). No hay
  temperatura de CPU: Windows no la da sin un controlador de kernel.
- Linux: `/sys/class/drm/card*` con nodo `renderD*`; amdgpu por sysfs, el resto por fdinfo separado por
  tarjeta, NVIDIA por NVML (libloading). Una GPU de portátil dormida no se despierta. Discos: `/proc/mounts`.
- `widgets.rs` `gauges()` + `monitor()`: 2×2, 3×2 o 3×3 en pequeño; una o dos filas en mediano y grande.
- Pruebas: `VITRINA_HW=gpus,discos` simula un equipo (p. ej. `4,3`); los tests de `hw_linux.rs` montan equipos
  Linux inventados y corren también en Windows; `cargo test this_pc -- --nocapture` imprime el de verdad.
  `scripts/check_linux.sh` comprueba desde Windows que la versión de Linux compila (no la ejecuta).

## Memoria (0.3.1): de ~690 a ~195 MB privados en Windows con 4 widgets
- La ventana **desk** de Windows solo mide lo que ocupan los widgets (`desk_rect`; pantalla completa mientras
  se arrastra). `Canvas::origin` desplaza el dibujo; el ratón se encola en coordenadas de pantalla.
- `render` escribe directamente en el DIB; `ImgData.rgba` se vacía al subirla a la GPU.
- `MemoryHints::MemoryUsage`: por defecto wgpu reserva cientos de MB.
- `text.rs` lee cada glifo al dibujarlo (ttf-parser + ab_glyph_rasterizer); fontdue cargaba 85 MB (queda solo
  como referencia en los tests).
- `last_line_with`: los registros de sesión de Codex llegan a 800 MB; no leerlos nunca enteros.
- Suelo: un dispositivo DX12 vacío de NVIDIA ya ocupa ~145 MB (Vulkan ~85, pero carga capas de terceros).

## Liquid Glass (0.3.0)
- Material en `shader.wgsl` `glass()` (kind 7, `Painter::glass`): bisel convexo + Snell (n=1,5), dispersión
  en el borde, desenfoque Vogel sobre mipmaps, tono que comprime el brillo y conserva el color, borde de
  1 pt con luz arriba-izquierda y reflejo abajo-derecha. Valores medidos en fotos de prensa de Apple.
- Refracta el fondo de pantalla (`IMG_WALL`, un texel por píxel lógico): `wallpaper.rs` en Linux (Plasma,
  hyprpaper, swaybg), `wallpaper_scaled` en Windows. Sin fondo legible: desenfoque de KWin + tinte.
- Contenido en blanco: `Theme::glass` + `Painter::mono` (los colores muy oscuros quedan como recorte, `CUT`).
- Paneles (`App::panel`): en Windows difuminan una copia en memoria de la pantalla (`IMG_SCREEN`).
- Pruebas: `VITRINA_WALL=imagen` cambia el fondo en Windows; `ctl shot` en Linux dibuja fuera de pantalla
  (no molesta si hay un juego abierto).
- Comprobado en la BC-250 con la 0.3.3 (29-12-2026): 0,6 % de un núcleo en reposo, 74 MB, GPU por fdinfo,
  temperaturas y disco. `scripts/linux_virtual_test.sh` prueba allí cambios de pantalla, menú y galería en un
  KWin virtual invisible, sin tocar el monitor ni los ajustes del usuario.
- Sin probar en real: Linux con NVIDIA o varias GPU, y AMD/Intel en Windows.

## Cuidado
- Rutas de Windows en Python: usar cadenas raw o el Edit tool (`'\4'` se convirtió en un carácter de control).
- Ficheros .sh con LF (`.gitattributes`).
- La BC-250 la usa el usuario: las pruebas pintan en su escritorio. Volver a `layer bottom` al acabar.
- En el PC no abrir ventanas visibles: usar `scripts/win_test.sh` (fuera de pantalla). Para instalar en él:
  `scripts/install_windows.ps1` desde el panel Terminal.
- Nunca imprimir tokens al depurar `ai.rs`.
