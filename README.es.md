# myjdowngui-rust

[English](README.md) | Español

Cliente de escritorio nativo y enfocado en rendimiento para controlar un **JDownloader 2 remoto** a través de **My.JDownloader**, escrito en Rust con `egui`/`eframe`. La interfaz está disponible en **español e inglés**. El consumo típico de memoria es de unos **150 MB de RAM**.

> Nombre deliberadamente poco comercial para no confundirse con un producto oficial de JDownloader. Proyecto personal, sin relación con JDownloader ni My.JDownloader.

## Rendimiento

- Aplicación nativa en Rust/`egui` con bajo consumo de memoria (unos 150 MB de RAM en uso normal).
- Tabla virtualizada: solo se dibujan las filas visibles, incluso con miles de paquetes y enlaces.
- Carga progresiva y enlaces bajo demanda: primero llegan los resúmenes de paquetes; los enlaces se piden solo para los paquetes expandidos.
- Las llamadas de red nunca bloquean la interfaz: los sondeos corren en tareas de fondo y las acciones se aplican de forma optimista.
- Canal de eventos de larga duración, sondeo adaptativo y caché local por dispositivo.

## Características

- Inicio de sesión con una cuenta de My.JDownloader; la contraseña se guarda en el **llavero del sistema** (con alternativa en fichero `0600` si no hay llavero) y las credenciales se pueden recordar.
- **Selector de dispositivo** en el primer inicio de sesión (o si el recordado ya no existe); después se recuerda el último usado y se abre directamente. Se puede cambiar de máquina desde la cabecera.
- Soporte de **conexión directa** (LAN/WAN, IPv6 preferida) con *fallback* transparente al relay de My.JDownloader; la cabecera/barra de estado indica la ruta activa (`Directo` en verde o `Relay (respaldo)` en ámbar).
- **Descargas** y **LinkGrabber** con tabla virtualizada: paquetes expandibles, enlaces, disponibilidad (en línea/offline/mixto), tamaño, progreso, velocidad, ETA, estado derivado, servidor y fecha. La cantidad de enlaces se muestra entre corchetes a la izquierda de la columna de tamaño, como en JDownloader.
- **Mensajes de estado**: los motivos de espera/error de JDownloader (por ejemplo `Blocked by Cloudflare Site-Protection`, captcha, reintentos) se muestran en la columna Estado en lugar de un estado genérico en cola.
- Búsqueda, ordenación local por columnas (clic en la columna activa vuelve al orden del servidor), selección múltiple (clic, Ctrl+clic, Mayús+clic) y menú contextual completo.
- **Barra de selección siempre visible**: sin selección ofrece seleccionar todo o solo paquetes; al seleccionar muestra las acciones, botones para subir/bajar lo seleccionado y quitar selección (también con Esc). Las filas no seleccionan texto al arrastrar para que clic y doble clic (expandir/contraer paquete) funcionen siempre.
- **Tecla Suprimir**: pide confirmación antes de quitar la selección (con opción de no volver a mostrar, guardada en `config.toml`); Enter confirma y Esc cancela.
- **Click'N'Load sin extensión del navegador**: listener local en `127.0.0.1:9666` que captura paquetes Click'N'Load del navegador y los reenvía al JDownloader remoto; automático con una instancia, selector con varias, instancia predeterminada opcional y petición de foco.
- **Pestaña Configuración** junto a LinkGrabber, replicando la interfaz de ajustes de MyJDownloader: General (carpeta de descarga, reconexión, descargas simultáneas, límite de velocidad, lista de contraseñas de archivo, registros, controles de apagado, Acerca de/Información del sistema), Gestor de cuentas, Autenticación básica, Plugins con sus ajustes, Gestor de extensiones (instalar/habilitar/deshabilitar), configuración de Event Scripter/Extractor de archivos/Planificador y Ajustes avanzados con búsqueda y valores tipados editables.
- **Captura del portapapeles**: botón con estado de check en la cabecera que vigila el portapapeles y añade los enlaces copiados a la instancia actual de JDownloader; el estado se guarda en `config.toml`.
- Acciones: iniciar, detener, pausar/reanudar, habilitar/deshabilitar, forzar descarga, reiniciar, prioridad, renombrar, comprobar estado en línea, ver/copiar URLs de descarga, carpeta y contraseña de descarga, marca de parada, reanudar, separar por servidor, mover a nuevo paquete, ajustes de archivo (extraer ahora, lista de contraseñas de archivo, carpeta de extracción y opciones tras extraer), limpieza selectiva y añadir e iniciar descargas desde LinkGrabber.
- Diálogo para **añadir enlaces** (paquete, carpeta remota, contraseñas, prioridad, inicio automático).
- **Mover a nuevo paquete** desde la barra de selección y el menú contextual para uno o varios paquetes/enlaces; el diálogo pide el nombre del paquete y la ruta de destino, prellenada con el marcador `<jd:packagename>` cuando los paquetes seleccionados usan subcarpetas por nombre de paquete, y Enter confirma.
- **Panel de propiedades del paquete**: al seleccionar un único paquete aparece un panel inferior estilo JDownloader con nombre, ruta de guardado (muestra `/output/<jd:packagename>` cuando la regla de subcarpeta por paquete está activa, con carpetas recientes y puntos de montaje en «Explorar»), comentario, prioridad, contraseña del archivo y auto extracción; los cambios se aplican al pulsar Enter o al salir del campo. El ancho de las etiquetas se calcula con el texto real, así que se ven completas con cualquier zoom y en ambos idiomas. Al abrirse el panel para un paquete cercano al final de la lista, la tabla se desplaza lo justo para mantenerlo visible.
- Sincronización con **canal de eventos** de larga duración + sondeo adaptativo (1 s descargando, 30 s en reposo con eventos vivos) y reintentos con *backoff*. Los errores de una parte (p. ej. la lista de LinkGrabber) se muestran como aviso y no tiran el resto de datos.
- **Caché local** por dispositivo: el último snapshot se muestra al instante al arrancar o cambiar de dispositivo, mientras se refresca en segundo plano.
- **Acciones optimistas**: la UI confirma el clic al instante y reconcilia con el siguiente snapshot.
- Interpolación local de progreso entre snapshots para que las barras avancen de forma continua.
- Tema oscuro y textos en español/inglés (locale del sistema, cambio en caliente).
- **Tamaño de interfaz ajustable** (75%–200%, por defecto 100%) desde el menú, la pantalla de login y el selector de dispositivo; se guarda en `config.toml`. La cabecera y las tablas se adaptan (modo compacto y desplazamiento horizontal) a partir de 125–150%.
- **Scroll con aceleración**: en Wayland/libinput el trackpad ya llega acelerado, y la app añade una ganancia base de 1,6× para sus deltas `Point` y hasta 4,0× cuando el gesto es rápido y continuo. La rueda (`Line`) usa 56 puntos por muesca y acelera hasta 3,2× en secuencias rápidas; los gestos lentos quedan precisos. Ctrl/Cmd+rueda (zoom) no se toca. Diagnóstico opcional: `MYJD_SCROLL_TRACE=1`.
- **Ventana recordada**: tamaño, posición y estado maximizado se restauran al reabrir.

