//! Tiny, dependency-free bilingual string table (Spanish / English).
//! Every user-facing string goes through `tr(lang, key)` so both languages
//! stay in sync; the tests check that.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Es,
    En,
}

impl Lang {
    pub fn from_code(code: &str) -> Option<Self> {
        let primary = code.split(['-', '_', '.']).next().unwrap_or("").to_ascii_lowercase();
        match primary.as_str() {
            "es" => Some(Lang::Es),
            "en" => Some(Lang::En),
            _ => None,
        }
    }

    pub fn detect(configured: Option<&str>) -> Self {
        if let Some(lang) = configured.and_then(Self::from_code) {
            return lang;
        }
        for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(value) = std::env::var(var)
                && let Some(lang) = Self::from_code(&value)
            {
                return lang;
            }
        }
        Lang::En
    }

    pub fn code(self) -> &'static str {
        match self {
            Lang::Es => "es",
            Lang::En => "en",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Lang::Es => "Español",
            Lang::En => "English",
        }
    }
}

/// (key, español, english)
const STRINGS: &[(&str, &str, &str)] = &[
    ("login.title", "Conéctate a My.JDownloader", "Sign in to My.JDownloader"),
    (
        "login.subtitle",
        "Controla tu JDownloader remoto como si estuviera en tu equipo.",
        "Control your remote JDownloader as if it were running on your machine.",
    ),
    ("login.email", "Correo electrónico", "Email"),
    ("login.password", "Contraseña", "Password"),
    ("login.remember", "Recordar credenciales", "Remember credentials"),
    (
        "login.invalid_email",
        "El correo electrónico no parece válido. Ejemplo: nombre@dominio.com",
        "That email address does not look valid. Example: name@domain.com",
    ),
    ("login.invalid_password", "Escribe la contraseña.", "Enter your password."),
    ("login.connect", "Conectar", "Connect"),
    ("login.connecting", "Conectando…", "Connecting…"),
    ("login.language", "Idioma", "Language"),
    (
        "login.note",
        "La contraseña se guarda en el llavero del sistema cuando está disponible.",
        "Your password is stored in the system keyring when available.",
    ),
    (
        "error.email_invalid",
        "My.JDownloader no reconoce ese correo electrónico. Revisa que esté escrito correctamente.",
        "My.JDownloader does not recognise that email address. Check that it is spelled correctly.",
    ),
    ("error.auth_failed", "La contraseña no es correcta.", "The password is not correct."),
    (
        "error.device_offline",
        "Ese JDownloader está desconectado de My.JDownloader.",
        "That JDownloader is offline on My.JDownloader.",
    ),
    (
        "error.network",
        "No se pudo contactar con My.JDownloader. Revisa tu conexión e inténtalo de nuevo.",
        "Could not reach My.JDownloader. Check your connection and try again.",
    ),
    (
        "error.no_device",
        "No hay ningún JDownloader conectado a esta cuenta.",
        "No JDownloader is connected to this account.",
    ),
    ("error.not_connected", "JDownloader no está conectado.", "JDownloader is not connected."),
    ("conn.disconnected", "Desconectado", "Disconnected"),
    ("conn.connecting", "Conectando…", "Connecting…"),
    ("conn.choosing_device", "Elige un dispositivo", "Choose a device"),
    ("conn.connected", "Conectado", "Connected"),
    ("conn.auth_failed", "Error de autenticación", "Authentication failed"),
    ("conn.offline", "Sin conexión", "Offline"),
    ("header.start", "Iniciar", "Start"),
    ("header.stop", "Detener", "Stop"),
    ("header.pause", "Pausar", "Pause"),
    ("header.resume", "Reanudar", "Resume"),
    ("header.refresh", "Actualizar", "Refresh"),
    ("header.add", "Añadir enlaces", "Add links"),
    ("header.menu", "Menú", "Menu"),
    ("header.disconnect", "Desconectar", "Disconnect"),
    ("header.language", "Idioma", "Language"),
    ("ui.zoom", "Tamaño de la interfaz", "Interface size"),
    ("header.device", "Dispositivo", "Device"),
    ("header.search", "Buscar…", "Search…"),
    ("header.clear_search", "Limpiar búsqueda", "Clear search"),
    ("badge.direct", "Directo", "Direct"),
    ("badge.relay", "Relay (respaldo)", "Relay (fallback)"),
    (
        "badge.direct_tip",
        "Conexión directa con JDownloader; las llamadas no pasan por el servidor de My.JDownloader.",
        "Direct connection to JDownloader; calls do not go through the My.JDownloader server.",
    ),
    (
        "badge.relay_tip",
        "No hay una dirección directa alcanzable; las llamadas usan el relay de My.JDownloader como respaldo.",
        "No reachable direct address was found; calls use the My.JDownloader relay as a fallback.",
    ),
    ("badge.cached", "Caché", "Cached"),
    ("badge.events", "En vivo", "Live"),
    ("badge.polling", "Sondeo", "Polling"),
    ("badge.pending", "Enviando…", "Sending…"),
    ("badge.updating", "Actualizando…", "Updating…"),
    ("summary.idle", "En reposo", "Idle"),
    ("summary.running", "Descargando", "Downloading"),
    ("summary.paused", "En pausa", "Paused"),
    ("summary.speed", "Velocidad total", "Total speed"),
    ("summary.loaded", "Cargado", "Loaded"),
    ("summary.packages", "paquetes", "packages"),
    ("summary.links", "enlaces", "links"),
    ("summary.updated", "Actualizado", "Updated"),
    ("summary.no_data", "sin datos", "no data"),
    ("tabs.downloads", "Descargas", "Downloads"),
    ("tabs.grabber", "LinkGrabber", "LinkGrabber"),
    ("tabs.settings", "Configuración", "Settings"),
    (
        "banner.offline",
        "Sin conexión con JDownloader. Mostrando los últimos datos disponibles; reintentando…",
        "JDownloader is unreachable. Showing the last known data; retrying…",
    ),
    (
        "banner.cached",
        "Mostrando datos en caché; sincronizando con JDownloader…",
        "Showing cached data; syncing with JDownloader…",
    ),
    ("banner.syncing", "Sincronizando…", "Syncing…"),
    (
        "banner.partial",
        "Algunos datos no se pudieron actualizar; se reintentará automáticamente.",
        "Some data could not be refreshed; it will be retried automatically.",
    ),
    ("banner.dismiss", "Cerrar", "Dismiss"),
    ("col.name", "Nombre", "Name"),
    ("col.host", "Servidor", "Host"),
    ("col.availability", "Disponible", "Available"),
    ("avail.online", "En línea", "Online"),
    ("avail.offline", "Offline", "Offline"),
    ("avail.unavailable", "No disponible", "Unavailable"),
    ("avail.short_online", "en línea", "online"),
    ("col.size", "Tamaño", "Size"),
    ("col.progress", "Progreso", "Progress"),
    ("col.speed", "Velocidad", "Speed"),
    ("col.eta", "Restante", "ETA"),
    ("col.status", "Estado", "Status"),
    ("col.added", "Añadido", "Added"),
    ("no.downloads", "No hay descargas.", "No downloads."),
    ("no.grabber", "El LinkGrabber está vacío.", "The LinkGrabber is empty."),
    ("no.results", "Ningún resultado coincide con la búsqueda.", "No results match the search."),
    ("no.loading", "Cargando…", "Loading…"),
    ("table.loading_links", "Cargando enlaces…", "Loading links…"),
    ("chooser.title", "Elige qué JDownloader abrir", "Choose which JDownloader to open"),
    (
        "chooser.subtitle",
        "Esta cuenta tiene varios dispositivos. Se recordará el que elijas.",
        "This account has several devices. The one you choose will be remembered.",
    ),
    ("chooser.open", "Abrir", "Open"),
    (
        "chooser.hint",
        "La próxima vez se abrirá directamente este dispositivo. Podrás cambiar de máquina desde la cabecera.",
        "Next time this device will open directly. You can switch machines from the header.",
    ),
    ("chooser.disconnect", "Desconectar", "Sign out"),
    ("selection.label", "Selección", "Selection"),
    ("selection.clear", "Quitar selección", "Clear selection"),
    ("selection.none", "Sin selección", "No selection"),
    ("selection.select_all", "Seleccionar todo", "Select all"),
    ("selection.select_packages", "Seleccionar paquetes", "Select packages"),
    ("selection.esc_hint", "Esc: quitar selección", "Esc: clear selection"),
    ("action.move_up", "Subir", "Move up"),
    ("action.move_down", "Bajar", "Move down"),
    (
        "action.move_disabled",
        "Solo en orden del servidor y con una selección contigua del mismo tipo.",
        "Only in server order and with a contiguous selection of the same kind.",
    ),
    ("action.expand", "Expandir", "Expand"),
    ("action.collapse", "Contraer", "Collapse"),
    ("action.enable", "Habilitar", "Enable"),
    ("action.disable", "Deshabilitar", "Disable"),
    ("action.force", "Forzar descarga", "Force download"),
    ("action.reset", "Reiniciar", "Reset"),
    ("action.rename", "Renombrar…", "Rename…"),
    ("action.remove", "Quitar de la lista", "Remove from list"),
    ("action.move_to_downloads", "Añadir e Iniciar Descargas", "Add and Start Downloads"),
    ("action.priority", "Prioridad", "Priority"),
    ("priority.highest", "Máxima", "Highest"),
    ("priority.high", "Alta", "High"),
    ("priority.default", "Normal", "Default"),
    ("priority.low", "Baja", "Low"),
    ("priority.lowest", "Mínima", "Lowest"),
    ("state.disabled", "Deshabilitado", "Disabled"),
    ("state.offline", "Offline", "Offline"),
    ("state.finished", "Completado", "Finished"),
    ("state.extracting", "Extrayendo", "Extracting"),
    ("state.extracted", "Extraído", "Extracted"),
    ("state.extraction_failed", "Error al extraer", "Extraction failed"),
    ("state.extract_queued", "Extracción en cola", "Extraction queued"),
    ("state.downloading", "Descargando", "Downloading"),
    ("state.skipped", "Omitido", "Skipped"),
    ("state.waiting", "Esperando", "Waiting"),
    ("state.queued", "En cola", "Queued"),
    ("dialog.add.title", "Añadir enlaces", "Add links"),
    ("dialog.add.links", "Enlaces (uno por línea o separados por espacios)", "Links (one per line or space-separated)"),
    ("dialog.add.links_hint", "Pega aquí una o varias URL…", "Paste one or more URLs here…"),
    ("dialog.add.package", "Nombre del paquete", "Package name"),
    ("dialog.add.optional", "opcional", "optional"),
    (
        "dialog.add.destination",
        "Carpeta de destino (en el equipo de JDownloader)",
        "Destination folder (on the JDownloader machine)",
    ),
    (
        "dialog.add.destination_hint",
        "Vacío = carpeta por defecto de JDownloader",
        "Empty = JDownloader's default folder",
    ),
    ("dialog.add.extract_password", "Contraseña de extracción", "Extraction password"),
    ("dialog.add.download_password", "Contraseña de descarga", "Download password"),
    ("dialog.add.priority", "Prioridad", "Priority"),
    ("dialog.add.autostart", "Iniciar descarga automáticamente", "Start downloading automatically"),
    ("dialog.add.submit", "Añadir", "Add"),
    ("dialog.add.cancel", "Cancelar", "Cancel"),
    ("dialog.add.links_required", "Escribe al menos un enlace.", "Enter at least one link."),
    ("dialog.rename.title", "Renombrar", "Rename"),
    ("dialog.rename.name", "Nuevo nombre", "New name"),
    ("dialog.rename.save", "Guardar", "Save"),
    ("dialog.rename.cancel", "Cancelar", "Cancel"),
    ("dialog.rename.empty", "El nombre no puede estar vacío.", "The name cannot be empty."),
    ("menu.settings", "Ajustes", "Settings"),
    ("menu.archive_settings", "Ajustes de archivo", "Archive settings"),
    ("menu.more", "Más", "More"),
    ("menu.cleanup", "Limpiar", "Cleanup"),
    ("action.check_online", "Comprobar estado en línea", "Check online status"),
    ("action.show_urls", "Mostrar URLs de descarga", "Show download URLs"),
    ("action.set_download_path", "Establecer carpeta de descarga…", "Set download path…"),
    ("action.set_download_password", "Establecer contraseña de descarga…", "Set download password…"),
    ("action.stop_mark", "Establecer marca de parada", "Set stop mark"),
    ("action.remove_stop_mark", "Quitar marca de parada", "Remove stop mark"),
    (
        "action.stop_mark_tip",
        "Expande el paquete para marcar su primer enlace.",
        "Expand the package to mark its first link.",
    ),
    ("action.extract_now", "Extraer ahora", "Extract now"),
    ("action.archive_validation", "Validación de archivo", "Archive validation"),
    (
        "action.archive_validation_unavailable",
        "No disponible en la API de My.JDownloader.",
        "Not available through the My.JDownloader API.",
    ),
    ("action.add_archive_password", "Añadir a la lista de contraseñas de archivo…", "Add to archive password list…"),
    ("action.set_extraction_folder", "Establecer carpeta de extracción…", "Set extraction folder…"),
    ("action.extract_after_download", "Extraer después de descargar", "Extract after download"),
    (
        "action.remove_archives_after_extraction",
        "Eliminar archivos comprimidos tras extraer",
        "Remove archives after extraction",
    ),
    ("action.remove_links_after_extraction", "Eliminar enlaces tras extraer", "Remove links after extraction"),
    ("action.resume", "Reanudar", "Resume"),
    ("action.move_to_new_package", "Mover a nuevo paquete…", "Move to new package…"),
    ("action.split_by_hoster", "Separar por servidor", "Split by hoster"),
    ("cleanup.disabled", "Seleccionados y desactivados", "Selected and disabled"),
    ("cleanup.failed", "Seleccionados y fallidos", "Selected and failed"),
    ("cleanup.finished", "Seleccionados y completados", "Selected and finished"),
    ("cleanup.dupe", "Seleccionados y duplicados", "Selected and duplicated"),
    ("cleanup.incomplete", "Seleccionados e incompletos", "Selected and incomplete"),
    ("dialog.path.title", "Carpeta de descarga", "Download path"),
    (
        "dialog.path.label",
        "Carpeta de destino (en el equipo de JDownloader)",
        "Destination folder (on the JDownloader machine)",
    ),
    ("dialog.path.hint", "Ruta absoluta en el equipo remoto", "Absolute path on the remote machine"),
    ("dialog.path.empty", "La ruta no puede estar vacía.", "The path cannot be empty."),
    ("dialog.download_password.title", "Contraseña de descarga", "Download password"),
    ("dialog.download_password.label", "Contraseña (vacío para quitarla)", "Password (empty to clear it)"),
    ("dialog.password.hint", "Contraseña", "Password"),
    ("dialog.password.empty", "Escribe una contraseña.", "Enter a password."),
    ("dialog.archive_password.title", "Añadir contraseña de archivo", "Add archive password"),
    ("dialog.archive_password.label", "Contraseña del archivo", "Archive password"),
    ("dialog.extract_folder.title", "Carpeta de extracción", "Extraction folder"),
    (
        "dialog.extract_folder.label",
        "Carpeta de extracción (en el equipo de JDownloader)",
        "Extraction folder (on the JDownloader machine)",
    ),
    ("dialog.move_package.title", "Mover a nuevo paquete", "Move to new package"),
    ("dialog.move_package.name", "Nombre del paquete", "Package name"),
    ("dialog.move_package.directory", "Ruta de destino", "Destination path"),
    (
        "dialog.move_package.directory_hint",
        "Vacío = conservar carpeta actual; <jd:packagename> usa el nombre del paquete",
        "Empty = keep current folder; <jd:packagename> uses the package name",
    ),
    ("dialog.move_package.empty", "El nombre no puede estar vacío.", "The name cannot be empty."),
    ("dialog.urls.title", "URLs de descarga", "Download URLs"),
    ("dialog.urls.empty", "No hay URLs para la selección.", "No URLs for the selection."),
    ("dialog.urls.copy", "Copiar todo", "Copy all"),
    ("dialog.urls.copied", "Copiado", "Copied"),
    ("props.title", "Propiedades del Paquete", "Package Properties"),
    ("props.close", "Cerrar (quita la selección)", "Close (clears selection)"),
    ("props.name", "Nombre del Paquete:", "Package name:"),
    ("props.save_to", "Guardar en:", "Save to:"),
    ("props.explore", "Explorar", "Browse"),
    ("props.recent_folders", "Carpetas recientes", "Recent folders"),
    ("props.mounts", "Puntos de montaje", "Mount points"),
    ("props.loading_folders", "Cargando carpetas…", "Loading folders…"),
    ("props.no_folders", "No hay carpetas recientes ni puntos de montaje.", "No recent folders or mount points."),
    ("props.comment", "Comentario:", "Comment:"),
    ("props.comment_hint", "Escribe un comentario o déjalo vacío…", "Enter a comment or leave it empty…"),
    ("props.archive_password", "Contraseña del Archivo:", "Archive password:"),
    ("props.archive_password_hint", "Contraseña de extracción", "Extraction password"),
    ("props.auto_extract", "Auto Extracción Habilitada", "Auto extraction enabled"),
    ("props.loading_archive", "Cargando ajustes de archivo…", "Loading archive settings…"),
    (
        "props.no_archive",
        "No se detectaron archivos comprimidos en este paquete.",
        "No archives detected in this package.",
    ),
    ("dialog.confirm_remove.title", "¿Estás seguro?", "Are you sure?"),
    (
        "dialog.confirm_remove.message",
        "Se quitarán de la lista los elementos seleccionados.",
        "The selected items will be removed from the list.",
    ),
    ("dialog.confirm_remove.count", "Elementos seleccionados", "Selected items"),
    (
        "dialog.confirm_remove.note",
        "Los archivos ya descargados no se borrarán del disco.",
        "Already downloaded files will not be deleted from disk.",
    ),
    ("dialog.confirm_remove.confirm", "Quitar", "Remove"),
    ("dialog.confirm_remove.cancel", "Cancelar", "Cancel"),
    ("dialog.confirm_remove.dont_show", "No volver a mostrar esta ventana", "Don't show this window again"),
    ("menu.cnl", "Click'N'Load…", "Click'N'Load…"),
    ("cnl.badge", "CNL", "CNL"),
    ("cnl.listening", "Click'N'Load escuchando en", "Click'N'Load listening on"),
    ("cnl.disabled", "Click'N'Load desactivado", "Click'N'Load disabled"),
    ("dialog.cnl.settings.title", "Click'N'Load", "Click'N'Load"),
    ("dialog.cnl.enable", "Activar servidor Click'N'Load local", "Enable local Click'N'Load server"),
    ("dialog.cnl.port", "Puerto local", "Local port"),
    ("dialog.cnl.port_hint", "9666", "9666"),
    ("dialog.cnl.port_invalid", "Puerto inválido (1024–65535).", "Invalid port (1024–65535)."),
    ("dialog.cnl.default", "Instancia predeterminada", "Default instance"),
    ("dialog.cnl.auto", "Automático (solo si hay una)", "Automatic (if only one)"),
    ("dialog.cnl.status", "Estado", "Status"),
    ("dialog.cnl.running", "Escuchando en 127.0.0.1", "Listening on 127.0.0.1"),
    ("dialog.cnl.stopped", "Desactivado", "Disabled"),
    ("dialog.cnl.error", "Error al iniciar el servidor", "Could not start server"),
    (
        "dialog.cnl.note",
        "Desactiva otras extensiones o servidores CNL que usen el mismo puerto.",
        "Disable other CNL extensions or servers using the same port.",
    ),
    ("dialog.cnl.choose.title", "Click'N'Load recibido", "Click'N'Load received"),
    (
        "dialog.cnl.choose.message",
        "¿A qué JDownloader quieres añadir este paquete?",
        "Which JDownloader should receive this package?",
    ),
    ("dialog.cnl.choose.package", "Paquete", "Package"),
    ("dialog.cnl.choose.links", "Enlaces", "Links"),
    ("dialog.cnl.choose.remember", "Recordar como instancia predeterminada", "Remember as default instance"),
    ("dialog.cnl.choose.cancel", "Cancelar", "Cancel"),
    ("clip.button", "Portapapeles", "Clipboard"),
    (
        "clip.off_tip",
        "Capturar enlaces copiados al portapapeles y añadirlos a la instancia actual.",
        "Capture links copied to the clipboard and add them to the current instance.",
    ),
    (
        "clip.on_tip",
        "Capturando portapapeles para la instancia actual. Pulsa para detener.",
        "Capturing clipboard for the current instance. Click to stop.",
    ),
    ("clip.error", "No se pudo acceder al portapapeles", "Could not access the clipboard"),
    ("settings.general", "General", "General"),
    ("settings.accounts", "Gestor de cuentas", "Account Manager"),
    ("settings.basic_auth", "Autenticación básica", "Basic Auth"),
    ("settings.plugins", "Plugins", "Plugins"),
    ("settings.extensions_manager", "Gestor de extensiones", "Extension Manager"),
    ("settings.extensions_group", "EXTENSIONES", "EXTENSIONS"),
    ("settings.eventscripter", "Event Scripter", "Event Scripter"),
    ("settings.extractor", "Extractor de archivos", "Archive Extractor"),
    ("settings.scheduler", "Planificador", "Scheduler"),
    ("settings.misc_group", "MISC", "MISC"),
    ("settings.advanced", "Ajustes avanzados", "Advanced Settings"),
    ("settings.loading", "Cargando…", "Loading…"),
    ("settings.nothing_to_configure", "Nada que configurar", "Nothing to configure"),
    ("settings.reset_default", "Restablecer valor predeterminado", "Reset to default"),
    ("settings.restart_jd", "Reiniciar JD", "Restart JD"),
    ("settings.find_update", "Buscar actualización", "Find Update"),
    ("settings.default_folder", "Carpeta de descarga predeterminada", "Default Download Folder"),
    ("settings.auto_reconnect", "Auto Reconectar", "Auto Reconnect"),
    ("settings.max_downloads", "Máx. descargas simultáneas", "Max. simultaneous Downloads"),
    (
        "settings.max_per_host_enabled",
        "Máx. descargas simultáneas por servidor",
        "Max. simultaneous Downloads per Hoster",
    ),
    ("settings.max_per_host", "Máx. descargas por servidor", "Max. downloads per Hoster"),
    ("settings.speed_limit_enabled", "Límite de velocidad", "Speed Limit"),
    ("settings.speed_limit", "Velocidad máxima (bytes/s)", "Speed limit (bytes/s)"),
    ("settings.archive_password", "Añadir a la lista de contraseñas de archivo", "Add to Archive Password List"),
    ("settings.new_password", "Nueva contraseña…", "New password…"),
    ("settings.save", "Guardar", "Save"),
    ("settings.create_log", "Crear un registro", "Create A Log"),
    ("settings.log_created", "Registro creado", "Log created"),
    ("settings.power", "Encendido y apagado", "Power"),
    ("settings.close_jd", "Cerrar JDownloader", "Close JDownloader"),
    ("settings.shutdown", "Apagar", "Shutdown"),
    ("settings.hibernate", "Hibernar", "Hibernate"),
    ("settings.standby", "Suspender", "Standby"),
    ("settings.about_jd", "Acerca de JDownloader", "About JDownloader"),
    ("settings.revision", "Revisión", "Revision"),
    ("settings.update_available", "¡Actualización disponible!", "Update available!"),
    ("settings.update_restart", "Actualizar y reiniciar", "Update and restart"),
    ("settings.system_info", "Información del sistema", "System Information"),
    ("settings.os", "Sistema operativo", "Operating System"),
    ("settings.java", "Java", "Java"),
    ("settings.heap", "Heap", "Heap"),
    ("settings.uptime", "Tiempo activo", "Uptime"),
    ("settings.path", "Ruta", "Path"),
    ("settings.status", "Estado", "Status"),
    ("settings.free_total", "Libre / Total", "Free / Total"),
    ("settings.refresh", "Actualizar", "Refresh"),
    ("settings.add_account", "Añadir cuenta", "Add account"),
    ("settings.accounts.host", "Servidor", "Hoster"),
    ("settings.accounts.username", "Usuario", "Username"),
    ("settings.accounts.expire", "Fecha de caducidad", "Expire Date"),
    ("settings.accounts.traffic", "Tráfico restante", "Traffic left"),
    ("settings.accounts.status", "Estado", "Status"),
    ("settings.accounts.none", "No hay cuentas configuradas.", "No accounts configured."),
    ("settings.accounts.ok", "Válida", "Valid"),
    ("settings.accounts.invalid", "No válida", "Invalid"),
    ("settings.unlimited", "Ilimitado", "Unlimited"),
    ("settings.remove", "Quitar", "Remove"),
    (
        "settings.basic_auth.desc",
        "Añade credenciales HTTP y FTP aquí. La autenticación básica sirve para inicios de sesión que no necesitan un plugin adicional.",
        "Add HTTP and FTP credentials here. Basic Authentication can be used for basic logins which do not need an extra Plugin.",
    ),
    ("settings.basic_auth.none", "- Sin entradas -", "- No entries -"),
    ("settings.basic_auth.type", "Tipo", "Type"),
    ("settings.basic_auth.hostmask", "Host / máscara", "Host / hostmask"),
    (
        "settings.plugins.desc",
        "JDownloader usa plugins para automatizar las descargas. Algunos plugins tienen ajustes para personalizar su comportamiento.",
        "JDownloader uses plugins to automate downloads. Some of these plugins have settings to customize their behaviour.",
    ),
    ("settings.plugins.choose", "Elige un plugin:", "Please choose a plugin:"),
    ("settings.plugins.filter", "Filtrar plugins…", "Filter plugins…"),
    ("settings.extensions.name", "Nombre", "Name"),
    ("settings.extensions.description", "Descripción", "Description"),
    ("settings.extensions.action", "Acción", "Action"),
    ("settings.extensions.enable", "Habilitar", "Enable"),
    ("settings.extensions.disable", "Deshabilitar", "Disable"),
    ("settings.extensions.install", "Instalar", "Install"),
    ("settings.extension.enabled", "Habilitado", "Enabled"),
    ("settings.extension.disabled", "Deshabilitado", "Disabled"),
    ("settings.extension.not_installed", "Extensión no instalada.", "Extension not installed."),
    ("settings.extension.not_found", "Extensión no encontrada.", "Extension not found."),
    ("settings.advanced.filter_hint", "Filtrar configuración…", "Filter Config…"),
    ("settings.advanced.search", "Buscar", "Search"),
    ("settings.advanced.reset", "Restablecer", "Reset"),
    ("settings.confirm.title", "¿Estás seguro?", "Are you sure?"),
    ("settings.confirm.ok", "Confirmar", "Confirm"),
    ("settings.confirm.restart", "Se reiniciará JDownloader.", "JDownloader will be restarted."),
    ("settings.confirm.close", "Se cerrará JDownloader.", "JDownloader will be closed."),
    (
        "settings.confirm.shutdown",
        "Se apagará el equipo donde corre JDownloader.",
        "The machine running JDownloader will shut down.",
    ),
    (
        "settings.confirm.hibernate",
        "Se hibernará el equipo donde corre JDownloader.",
        "The machine running JDownloader will hibernate.",
    ),
    (
        "settings.confirm.standby",
        "El equipo donde corre JDownloader entrará en suspensión.",
        "The machine running JDownloader will enter standby.",
    ),
    (
        "settings.confirm.update_restart",
        "Se aplicará la actualización y se reiniciará JDownloader.",
        "The update will be applied and JDownloader restarted.",
    ),
    ("settings.add", "Añadir", "Add"),
    ("settings.cancel", "Cancelar", "Cancel"),
    ("settings.required", "Completa todos los campos.", "Fill in all fields."),
];

