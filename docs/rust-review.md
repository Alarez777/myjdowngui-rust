# Rust review: myjdowngui-rust (cambios de sesión)

Alcance revisado: `crates/myjd/src/lib.rs`, `crates/jd-core/src/{api,runtime,state,cache,config,model}.rs`, `crates/myjdowngui-rust/src/{app,table,format,i18n,theme}.rs` y los tests de integración. Se asume **aplicación** (workspace con `lib.rs` internas, no publicadas), edición 2024, Rust 1.100. Es la revisión de los cambios de esta sesión: cliente clonable con sesión/ruta directa compartidas, sondeos por generación, carga perezosa de enlaces, selector de dispositivo, normalización de correo y mensajes de error.

Herramientas ejecutadas: `cargo fmt --check` (limpio), `cargo clippy --workspace --all-targets -- -D warnings` (limpio), `cargo test --workspace` (26 unitarios, 0 fallos) y `cargo clippy --workspace --all-targets --all-features -- -W clippy::pedantic` (solo avisos mecánicos de documentación, casts y `#[ignore]` sin motivo). Tests reales de solo lectura contra `casaCampo-7840hs` y `loma-minipc-ryzen`: snapshot progresivo, carga de enlaces al expandir, selector inicial y cambio de máquina con prioridad.

**Veredicto:** la base concurrente es sólida y los dos riesgos reales detectados durante la revisión ya están corregidos (watchdog + `poll_id` para no colgar el worker, y serialización de reconexiones para que dos clones no roten el token a la vez). Quedan sobre todo costes de copia del snapshot y clasificación de errores por texto.

## Must fix

Ninguno pendiente. Corregidos durante la revisión:

- **Worker bloqueado si una tarea de sondeo muere sin enviar `Finished`** (`jd-core/src/runtime.rs:243`, `:687`): ahora `run` espera con `recv_timeout(POLL_WATCHDOG)` (90 s) y cada sondeo lleva un `poll_id` propio; los mensajes de un sondeo abandonado se ignoran aunque lleguen tarde.
- **Reconexión concurrente entre clones** (`myjd/src/lib.rs:193`, `:202`): `reconnect_if_stale` serializa la reconexión y solo reconecta si el token sigue siendo el que falló; `JdApi::call/call_long/list_devices` guardan el token previo y lo usan.

## Should fix

### 1. Copia completa del snapshot en cada parte (`jd-core/src/runtime.rs:812`, `:835`)

**Regla:** eficiencia en tipos compartidos (`Arc::make_mut` documenta que clona si hay más de una referencia; Microsoft M-PERF / Effective Rust).

**Problema:** `apply_packages` y `apply_links` llaman a `Arc::make_mut(&mut self.state.snapshot)` mientras la UI conserva el `Arc` publicado anterior. Cada parte del sondeo (estado, paquetes, enlaces) puede clonar todos los paquetes y enlaces ya cargados; con listas grandes y varios paquetes expandidos se vuelve un coste O(n) por parte.

**Fix:** mantener un `Snapshot` de trabajo mutable en el worker y publicar una única `Arc` por ciclo, o separar paquetes/enlaces en colecciones `Arc` por paquete para que `make_mut` solo copie el paquete modificado:

```rust
// idea: publicar al final del ciclo o compartir Vec<Link> por paquete
pkg.links = Arc::new(fresh_links);
```

### 2. Errores clasificados por subcadenas en la UI (`myjdowngui-rust/src/app.rs:1186`)

**Regla:** errores que los llamadores puedan usar (`C-GOOD-ERR`; Effective Rust: errores tipados, no cadenas).

**Problema:** `friendly_error` decide el mensaje buscando `"EMAIL_INVALID"`, `"TIMEOUT"`, etc. en el texto. Un cambio de redacción del servidor o un mensaje de error de otro origen que contenga una palabra clave produce un mensaje equivocado (p. ej. “No se pudo contactar…” cuando en realidad falló otra cosa).

**Fix:** exponer en `jd-core`/`myjd` una clasificación (`enum ErrorKind { Auth, EmailInvalid, Offline, Timeout, Other }`) junto al texto, y traducir por variante. El texto crudo seguiría disponible como detalle.