Pendiente / siguiente iteración:

- UI para captchas (`/captcha/get` + `/captcha/solve`), cola de extracción y diálogos de JDownloader.
- Paneles de cuentas y ajustes; editor de configuración avanzada con búsqueda.
- Reordenar arrastrando, elegir columnas y recordar anchos/expansión.
- Notificaciones de escritorio, bandeja del sistema y vigilancia del portapapeles.
- Elegir variantes (calidades de vídeo), contenedores `.dlc`, `crawljob` y carpeta vigilada.
- Eliminar también los ficheros del disco remoto: por seguridad, de momento solo se quita de la lista.
- Firma/actualización automática del AppImage y builds probadas de Windows/macOS.

## Configuración de la conexión directa

Para obtener el mejor rendimiento, evita el relay de My.JDownloader. La app usa automáticamente una conexión directa cuando JDownloader anuncia una dirección alcanzable y, si no, cae al relay. Esto se configura en JDownloader, no en esta app:

1. En JDownloader abre **Ajustes → Ajustes avanzados** y busca `MyJDownloaderSettings`.
2. Configura **Direct Connect Mode**:
   - En la misma red local: `Only allow direct connections from lan`.
   - Fuera de la LAN o mediante VPN: `Allow lan/wan connections with manual port forwarding`. Con una VPN entre tus dispositivos, esto permite que la app conecte directamente por el túnel VPN; **no hace falta abrir puertos en el router**. Es preferible una VPN antes que exponer JDownloader a Internet.