pub fn tr(lang: Lang, key: &str) -> &'static str {
    for (k, es, en) in STRINGS {
        if *k == key {
            return match lang {
                Lang::Es => es,
                Lang::En => en,
            };
        }
    }
    // Missing key: show the key itself so it is obvious in the UI.
    Box::leak(key.to_string().into_boxed_str())
}

pub fn priority_label(lang: Lang, priority: &str) -> &'static str {
    match priority {
        "HIGHEST" => tr(lang, "priority.highest"),
        "HIGH" => tr(lang, "priority.high"),
        "LOW" => tr(lang, "priority.low"),
        "LOWEST" => tr(lang, "priority.lowest"),
        _ => tr(lang, "priority.default"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_is_translated_and_stable() {
        let mut seen = std::collections::HashSet::new();
        for (key, es, en) in STRINGS {
            assert!(seen.insert(*key), "duplicate key {key}");
            assert!(!es.is_empty() && !en.is_empty(), "empty translation for {key}");
            assert_eq!(tr(Lang::Es, key), *es);
            assert_eq!(tr(Lang::En, key), *en);
        }
        assert_ne!(tr(Lang::Es, "col.name"), tr(Lang::En, "col.name"));
    }

    #[test]
    fn locale_detection() {
        assert_eq!(Lang::from_code("es_ES.UTF-8"), Some(Lang::Es));
        assert_eq!(Lang::from_code("en-US"), Some(Lang::En));
        assert_eq!(Lang::detect(Some("es")), Lang::Es);
        assert_eq!(Lang::detect(Some("en")), Lang::En);
    }
}