### 3. El listener de eventos antiguo tarda en terminar (`jd-core/src/runtime.rs:1102`, `:1123`, `:1160`)

**Regla:** recursos y concurrencia (no dejar hilos vivos más de lo necesario; Microsoft M-CONCURRENCY / Effective Rust).

**Problema:** al cambiar de dispositivo, el listener anterior no puede despertarse durante `thread::sleep(backoff)` y, si está dentro de `listen_events`, espera hasta 25 s. La generación evita que sus eventos afecten al estado nuevo, así que no es un bug de datos, pero acumula hilos y sesiones temporalmente si se cambia varias veces.

**Fix:** sustituir el `sleep` por `recv_timeout` sobre un canal de cancelación y cerrar la sesión del listener al salir; opcionalmente pasar un `AtomicU64` + condvar para despertar antes.

### 4. `accepted` usa “hay dispositivos” como sinónimo de “autenticación aceptada” (`myjdowngui-rust/src/app.rs:189`)

**Regla:** hacer invariantes explícitas (modelar con tipos; Effective Rust: estados imposibles).

**Problema:** `persist_login_success` se decide con `!devices.is_empty() && connection != AuthFailed && connection != Disconnected`. Hoy funciona, pero si se añade un estado en el que la cuenta aún no está autenticada y ya hay dispositivos en el estado, se guardarían credenciales sin éxito.

**Fix:** añadir un booleano explícito al estado (`authenticated: bool`) o una variante/estado `Session` que solo exista tras `/my/connect` y `listdevices`.

## Consider

- **`from_cache` se limpia con la primera lista que llega** (`jd-core/src/runtime.rs:825`): si LinkGrabber llega antes que Descargas, el aviso de caché desaparece aunque Descargas siga mostrando datos antiguos. Considerar frescura por pestaña.
- **Búsqueda de enlaces solo sobre paquetes expandidos** (`jd-core/src/model.rs`): al no cargar todos los enlaces, el filtro no encuentra nombres de enlaces de paquetes colapsados. Es una consecuencia deliberada de la carga perezosa; documentarlo en la UI o añadir búsqueda bajo demanda.
- **`#[ignore]` sin motivo** en tests live (`crates/jd-core/tests/live.rs:89`, etc.): usar `#[ignore = "requiere cuenta real"]`.
- **Funciones de UI largas** (`app.rs:289`, `:510`, `:1008`): extraer subvistas por diálogo/sección.
- **Locks con `expect` en métodos públicos** (`myjd/src/lib.rs:185`, `:295`): son envenenamientos de lock imposibles de recuperar con seguridad, pero faltan `# Panics` en rustdoc.
- **Sin `[workspace.lints]`**: añadir `lints/lints.toml` y `lints/clippy.toml` de BeautifulRust habría detectado automáticamente `ignore_without_reason`, `cast_possible_truncation`/`cast_possible_wrap`, `missing_errors_doc` e `items_after_statements`.
- **`cargo clippy -- -W clippy::pedantic`**: avisos mecánicos de `doc_markdown`, `must_use_candidate`, casts y longitud de funciones; no se han tocado para no mezclar ruido con el cambio funcional.

## What's already good

- **Separación de generación y `poll_id`**: cambiar de dispositivo invalida los resultados del sondeo anterior sin esperar a su timeout, y el watchdog impide que un fallo de la tarea bloquee el worker.
- **Estado de sesión compartido entre clones** con `rid` atómico, ruta directa compartida y `reconnect_if_stale`, necesario para sondeos concurrentes con acciones de UI.
- **Carga perezosa de enlaces** con `packageUUIDs` y refresco de paquetes expandidos: `loma-minipc-ryzen` pasa de fallar por timeout a cargar 268 paquetes y enlaces bajo demanda.
- **Credenciales solo tras autenticación correcta**, correo normalizado y migración de la configuración antigua con espacio; tests unitarios de normalización/validación y tests live de solo lectura para diagnóstico, prioridad de cambio y selector inicial.