3. **Docker/contenedor**: configura **Custom Device IPs** con la IP alcanzable (IP LAN del host o IP de la VPN), por ejemplo `["192.168.1.10"]`, y asegúrate de que **Manual Local Port** sea `3129` con el puerto `3129` del contenedor mapeado al mismo puerto del host. Si no, JDownloader puede anunciar solo la IP interna del contenedor.
4. Reinicia JDownloader después de cambiar estos ajustes.

El indicador de ruta en la cabecera muestra si está activa la conexión directa (`Directo` verde) o el relay de respaldo (`Relay` ámbar).

## Click'N'Load

La app puede recibir paquetes Click'N'Load directamente, sin la extensión del navegador de My.JDownloader, mientras esté abierta y con sesión iniciada:

- Escucha en local en `127.0.0.1:9666` e implementa los endpoints de detección y de paquetes (`/jdcheck.js`, `/crossdomain.xml`, `/flash/add`, `/flash/addcrypted2`, `/flashgot_add`).
- Con **una sola instancia** de JDownloader el paquete se añade automáticamente.
- Con **varias instancias** se abre un diálogo para elegir a cuál enviarlo; la elección se puede recordar como predeterminada.
- La instancia predeterminada y el puerto local se cambian desde el menú de la app **⋯ → Click'N'Load…**.
- La app pide el foco al capturar un paquete (los compositores Wayland pueden ignorar la petición de foco).
- Desactiva otras extensiones o servidores CNL locales que usen el mismo puerto para evitar conflictos.
- Los paquetes CNL2 cifrados se soportan para los formatos comunes de clave `jk`; los scripts ofuscados no soportados muestran un error claro en lugar de ejecutar JavaScript arbitrario.

## Arquitectura

```text
myjd/               Protocolo My.JDownloader: firma HMAC, AES-128-CBC, sesión/regain,
                    conexión directa, eventos, errores.
jd-core/            Bindings a la API de JDownloader, modelo, estados derivados, caché
                    de snapshots, overlay optimista y runtime concurrente (sin GUI).
myjdowngui-rust/    App eframe/egui, i18n, tema, tabla virtualizada y diálogos.
```

- La UI nunca bloquea en red: envía `Command` por canal al worker de `jd-core`, que publica `Arc<CoreState>` inmutables. Los sondeos se ejecutan en tareas de fondo con una generación por dispositivo y un clon del cliente (sesión, `rid` y ruta directa compartidos); un hilo aparte mantiene el canal de eventos con su propia sesión.
- Los paquetes se piden sin sus enlaces; al expandir un paquete se piden sus enlaces con `packageUUIDs` y se refrescan en los sondeos siguientes. La caché guarda tanto resúmenes como los enlaces ya cargados.
- `jd-core` funciona sin GUI; los tests de integración y cualquier futuro CLI lo usan directamente.
- El estado del dispositivo se normaliza en `Package`/`Link`; el estado visible se deriva de flags, cola de extracción y controlador, no de frases localizadas, mientras que el mensaje de estado libre de JDownloader se muestra cuando explica una espera o un error.

