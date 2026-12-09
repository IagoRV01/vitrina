# Vitrina — guía para agentes

Widgets de escritorio estilo macOS (Sonoma) para Linux/Wayland. Usuario objetivo: la BC-250 del
usuario (Bazzite 43, KDE Plasma 6.5 / KWin Wayland, RADV), 1920x1080 escala 1, `ssh pc2`.

## Estructura
- `source/` crate Rust (`vitrina`). Fuentes Inter (OFL) embebidas en `source/fonts/`.
- `scripts/build_bc250.sh` sincroniza `source/` a `~/vitrina-build/src` en la BC-250 y compila en la
  imagen podman `vitrina-builder` (Debian trixie + rustup; `scripts/build/Containerfile`). Deja el
  binario en `./target/vitrina`. Caché de cargo en `~/vitrina-build/{registry,target}`.
- `scripts/install_bc250.sh` instala `./target/vitrina` en la BC-250 con `scripts/user/instalar.sh`
  (`~/.local/bin/vitrina`, lanzador `~/.local/share/applications/vitrina.desktop` «Widgets», icono
  `~/.local/share/icons/hicolor/scalable/apps/vitrina.svg`, autoarranque `~/.config/autostart/vitrina.desktop`
  con `--daemon`). `scripts/user/desinstalar.sh [--todo]` lo quita.
- `scripts/restart_bc250.sh [top]` relanza el binario de `~/vitrina-build` como unidad `vitrina-test`
  (para probar sin instalar; `top` sube la capa sobre las ventanas para las capturas).
- `scripts/shot.sh NOMBRE` captura la pantalla de la BC-250 (spectacle) en `frames/NOMBRE.png`.
- `scripts/fake_mpris.py [seg] [carátula]` reproductor MPRIS falso (sin sonido) para probar Música.

## Módulos (`source/src`)
- `app.rs` Wayland: dos superficies layer-shell a pantalla completa (anclaje en los 4 bordes,
  exclusive zone -1): **desk** (capa Bottom, encima del fondo y debajo de las ventanas, región de
  entrada = rectángulos de los widgets para que el resto del escritorio siga recibiendo clics) y
  **over** (capa Overlay, solo existe en menú/galería/ajustes; teclado Exclusive/OnDemand).
  Desenfoque con `org_kde_kwin_blur` (KWin solo relee la región si se crea un objeto nuevo:
  `apply_blur` libera y recrea). Callbacks de frame: no se vuelve a pintar hasta que KWin muestre el
  anterior, así tapado por ventanas no gasta nada. Si KWin cierra la capa (pantalla apagada) se recrea
  a los 3 s.
- `ui.rs` modos (`Normal`, `Menu`, `Edit` = galería, `Settings` = buscador de ciudad), entrada,
  colocación (imán a bordes de otros widgets + rejilla de 8 px, sin solapes), composición y órdenes IPC.
- `widgets.rs` dibujo de cada widget en unidades lógicas. Tamaños: pequeño 170, mediano 364x170,
  grande 364x364, separación 24, radio 22. `hit()` = acciones de clic.
- `draw.rs` Painter: instancias SDF (rrect con degradado/borde/sombra, arco, segmento, triángulo,
  glifo, imagen, media luna), pila de transformaciones (las vistas previas de la galería son el mismo
  widget escalado) y de recortes.
- `shader.wgsl` un solo pipeline instanciado; alfa premultiplicado; todo en píxeles físicos.
  (WGSL porque es el formato nativo de wgpu; no hay GLSL.)
- `gpu.rs` wgpu 27 sobre Vulkan: atlas R8 de 2048² para glifos, texturas para fotos/carátulas,
  `PresentMode::Mailbox` (FIFO bloquea cuando la superficie está tapada).
- `text.rs` fontdue: Inter (texto) / Inter Display (≥20 px, como SF Pro Display), kerning, ajuste con «…».
- `data.rs` hilos: tiempo (Open-Meteo, cada 15 min, caché en `~/.cache/vitrina/`), sistema
  (/proc, hwmon k10temp/amdgpu; GPU: `gpu_busy_percent` o, si no existe —la BC-250 no lo soporta—,
  tiempo `drm-engine-gfx` de los fdinfo de todos los procesos), baterías (/sys/class/power_supply),
  música (MPRIS por zbus, carátula y color medio), fotos (`XDG_PICTURES_DIR`, si está vacía usa
  `/usr/share/wallpapers`), geocodificación (Open-Meteo, idioma es).
- `config.rs` `~/.config/vitrina/config.toml` (serde, nombres en español) y ficheros de datos.
- `ipc.rs` socket `$XDG_RUNTIME_DIR/vitrina.sock`, instancia única.

## Órdenes de control (`vitrina ctl ...`)
`edit`, `close`, `reload`, `quit`, `add TIPO [pequeno|mediano|grande]`, `theme auto|claro|oscuro`,
`glass on|off`, y para pruebas automáticas sin tocar el ratón real: `click X Y [right]`,
`drag X0 Y0 X1 Y1`, `scroll X Y DY`, `move X Y`, `type TEXTO`, `key esc|enter|back`, `menu ID`,
`settings ID`, `layer top|bottom`. Las coordenadas son lógicas de pantalla.

## Cuidado
- Los ficheros editados con Python en Windows: escribir con `newline='\n'` en los .sh (CRLF rompe bash).
- La BC-250 la usa el usuario: las pruebas pintan en su escritorio. Volver a `layer bottom` al acabar.
- KDE detecta tema claro/oscuro leyendo `[Colors:Window] BackgroundNormal` de `~/.config/kdeglobals`.