La capa de protocolo (`crates/myjd/src/lib.rs`) y los bindings de API (`crates/jd-core/src/api.rs`) están adaptados de [jdtui](https://github.com/rylos/jdtui) (MIT, Copyright © 2026 RyLoS); véase [`THIRD_PARTY.md`](THIRD_PARTY.md).

## Desarrollo

Requisitos: Rust estable con edición 2024 y las dependencias de compilación habituales de `winit`/`wgpu` en Linux.

```bash
cargo run -p myjdowngui-rust          # abre la app
cargo test --workspace                # tests unitarios
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

### Tests contra un JDownloader real

Los tests marcados `#[ignore]` leen las credenciales de `MYJD_EMAIL`/`MYJD_PASSWORD` o del fichero `~/.config/myjdowngui-rust/test-credentials.toml` (o la ruta en `MYJD_TEST_CREDENTIALS`):

```toml
email = "tu-correo@ejemplo.com"
password = "…"
# opcionales
device = "nombre-o-id-del-dispositivo"
direct = "http://192.168.1.30:3129"
```

```bash
cargo test -p myjd -- --ignored --nocapture
cargo test -p jd-core --test live -- --ignored --nocapture

# Diagnóstico de un dispositivo: direcciones directas, pings y tiempos por endpoint
MYJD_TEST_DEVICE=my-jdownloader cargo test -p jd-core --test live live_diagnose_device -- --ignored --nocapture

# Cambio de máquina con prioridad (la primera debe ser lenta para que la prueba tenga sentido)
MYJD_SWITCH_FROM=my-jdownloader MYJD_SWITCH_TO=my-other-jdownloader \
  cargo test -p jd-core --test live live_switch_takes_priority -- --ignored --nocapture

# Pruebas de escritura (solo LinkGrabber, paquete temporal; nunca inicia descargas)
MYJD_LIVE_WRITE=1 cargo test -p jd-core --test live -- --ignored --nocapture
```

Ningún test imprime la contraseña. Los tests de escritura crean un paquete `myjdowngui-rust-live-*` en el LinkGrabber y lo eliminan; si tu JDownloader filtra o elimina automáticamente los enlaces añadidos por API (reglas de *packagizer* o filtros), el test lo detecta y se omite en lugar de fallar.

## AppImage

```bash
./scripts/build-appimage.sh
# -> dist/myjdowngui-rust-<version>-<arch>.AppImage
```

El script compila siempre el binario release con `--locked`, descarga `linuxdeploy` y `appimagetool` en `target/appimage-tools`, monta el AppDir y genera el AppImage. En CI se construye sobre Ubuntu 22.04 para conservar una glibc antigua compatible con más distribuciones. El backend gráfico es `wgpu` (Vulkan/GL); en máquinas sin GPU funciona con `llvmpipe` (más lento).

Integración de escritorio: el `app_id` de la ventana (Wayland/HW) y `StartupWMClass` usan el mismo ID `io.github.alarez.myjdownguirust` que el `.desktop`, para que GNOME/docks asocien el icono con la ventana. Debe existir una sola entrada `.desktop`; las herramientas externas de integración de AppImage generan nombres versionados que rompen esa asociación.

Cumplimiento AppImage:

- ID `io.github.alarez.myjdownguirust` para `.desktop`, icono y metadatos AppStream.
- `AppRun` como script ejecutable, `.DirIcon`, icono raíz PNG 512×512 e iconos hicolor en 16/32/64/128/256/512 más SVG escalable.
- `usr/share/metainfo/io.github.alarez.myjdownguirust.metainfo.xml` validado con `appstreamcli validate --no-net`; `appimagetool` se ejecuta sin `--no-appstream`.
- `LICENSE` y `THIRD_PARTY.md` incluidos en `usr/share/doc/myjdowngui-rust/`.
- El script valida el `.desktop` con `desktop-file-validate` y el metainfo con `appstreamcli` antes de empaquetar (requiere los paquetes `desktop-file-utils` y `appstream`).

## Configuración y datos

La app crea su configuración automáticamente; en uso normal no hace falta editar ficheros. Las opciones de interfaz (idioma, zoom, recordar credenciales, confirmación al eliminar, captura del portapapeles, puerto/instancia predeterminada de Click'N'Load, etc.) están disponibles desde la app, y la conexión directa se configura en los Ajustes avanzados de JDownloader como se explica arriba.

- `~/.config/myjdowngui-rust/config.toml` — configuración de la app, permisos `0600`.
- `~/.cache/myjdowngui-rust/devices/<id>.snap.zst` — último snapshot conocido por dispositivo, permisos `0600`.
- Contraseña: llavero del sistema (Secret Service en Linux vía `keyring`, servicio `myjdowngui-rust`); solo si falla se guarda en `config.toml` como alternativa.

## Skills de Rust

El proyecto incluye localmente las skills de [BeautifulRust](https://github.com/morganlinton/BeautifulRust) en `.opencode/skills/` (`rust-best-practices`, `rust-review`, `rust-port`), instaladas solo para este proyecto. El informe de la revisión está en [`docs/rust-review.md`](docs/rust-review.md).

## Licencia

MIT. Véase [`LICENSE`](LICENSE) y [`THIRD_PARTY.md`](THIRD_PARTY.md).
