//! eframe application: login, header, banners, dialogs and the selection
//! toolbar. The table itself lives in `table.rs`.

use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Align2, Color32, FontId, Layout, RichText, Stroke};
use egui_phosphor::regular as icon;
use jd_core::api::{AddLinks, ArchiveToggle, CleanupAction};
use jd_core::cnl::{CnlPackage, CnlServer};
use jd_core::config::{Config, keyring_password};
use jd_core::model::{Row, RowKey, RowKind, Sort, SortKey, Tab, collect_ids, plan_reorder, priorities};
use jd_core::runtime::{Command, CoreHandle, LoginRequest};
use jd_core::{AddOrigin, ConnectionStatus, CoreState, QueryResult, SnapshotStore};
use myjd::{is_valid_email, normalize_email};

use crate::format::{human_speed, human_time, overall_progress};
use crate::i18n::{Lang, priority_label, tr};
use crate::theme;

#[derive(Debug, Clone)]
pub struct AddLinksForm {
    pub links: String,
    pub package_name: String,
    pub destination: String,
    pub extract_password: String,
    pub download_password: String,
    pub priority: String,
    pub autostart: bool,
    pub error: Option<&'static str>,
}

impl Default for AddLinksForm {
    fn default() -> Self {
        Self {
            links: String::new(),
            package_name: String::new(),
            destination: String::new(),
            extract_password: String::new(),
            download_password: String::new(),
            priority: "DEFAULT".into(),
            autostart: false,
            error: None,
        }
    }
}

const PACKAGE_NAME_PLACEHOLDER: &str = "<jd:packagename>";

/// JDownloader's package properties show the package-name placeholder when
/// the folder ends in the package's own name (the usual "subfolder by
/// package name" rule), while `queryPackages.saveTo` returns the resolved
/// path. Reconstruct the placeholder for display.
pub(crate) fn pretty_package_path(path: &str, package_name: &str, subfolder_by_package: bool) -> String {
    if !subfolder_by_package || package_name.is_empty() {
        return path.to_string();
    }
    let trimmed = path.trim_end_matches(['/', '\\']);
    if trimmed == package_name {
        return PACKAGE_NAME_PLACEHOLDER.to_string();
    }
    for sep in ['/', '\\'] {
        let suffix = format!("{sep}{package_name}");
        if let Some(base) = trimmed.strip_suffix(&suffix) {
            return format!("{base}{sep}{PACKAGE_NAME_PLACEHOLDER}");
        }
    }
    path.to_string()
}

/// Resolve the placeholder before sending a folder to the device, since the
/// API expects the effective path.
pub(crate) fn resolve_package_path(path: &str, package_name: &str) -> String {
    path.replace(PACKAGE_NAME_PLACEHOLDER, package_name)
}

#[derive(Debug, Clone, Default)]
struct FolderOptions {
    history: Vec<String>,
    roots: Vec<String>,
}

/// Local editing buffer for the single selected package's properties. The
/// committed_* fields track what JDownloader knows, so a field only sends a
/// command when its value actually changed and snapshot updates do not
/// overwrite text the user is still typing.
#[derive(Debug)]
struct PackagePropsForm {
    tab: Tab,
    package_id: i64,
    name: String,
    path: String,
    comment: String,
    priority: String,
    committed_name: String,
    committed_path: String,
    committed_comment: String,
    committed_priority: String,
    archive_loaded: bool,
    has_archive: bool,
    archive_password: String,
    auto_extract: bool,
    committed_archive_password: String,
    committed_auto_extract: bool,
    subfolder_by_package: bool,
}

impl PackagePropsForm {
    fn new(tab: Tab, package_id: i64, name: String, path: String, comment: String, priority: String) -> Self {
        Self {
            tab,
            package_id,
            committed_name: name.clone(),
            committed_path: path.clone(),
            committed_comment: comment.clone(),
            committed_priority: priority.clone(),
            name,
            path,
            comment,
            priority,
            archive_loaded: false,
            has_archive: false,
            archive_password: String::new(),
            auto_extract: false,
            committed_archive_password: String::new(),
            committed_auto_extract: false,
            subfolder_by_package: false,
        }
    }
}

#[derive(Debug)]
pub enum Dialog {
    AddLinks(AddLinksForm),
    Rename {
        tab: Tab,
        target: RowKey,
        name: String,
        error: Option<&'static str>,
    },
    DownloadPath {
        tab: Tab,
        package_ids: Vec<i64>,
        path: String,
        error: Option<&'static str>,
    },
    DownloadPassword {
        tab: Tab,
        link_ids: Vec<i64>,
        package_ids: Vec<i64>,
        password: String,
    },
    ArchivePassword {
        password: String,
        error: Option<&'static str>,
    },
    ExtractionFolder {
        link_ids: Vec<i64>,
        package_ids: Vec<i64>,
        path: String,
        error: Option<&'static str>,
    },
    MoveToNewPackage {
        tab: Tab,
        link_ids: Vec<i64>,
        package_ids: Vec<i64>,
        name: String,
        directory: String,
        error: Option<&'static str>,
    },
    DownloadUrls {
        urls: Vec<String>,
        copied: bool,
    },
    ConfirmRemove {
        tab: Tab,
        link_ids: Vec<i64>,
        package_ids: Vec<i64>,
        count: usize,
        dont_show: bool,
    },
    CnlChoose {
        package: CnlPackage,
        remember: bool,
    },
    CnlSettings {
        enabled: bool,
        port: String,
        default_device: Option<String>,
        error: Option<String>,
    },
}

#[derive(Debug, Clone)]
pub enum MenuAction {
    SetEnabled(bool),
    Force,
    Reset,
    Priority(String),
    Rename,
    Remove,
    MoveToDownloads,
    CheckOnlineStatus,
    ShowDownloadUrls,
    SetDownloadPath,
    SetDownloadPassword,
    SetStopMark(i64),
    RemoveStopMark,
    Resume,
    MoveToNewPackage,
    SplitByHoster,
    ExtractNow,
    AddArchivePassword,
    SetExtractionFolder,
    ToggleArchiveSetting(ArchiveToggle),
    Cleanup(CleanupAction),
    MoveUp,
    MoveDown,
}

#[derive(Debug, Clone)]
pub enum UiEvent {
    Sort(SortKey),
    Click { row: Row, toggle: bool, range: bool },
    RightClick { row: Row },
    DoubleClick { row: Row },
    ToggleExpand(i64),
    Menu(MenuAction),
}

pub fn tab_index(tab: Tab) -> usize {
    match tab {
        Tab::Downloads => 0,
        Tab::Grabber => 1,
    }
}

pub fn tab_packages(state: &CoreState, tab: Tab) -> &[jd_core::api::Package] {
    match tab {
        Tab::Downloads => &state.snapshot.downloads,
        Tab::Grabber => &state.snapshot.grabber,
    }
}

pub struct App {
    pub(crate) config: Config,
    pub(crate) core: CoreHandle,
    states: Receiver<Arc<CoreState>>,
    pub(crate) state: Arc<CoreState>,
    pub(crate) lang: Lang,
    pub(crate) zoom_percent: u16,
    scroll_accel: crate::scroll::ScrollAccel,

    login_email: String,
    login_password: String,
    login_remember: bool,
    login_submitted: bool,
    pending_persist: bool,
    login_error: Option<&'static str>,

    pub(crate) tab: Tab,
    pub(crate) filter_downloads: String,
    pub(crate) filter_grabber: String,
    pub(crate) sort_downloads: Sort,
    pub(crate) sort_grabber: Sort,
    pub(crate) expanded: [HashSet<i64>; 2],
    pub(crate) selection: HashSet<RowKey>,
    pub(crate) anchor: Option<RowKey>,
    pub(crate) rows_cache: [Vec<Row>; 2],
    pub(crate) rows_rev: [Option<u64>; 2],
    pub(crate) rows_view_gen: [u64; 2],
    pub(crate) view_gen: u64,
    pub(crate) dialog: Option<Dialog>,
    last_query_seq: u64,
    package_props: Option<PackagePropsForm>,
    /// Row to bring into view in the next table pass, set when the package
    /// properties panel appears and shrinks the table viewport.
    pub(crate) pending_reveal: Option<(Tab, RowKey)>,
    folder_options: Option<FolderOptions>,
    folder_options_pending: bool,
    cnl_server: Option<CnlServer>,
    cnl_rx: Option<Receiver<CnlPackage>>,
    cnl_error: Option<String>,
    cnl_queue: VecDeque<CnlPackage>,
    clipboard: Option<arboard::Clipboard>,
    clipboard_armed: bool,
    clipboard_last: Option<String>,
    clipboard_next_poll: Option<Instant>,
    clipboard_error: Option<String>,
    pub(crate) settings_open: bool,
    pub(crate) settings: crate::settings::SettingsState,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::install(&cc.egui_ctx);
        let config = Config::load();
        cc.egui_ctx.set_zoom_factor(f32::from(config.zoom_percent) / 100.0);
        let ctx = cc.egui_ctx.clone();
        let wake_ctx = ctx.clone();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || wake_ctx.request_repaint());
        let store = SnapshotStore::new(SnapshotStore::default_location());
        let (core, states) = CoreHandle::spawn(store, wake);
        let lang = Lang::detect(config.language.as_deref());
        let raw_email = config.email.clone().unwrap_or_default();
        let login_email = normalize_email(&raw_email);
        let login_password = if config.remember_credentials && !raw_email.is_empty() {
            config
                .stored_password_for(&login_email)
                .or_else(|| (raw_email != login_email).then(|| keyring_password(&raw_email)).flatten())
                .unwrap_or_default()
        } else {
            String::new()
        };
        let login_remember = config.remember_credentials;
        let auto_login = login_remember && !login_email.is_empty() && !login_password.is_empty();
        // An account saved with a typo such as a stray space is usable now
        // that the address is normalised; rewrite the config and keyring
        // entry once the login succeeds.
        let migrate_email = auto_login && raw_email != login_email;
        let zoom_percent = config.zoom_percent;
        let mut app = Self {
            config,
            core,
            states,
            state: Arc::new(CoreState::default()),
            lang,
            zoom_percent,
            scroll_accel: crate::scroll::ScrollAccel::default(),
            login_email,
            login_password,
            login_remember,
            login_submitted: false,
            pending_persist: migrate_email,
            login_error: None,
            tab: Tab::Downloads,
            filter_downloads: String::new(),
            filter_grabber: String::new(),
            sort_downloads: Sort::default(),
            sort_grabber: Sort::default(),
            expanded: [HashSet::new(), HashSet::new()],
            selection: HashSet::new(),
            anchor: None,
            rows_cache: [Vec::new(), Vec::new()],
            rows_rev: [None, None],
            rows_view_gen: [u64::MAX, u64::MAX],
            view_gen: 0,
            dialog: None,
            last_query_seq: 0,
            package_props: None,
            pending_reveal: None,
            folder_options: None,
            folder_options_pending: false,
            cnl_server: None,
            cnl_rx: None,
            cnl_error: None,
            cnl_queue: VecDeque::new(),
            clipboard: None,
            clipboard_armed: false,
            clipboard_last: None,
            clipboard_next_poll: None,
            clipboard_error: None,
            settings_open: false,
            settings: crate::settings::SettingsState::default_filters(),
        };
        app.restart_cnl(&ctx);
        if auto_login {
            app.submit_login(false);
        }
        app
    }

    fn restart_cnl(&mut self, ctx: &egui::Context) {
        self.cnl_server = None;
        self.cnl_rx = None;
        self.cnl_error = None;
        if !self.config.cnl_enabled {
            return;
        }
        let wake_ctx = ctx.clone();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || wake_ctx.request_repaint());
        match jd_core::cnl::start(self.config.cnl_port, wake) {
            Ok((server, rx)) => {
                self.cnl_server = Some(server);
                self.cnl_rx = Some(rx);
            }
            Err(e) => self.cnl_error = Some(e),
        }
    }

    fn set_clipboard_capture(&mut self, enabled: bool, ctx: &egui::Context) {
        self.config.clipboard_capture = enabled;
        self.clipboard_armed = false;
        self.clipboard_last = None;
        self.clipboard_error = None;
        self.clipboard_next_poll = Some(Instant::now());
        if enabled {
            if self.clipboard.is_none() {
                match arboard::Clipboard::new() {
                    Ok(clipboard) => self.clipboard = Some(clipboard),
                    Err(e) => self.clipboard_error = Some(e.to_string()),
                }
            }
        } else {
            self.clipboard = None;
        }
        if let Err(e) = self.config.save() {
            eprintln!("myjdowngui-rust: could not save config: {e}");
        }
        ctx.request_repaint();
    }

    fn poll_clipboard(&mut self) {
        if !self.config.clipboard_capture {
            return;
        }
        let now = Instant::now();
        if self.clipboard_next_poll.is_some_and(|next| now < next) {
            return;
        }
        self.clipboard_next_poll = Some(now + Duration::from_millis(350));
        if self.clipboard.is_none() {
            match arboard::Clipboard::new() {
                Ok(clipboard) => self.clipboard = Some(clipboard),
                Err(e) => {
                    self.clipboard_error = Some(e.to_string());
                    return;
                }
            }
        }
        let text = match self.clipboard.as_mut().and_then(|clipboard| clipboard.get_text().ok()) {
            Some(text) => text,
            None => return,
        };
        if !self.clipboard_armed {
            self.clipboard_last = Some(text);
            self.clipboard_armed = true;
            return;
        }
        if self.clipboard_last.as_deref() == Some(text.as_str()) {
            return;
        }
        self.clipboard_last = Some(text.clone());
        if self.state.connection != ConnectionStatus::Connected {
            return;
        }
        let Some(device_id) = self.state.device_id.clone() else { return };
        let urls = extract_clipboard_links(&text);
        if urls.is_empty() {
            return;
        }
        self.core.send(Command::AddLinksToDevice {
            device_id,
            req: AddLinks {
                links: urls.join("\n"),
                package_name: String::new(),
                destination: String::new(),
                extract_password: String::new(),
                download_password: String::new(),
                priority: "DEFAULT".to_string(),
                autostart: false,
            },
            origin: AddOrigin::Clipboard,
        });
    }

    fn poll_cnl(&mut self, ctx: &egui::Context) {
        let mut received = false;
        let mut disconnected = false;
        if let Some(rx) = &self.cnl_rx {
            loop {
                match rx.try_recv() {
                    Ok(package) => {
                        self.cnl_queue.push_back(package);
                        received = true;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        if disconnected {
            self.cnl_rx = None;
        }
        if received {
            focus_app(ctx);
        }

        loop {
            if self.cnl_queue.is_empty()
                || self.state.connection != ConnectionStatus::Connected
                || self.dialog.is_some()
            {
                break;
            }
            let devices = self.state.devices.clone();
            if devices.is_empty() {
                break;
            }
            let Some(package) = self.cnl_queue.front().cloned() else { break };
            let default = self.config.cnl_default_device.as_deref();
            let target = devices
                .iter()
                .find(|device| {
                    default.is_some_and(|wanted| device.id == wanted || device.name.eq_ignore_ascii_case(wanted))
                })
                .cloned()
                .or_else(|| (devices.len() == 1).then(|| devices[0].clone()));
            match target {
                Some(device) => {
                    self.cnl_queue.pop_front();
                    let active = self.state.device_id.as_deref() == Some(device.id.as_str());
                    self.core.send(Command::AddLinksToDevice {
                        device_id: device.id,
                        req: add_links_from_cnl(&package),
                        origin: AddOrigin::ClickNLoad,
                    });
                    if active {
                        self.tab = Tab::Grabber;
                        self.selection.clear();
                        self.anchor = None;
                    }
                    focus_app(ctx);
                }
                None => {
                    self.cnl_queue.pop_front();
                    self.dialog = Some(Dialog::CnlChoose { package, remember: false });
                    focus_app(ctx);
                    break;
                }
            }
        }
    }

    fn drain_states(&mut self) {
        while let Ok(state) = self.states.try_recv() {
            let device_changed = self.state.device_id != state.device_id;
            self.state = state;
            if self.state.query_seq != self.last_query_seq {
                self.last_query_seq = self.state.query_seq;
                if let Some(query) = self.state.query.clone() {
                    match query {
                        QueryResult::DownloadUrls { urls } => {
                            self.dialog = Some(Dialog::DownloadUrls { urls, copied: false });
                        }
                        QueryResult::PackageArchiveSettings {
                            tab,
                            package_id,
                            has_archive,
                            archive_password,
                            auto_extract,
                            folder_policy,
                        } => {
                            if let Some(form) = &mut self.package_props
                                && form.tab == tab
                                && form.package_id == package_id
                            {
                                form.archive_loaded = true;
                                form.has_archive = has_archive;
                                if form.archive_password == form.committed_archive_password {
                                    let password = archive_password.unwrap_or_default();
                                    form.archive_password.clone_from(&password);
                                    form.committed_archive_password = password;
                                }
                                if form.auto_extract == form.committed_auto_extract {
                                    let enabled = auto_extract.unwrap_or(true);
                                    form.auto_extract = enabled;
                                    form.committed_auto_extract = enabled;
                                }
                                if let Some(policy) = folder_policy {
                                    form.subfolder_by_package = policy.subfolder_by_package;
                                    if form.path == form.committed_path {
                                        let pretty = pretty_package_path(
                                            &form.committed_path,
                                            &form.committed_name,
                                            form.subfolder_by_package,
                                        );
                                        form.path.clone_from(&pretty);
                                        form.committed_path = pretty;
                                    }
                                }
                            }
                        }
                        QueryResult::FolderOptions { history, roots } => {
                            self.folder_options = Some(FolderOptions { history, roots });
                            self.folder_options_pending = false;
                        }
                        other => self.settings.handle_query(other),
                    }
                }
            }
            if device_changed {
                self.selection.clear();
                self.anchor = None;
                self.expanded = [HashSet::new(), HashSet::new()];
                self.view_gen = self.view_gen.wrapping_add(1);
            }
            if self.login_submitted && self.state.connection != ConnectionStatus::Connecting {
                self.login_submitted = false;
            }
            let accepted = !self.state.devices.is_empty()
                && !matches!(self.state.connection, ConnectionStatus::AuthFailed | ConnectionStatus::Disconnected);
            if self.pending_persist && accepted {
                self.persist_login_success();
            }
            if self.state.connection == ConnectionStatus::AuthFailed {
                self.pending_persist = false;
            }
            if self.state.connection == ConnectionStatus::Connected
                && let Some(id) = &self.state.device_id
                && self.config.device.as_deref() != Some(id.as_str())
            {
                self.config.device = Some(id.clone());
                let _ = self.config.save();
            }
        }
    }

    fn login_screen_needed(&self) -> bool {
        matches!(self.state.connection, ConnectionStatus::Disconnected | ConnectionStatus::AuthFailed)
            || (self.state.device_id.is_none() && self.state.connection != ConnectionStatus::ChoosingDevice)
    }

    pub(crate) fn sync_expanded(&self) {
        let downloads: Vec<i64> = self.expanded[0].iter().copied().collect();
        let grabber: Vec<i64> = self.expanded[1].iter().copied().collect();
        self.core.send(Command::SetExpanded { downloads, grabber });
    }

    fn open_device(&mut self, id: String) {
        self.config.device = Some(id.clone());
        let _ = self.config.save();
        self.selection.clear();
        self.anchor = None;
        self.expanded = [HashSet::new(), HashSet::new()];
        self.view_gen = self.view_gen.wrapping_add(1);
        self.sync_expanded();
        self.core.send(Command::SelectDevice(id));
    }

    fn send_login_request(&mut self) {
        let email = normalize_email(&self.login_email);
        let password = self.login_password.clone();
        if email.is_empty() || password.is_empty() {
            return;
        }
        self.login_submitted = true;
        self.core.send(Command::Login(LoginRequest {
            email,
            password,
            preferred_device: self.config.device.clone(),
            direct: self.config.direct,
            events: self.config.events,
            direct_addresses: self.config.direct_addresses.clone(),
        }));
    }

    fn submit_login(&mut self, persist: bool) {
        self.login_error = None;
        self.login_email = normalize_email(&self.login_email);
        if !is_valid_email(&self.login_email) {
            self.login_error = Some(tr(self.lang, "login.invalid_email"));
            self.pending_persist = false;
            return;
        }
        if self.login_password.is_empty() {
            self.login_error = Some(tr(self.lang, "login.invalid_password"));
            self.pending_persist = false;
            return;
        }
        // Saving waits for a successful authentication: a typo must not
        // overwrite the credentials that worked last time.
        self.pending_persist |= persist;
        self.send_login_request();
    }

    fn persist_login_success(&mut self) {
        self.pending_persist = false;
        let email = normalize_email(&self.login_email);
        let password = self.login_password.clone();
        self.config.remember_credentials = self.login_remember;
        if self.login_remember {
            self.config.remember_password(&email, &password);
        } else {
            self.config.forget_password();
            self.config.email = None;
        }
        if let Err(e) = self.config.save() {
            eprintln!("myjdowngui-rust: could not save config: {e}");
        }
    }

    fn set_lang(&mut self, lang: Lang) {
        self.lang = lang;
        self.config.language = Some(lang.code().to_string());
        if let Err(e) = self.config.save() {
            eprintln!("myjdowngui-rust: could not save config: {e}");
        }
    }

    fn set_zoom(&mut self, ctx: &egui::Context, percent: u16) {
        let percent = percent.clamp(50, 300);
        self.zoom_percent = percent;
        self.config.zoom_percent = percent;
        ctx.set_zoom_factor(f32::from(percent) / 100.0);
        if let Err(e) = self.config.save() {
            eprintln!("myjdowngui-rust: could not save config: {e}");
        }
    }

    fn show_login(&mut self, root_ui: &mut egui::Ui) {
        let lang = self.lang;
        let connecting = self.state.connection == ConnectionStatus::Connecting || self.login_submitted;
        let mut submit = false;
        let mut lang_choice: Option<Lang> = None;
        let mut zoom_choice: Option<u16> = None;
        let mut fields_changed = false;
        let ctx = root_ui.ctx().clone();
        let zoom_now = self.zoom_percent;
        let error_to_show: Option<String> = if connecting {
            None
        } else if let Some(error) = self.login_error {
            Some(error.to_string())
        } else {
            self.state.notice.as_ref().map(|notice| friendly_error(lang, &notice.text))
        };

        egui::CentralPanel::default_margins().frame(egui::Frame::new().fill(theme::BG)).show(root_ui, |_ui| {});

        egui::Area::new(egui::Id::NULL.with("login_area")).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(
            root_ui.ctx(),
            |ui| {
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .stroke(Stroke::new(1.0, theme::BORDER))
                    .corner_radius(14)
                    .inner_margin(egui::Margin::same(24))
                    .show(ui, |ui| {
                        ui.set_width(390.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(icon::DOWNLOAD_SIMPLE).size(22.0).color(theme::ACCENT));
                            ui.label(RichText::new("myjdowngui-rust").strong().color(theme::MUTED));
                        });
                        ui.add_space(2.0);
                        ui.label(RichText::new(tr(lang, "login.title")).font(FontId::proportional(22.0)).strong());
                        ui.add_space(2.0);
                        ui.label(RichText::new(tr(lang, "login.subtitle")).color(theme::MUTED));
                        ui.add_space(14.0);

                        ui.label(tr(lang, "login.email"));
                        let email_edit = ui.add(
                            egui::TextEdit::singleline(&mut self.login_email)
                                .desired_width(f32::INFINITY)
                                .hint_text("you@example.com"),
                        );
                        if email_edit.changed() {
                            fields_changed = true;
                        }
                        ui.add_space(6.0);
                        ui.label(tr(lang, "login.password"));
                        let pw_edit = ui.add(
                            egui::TextEdit::singleline(&mut self.login_password)
                                .password(true)
                                .desired_width(f32::INFINITY),
                        );
                        if pw_edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            submit = true;
                        }
                        if email_edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            submit = true;
                        }
                        if pw_edit.changed() {
                            fields_changed = true;
                        }
                        ui.add_space(6.0);
                        ui.checkbox(&mut self.login_remember, tr(lang, "login.remember"));

                        if let Some(error) = &error_to_show {
                            ui.add_space(8.0);
                            egui::Frame::new()
                                .fill(Color32::from_rgb(60, 24, 28))
                                .corner_radius(6)
                                .inner_margin(egui::Margin::same(8))
                                .show(ui, |ui| {
                                    ui.colored_label(theme::RED, error);
                                });
                        }

                        ui.add_space(12.0);
                        let can_submit =
                            !connecting && !self.login_email.trim().is_empty() && !self.login_password.is_empty();
                        if ui
                            .add_enabled(
                                can_submit,
                                egui::Button::new(format!("{}  {}", icon::PLAY, tr(lang, "login.connect")))
                                    .min_size(egui::vec2(ui.available_width(), 34.0)),
                            )
                            .clicked()
                        {
                            submit = true;
                        }
                        if connecting {
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(RichText::new(tr(lang, "login.connecting")).color(theme::MUTED));
                            });
                        }

                        ui.add_space(10.0);
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(tr(lang, "login.language")).color(theme::MUTED).small());
                            for candidate in [Lang::Es, Lang::En] {
                                if ui.selectable_label(self.lang == candidate, candidate.label()).clicked() {
                                    lang_choice = Some(candidate);
                                }
                            }
                        });
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(tr(lang, "ui.zoom")).color(theme::MUTED).small());
                            zoom_choice = zoom_combo(ui, zoom_now, "zoom_login");
                        });
                        ui.add_space(4.0);
                        ui.label(RichText::new(tr(lang, "login.note")).color(theme::MUTED).small());
                    });
            },
        );

        if fields_changed {
            self.login_error = None;
        }
        if let Some(lang) = lang_choice {
            self.set_lang(lang);
        }
        if let Some(percent) = zoom_choice {
            self.set_zoom(&ctx, percent);
        }
        if submit && !connecting {
            self.submit_login(true);
        }
    }

    fn show_device_chooser(&mut self, root_ui: &mut egui::Ui) {
        let lang = self.lang;
        let devices = self.state.devices.clone();
        let mut chosen: Option<String> = None;
        let mut disconnect = false;
        let mut lang_choice: Option<Lang> = None;
        let mut zoom_choice: Option<u16> = None;
        let ctx = root_ui.ctx().clone();
        let zoom_now = self.zoom_percent;

        egui::CentralPanel::default_margins().frame(egui::Frame::new().fill(theme::BG)).show(root_ui, |_ui| {});

        egui::Area::new(egui::Id::NULL.with("chooser_area")).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(
            root_ui.ctx(),
            |ui| {
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .stroke(Stroke::new(1.0, theme::BORDER))
                    .corner_radius(14)
                    .inner_margin(egui::Margin::same(24))
                    .show(ui, |ui| {
                        ui.set_width(430.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(icon::MONITOR).size(22.0).color(theme::ACCENT));
                            ui.label(RichText::new("myjdowngui-rust").strong().color(theme::MUTED));
                        });
                        ui.add_space(2.0);
                        ui.label(RichText::new(tr(lang, "chooser.title")).font(FontId::proportional(22.0)).strong());
                        ui.add_space(2.0);
                        ui.label(RichText::new(tr(lang, "chooser.subtitle")).color(theme::MUTED));
                        ui.add_space(14.0);
                        for device in &devices {
                            let text = format!("{}  {}", icon::MONITOR, device.name);
                            if ui
                                .add_sized(
                                    [ui.available_width(), 40.0],
                                    egui::Button::new(RichText::new(text).strong()),
                                )
                                .clicked()
                            {
                                chosen = Some(device.id.clone());
                            }
                            ui.add_space(4.0);
                        }
                        ui.add_space(6.0);
                        ui.label(RichText::new(tr(lang, "chooser.hint")).color(theme::MUTED).small());
                        ui.add_space(10.0);
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui
                                .button(
                                    RichText::new(format!("{}  {}", icon::SIGN_OUT, tr(lang, "chooser.disconnect")))
                                        .color(theme::RED),
                                )
                                .clicked()
                            {
                                disconnect = true;
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(RichText::new(tr(lang, "login.language")).color(theme::MUTED).small());
                                for candidate in [Lang::Es, Lang::En] {
                                    if ui.selectable_label(self.lang == candidate, candidate.label()).clicked() {
                                        lang_choice = Some(candidate);
                                    }
                                }
                            });
                        });
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(tr(lang, "ui.zoom")).color(theme::MUTED).small());
                            zoom_choice = zoom_combo(ui, zoom_now, "zoom_chooser");
                        });
                    });
            },
        );

        if let Some(lang) = lang_choice {
            self.set_lang(lang);
        }
        if let Some(percent) = zoom_choice {
            self.set_zoom(&ctx, percent);
        }
        if let Some(id) = chosen {
            self.open_device(id);
        } else if disconnect {
            self.core.send(Command::Disconnect);
        }
    }

    fn show_main(&mut self, root_ui: &mut egui::Ui) {
        egui::Panel::top("header")
            .resizable(false)
            .frame(egui::Frame::new().fill(theme::PANEL).inner_margin(egui::Margin::symmetric(12, 8)))
            .show(root_ui, |ui| self.header_contents(ui));

        self.show_banners(root_ui);

        egui::Panel::bottom("status")
            .resizable(false)
            .frame(egui::Frame::new().fill(theme::PANEL).inner_margin(egui::Margin::symmetric(12, 5)))
            .show(root_ui, |ui| self.status_contents(ui));

        if !self.settings_open {
            self.package_properties_panel(root_ui);
        }

        egui::CentralPanel::default_margins().frame(egui::Frame::new().fill(theme::BG)).show(root_ui, |ui| {
            if self.settings_open {
                self.settings_ui(ui);
            } else {
                self.selection_toolbar(ui);
                let tab = self.tab;
                self.table_ui(ui, tab);
            }
        });
    }

    fn header_contents(&mut self, ui: &mut egui::Ui) {
        if ui.available_width() < 960.0 {
            self.header_compact(ui);
            return;
        }
        let lang = self.lang;
        let connected = self.state.connection == ConnectionStatus::Connected;
        let running = self.state.is_running();
        let paused = self.state.is_paused();
        let speed = self.state.snapshot.speed;
        let devices = self.state.devices.clone();
        let device_id = self.state.device_id.clone();
        let device_name = self.state.device_name.clone().unwrap_or_default();
        let tab = self.tab;
        let mut command: Option<Command> = None;
        let mut new_device: Option<String> = None;
        let mut new_lang: Option<Lang> = None;
        let mut new_zoom: Option<u16> = None;
        let mut open_add = false;
        let mut open_cnl = false;
        let mut toggle_clipboard = false;
        let mut switch_settings = false;
        let ctx = ui.ctx().clone();
        let zoom_now = self.zoom_percent;
        let mut filter_text = match tab {
            Tab::Downloads => self.filter_downloads.clone(),
            Tab::Grabber => self.filter_grabber.clone(),
        };
        let mut filter_changed = false;
        let mut switch_tab: Option<Tab> = None;

        ui.horizontal(|ui| {
            ui.label(RichText::new(icon::DOWNLOAD_SIMPLE).size(19.0).color(theme::ACCENT));
            ui.label(RichText::new("myjdowngui-rust").strong());
            ui.separator();

            // Device picker.
            if devices.is_empty() {
                ui.label(RichText::new(&device_name).color(theme::MUTED));
            } else if devices.len() == 1 {
                ui.label(format!("{} {}", icon::MONITOR, devices[0].name));
            } else {
                let selected_name = device_name.clone();
                egui::ComboBox::from_id_salt("device_picker")
                    .selected_text(format!("{} {}", icon::MONITOR, selected_name))
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        for d in &devices {
                            let selected = device_id.as_deref() == Some(d.id.as_str());
                            if ui.selectable_label(selected, &d.name).clicked() && !selected {
                                new_device = Some(d.id.clone());
                            }
                        }
                    });
            }
            ui.separator();

            // Download controller.
            if ui
                .add_enabled(
                    connected && !running,
                    egui::Button::new(format!("{} {}", icon::PLAY, tr(lang, "header.start"))),
                )
                .on_hover_text(tr(lang, "header.start"))
                .clicked()
            {
                command = Some(Command::Start);
            }
            if running && !paused {
                if ui
                    .add_enabled(connected, egui::Button::new(format!("{} {}", icon::PAUSE, tr(lang, "header.pause"))))
                    .clicked()
                {
                    command = Some(Command::Pause(true));
                }
            } else if running && paused {
                if ui
                    .add_enabled(connected, egui::Button::new(format!("{} {}", icon::PLAY, tr(lang, "header.resume"))))
                    .clicked()
                {
                    command = Some(Command::Pause(false));
                }
            } else if ui
                .add_enabled(false, egui::Button::new(format!("{} {}", icon::PAUSE, tr(lang, "header.pause"))))
                .clicked()
            {
            }
            if ui
                .add_enabled(
                    connected && running,
                    egui::Button::new(format!("{} {}", icon::STOP, tr(lang, "header.stop"))),
                )
                .clicked()
            {
                command = Some(Command::Stop);
            }

            ui.separator();
            ui.label(
                RichText::new(format!("{} {}", icon::CLOUD_ARROW_DOWN, human_speed(speed)))
                    .strong()
                    .color(if speed > 0 { theme::CYAN } else { theme::MUTED }),
            );

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button(icon::DOTS_THREE, |ui| {
                    if ui.button(format!("{}  {}", icon::ARROW_CLOCKWISE, tr(lang, "header.refresh"))).clicked() {
                        command = Some(Command::RefreshNow);
                        ui.close();
                    }
                    if ui.button(format!("{}  {}", icon::LINK_SIMPLE, tr(lang, "menu.cnl"))).clicked() {
                        open_cnl = true;
                        ui.close();
                    }
                    ui.separator();
                    ui.label(RichText::new(tr(lang, "header.language")).color(theme::MUTED).small());
                    for candidate in [Lang::Es, Lang::En] {
                        if ui.selectable_label(lang == candidate, candidate.label()).clicked() {
                            new_lang = Some(candidate);
                            ui.close();
                        }
                    }
                    ui.separator();
                    ui.menu_button(format!("{} · {zoom_now}%", tr(lang, "ui.zoom")), |ui| {
                        for &percent in ZOOM_PRESETS {
                            if ui.selectable_label(zoom_now == percent, format!("{percent}%")).clicked() {
                                new_zoom = Some(percent);
                                ui.close();
                            }
                        }
                    });
                    ui.separator();
                    if ui
                        .button(
                            RichText::new(format!("{}  {}", icon::SIGN_OUT, tr(lang, "header.disconnect")))
                                .color(theme::RED),
                        )
                        .clicked()
                    {
                        command = Some(Command::Disconnect);
                        ui.close();
                    }
                });
                if ui
                    .add_enabled(connected, egui::Button::new(format!("{} {}", icon::PLUS, tr(lang, "header.add"))))
                    .clicked()
                {
                    open_add = true;
                }
                if ui
                    .add_enabled(connected, egui::Button::new(RichText::new(icon::ARROW_CLOCKWISE)).frame(false))
                    .on_hover_text(tr(lang, "header.refresh"))
                    .clicked()
                {
                    command = Some(Command::RefreshNow);
                }
                let clip_active = self.config.clipboard_capture;
                let clip_tip = if let Some(err) = &self.clipboard_error {
                    format!("{}: {err}", tr(lang, "clip.error"))
                } else if clip_active {
                    tr(lang, "clip.on_tip").to_string()
                } else {
                    tr(lang, "clip.off_tip").to_string()
                };
                let clip_label = format!(
                    "{} {}",
                    if clip_active { icon::CHECK_SQUARE } else { icon::SQUARE },
                    tr(lang, "clip.button")
                );
                if ui
                    .add_enabled(connected, egui::Button::selectable(clip_active, clip_label))
                    .on_hover_text(clip_tip)
                    .on_disabled_hover_text(tr(lang, "error.not_connected"))
                    .clicked()
                {
                    toggle_clipboard = true;
                }
                let search =
                    ui.add(egui::TextEdit::singleline(&mut filter_text).desired_width(190.0).hint_text(format!(
                        "{} {}",
                        icon::MAGNIFYING_GLASS,
                        tr(lang, "header.search")
                    )));
                if search.changed() {
                    filter_changed = true;
                }
                if !filter_text.is_empty()
                    && ui
                        .add(egui::Button::new(icon::X).frame(false))
                        .on_hover_text(tr(lang, "header.clear_search"))
                        .clicked()
                {
                    filter_text.clear();
                    filter_changed = true;
                }
            });
        });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let downloads_n = self.state.snapshot.downloads.len();
            let grabber_n = self.state.snapshot.grabber.len();
            let tab_label = |tab: Tab, n: usize| {
                let name = match tab {
                    Tab::Downloads => tr(lang, "tabs.downloads"),
                    Tab::Grabber => tr(lang, "tabs.grabber"),
                };
                format!("{name} ({n})")
            };
            if ui
                .selectable_label(
                    !self.settings_open && self.tab == Tab::Downloads,
                    tab_label(Tab::Downloads, downloads_n),
                )
                .clicked()
            {
                switch_tab = Some(Tab::Downloads);
            }
            if ui
                .selectable_label(!self.settings_open && self.tab == Tab::Grabber, tab_label(Tab::Grabber, grabber_n))
                .clicked()
            {
                switch_tab = Some(Tab::Grabber);
            }
            if ui.selectable_label(self.settings_open, tr(lang, "tabs.settings")).clicked() {
                switch_settings = true;
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let packages = tab_packages(&self.state, self.tab);
                // child_count comes with the package summary, so the total
                // is right even before any package's links are loaded.
                let links: i64 = packages.iter().map(|p| p.child_count.unwrap_or(p.links.len() as i64)).sum();
                ui.label(
                    RichText::new(format!(
                        "{} {} · {} {}",
                        packages.len(),
                        tr(lang, "summary.packages"),
                        links,
                        tr(lang, "summary.links")
                    ))
                    .color(theme::MUTED)
                    .small(),
                );
                if self.state.connection == ConnectionStatus::Connected {
                    let (route_icon, route_color, route_text, route_tip) =
                        route_indicator(lang, self.state.snapshot.direct.as_deref());
                    ui.label(RichText::new(format!("{route_icon} {route_text}")).color(route_color).strong().small())
                        .on_hover_text(route_tip);
                }
                if self.state.pending_actions > 0 {
                    ui.spinner();
                    ui.label(RichText::new(tr(lang, "badge.pending")).color(theme::YELLOW).small());
                }
                if let Some(note) = sync_note(&self.state, lang) {
                    // Right-to-left layout: add the note before the state label so
                    // it renders right after it, as "En reposo · <note>".
                    ui.label(RichText::new(format!("· {}", note.text)).color(note.color).small());
                    ui.add(egui::Spinner::new().size(12.0).color(note.color));
                }
                let (state_text, state_color) = if self.state.is_paused() {
                    (tr(lang, "summary.paused"), theme::YELLOW)
                } else if self.state.is_running() {
                    (tr(lang, "summary.running"), theme::CYAN)
                } else {
                    (tr(lang, "summary.idle"), theme::MUTED)
                };
                ui.label(RichText::new(state_text).color(state_color).strong());
                let now = Instant::now();
                if let Some(frac) = overall_progress(&self.state, now) {
                    theme::progress_bar(
                        ui,
                        frac as f32,
                        egui::vec2(140.0, 14.0),
                        theme::CYAN,
                        &format!("{:.0}%", frac * 100.0),
                    );
                }
            });
        });

        if let Some(id) = new_device {
            self.open_device(id);
        }
        if filter_changed {
            match tab {
                Tab::Downloads => self.filter_downloads = filter_text,
                Tab::Grabber => self.filter_grabber = filter_text,
            }
            self.view_gen += 1;
        }
        if switch_settings {
            self.settings_open = true;
            self.selection.clear();
            self.anchor = None;
            self.package_props = None;
            self.pending_reveal = None;
        } else if let Some(new_tab) = switch_tab {
            self.settings_open = false;
            if new_tab != self.tab {
                self.tab = new_tab;
                self.selection.clear();
                self.anchor = None;
            }
        }
        if open_add {
            self.dialog = Some(Dialog::AddLinks(AddLinksForm::default()));
        }
        if open_cnl {
            self.dialog = Some(Dialog::CnlSettings {
                enabled: self.config.cnl_enabled,
                port: self.config.cnl_port.to_string(),
                default_device: self.config.cnl_default_device.clone(),
                error: self.cnl_error.clone(),
            });
        }
        if toggle_clipboard {
            let enabled = !self.config.clipboard_capture;
            self.set_clipboard_capture(enabled, &ctx);
        }
        if let Some(lang) = new_lang {
            self.set_lang(lang);
        }
        if let Some(percent) = new_zoom {
            self.set_zoom(&ctx, percent);
        }
        if let Some(cmd) = command {
            self.core.send(cmd);
        }
    }

    /// Narrow-window / high-zoom header: wraps controls over more lines
    /// instead of overlapping them.
    fn header_compact(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        let connected = self.state.connection == ConnectionStatus::Connected;
        let running = self.state.is_running();
        let paused = self.state.is_paused();
        let speed = self.state.snapshot.speed;
        let devices = self.state.devices.clone();
        let device_id = self.state.device_id.clone();
        let device_name = self.state.device_name.clone().unwrap_or_default();
        let tab = self.tab;
        let zoom_now = self.zoom_percent;
        let ctx = ui.ctx().clone();
        let mut command: Option<Command> = None;
        let mut new_device: Option<String> = None;
        let mut new_lang: Option<Lang> = None;
        let mut new_zoom: Option<u16> = None;
        let mut open_add = false;
        let mut open_cnl = false;
        let mut toggle_clipboard = false;
        let mut switch_settings = false;
        let mut filter_text = match tab {
            Tab::Downloads => self.filter_downloads.clone(),
            Tab::Grabber => self.filter_grabber.clone(),
        };
        let mut filter_changed = false;
        let mut switch_tab: Option<Tab> = None;

        ui.horizontal(|ui| {
            ui.label(RichText::new(icon::DOWNLOAD_SIMPLE).size(19.0).color(theme::ACCENT));
            ui.label(RichText::new("myjdowngui-rust").strong());
            ui.separator();
            if devices.is_empty() {
                ui.label(RichText::new(&device_name).color(theme::MUTED));
            } else if devices.len() == 1 {
                ui.label(format!("{} {}", icon::MONITOR, devices[0].name));
            } else {
                let selected_name = device_name.clone();
                egui::ComboBox::from_id_salt("device_picker")
                    .selected_text(format!("{} {}", icon::MONITOR, selected_name))
                    .width(180.0)
                    .show_ui(ui, |ui| {
                        for d in &devices {
                            let selected = device_id.as_deref() == Some(d.id.as_str());
                            if ui.selectable_label(selected, &d.name).clicked() && !selected {
                                new_device = Some(d.id.clone());
                            }
                        }
                    });
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button(icon::DOTS_THREE, |ui| {
                    if ui.button(format!("{}  {}", icon::ARROW_CLOCKWISE, tr(lang, "header.refresh"))).clicked() {
                        command = Some(Command::RefreshNow);
                        ui.close();
                    }
                    if ui.button(format!("{}  {}", icon::LINK_SIMPLE, tr(lang, "menu.cnl"))).clicked() {
                        open_cnl = true;
                        ui.close();
                    }
                    ui.separator();
                    ui.label(RichText::new(tr(lang, "header.language")).color(theme::MUTED).small());
                    for candidate in [Lang::Es, Lang::En] {
                        if ui.selectable_label(lang == candidate, candidate.label()).clicked() {
                            new_lang = Some(candidate);
                            ui.close();
                        }
                    }
                    ui.separator();
                    ui.menu_button(format!("{} · {zoom_now}%", tr(lang, "ui.zoom")), |ui| {
                        for &percent in ZOOM_PRESETS {
                            if ui.selectable_label(zoom_now == percent, format!("{percent}%")).clicked() {
                                new_zoom = Some(percent);
                                ui.close();
                            }
                        }
                    });
                    ui.separator();
                    if ui
                        .button(
                            RichText::new(format!("{}  {}", icon::SIGN_OUT, tr(lang, "header.disconnect")))
                                .color(theme::RED),
                        )
                        .clicked()
                    {
                        command = Some(Command::Disconnect);
                        ui.close();
                    }
                });
                if ui
                    .add_enabled(connected, egui::Button::new(RichText::new(icon::ARROW_CLOCKWISE)).frame(false))
                    .on_hover_text(tr(lang, "header.refresh"))
                    .clicked()
                {
                    command = Some(Command::RefreshNow);
                }
            });
        });

        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    connected && !running,
                    egui::Button::new(format!("{} {}", icon::PLAY, tr(lang, "header.start"))),
                )
                .clicked()
            {
                command = Some(Command::Start);
            }
            if running {
                let (glyph, label, command_value) = if paused {
                    (icon::PLAY, tr(lang, "header.resume"), Command::Pause(false))
                } else {
                    (icon::PAUSE, tr(lang, "header.pause"), Command::Pause(true))
                };
                if ui.add_enabled(connected, egui::Button::new(format!("{glyph} {label}"))).clicked() {
                    command = Some(command_value);
                }
                if ui
                    .add_enabled(connected, egui::Button::new(format!("{} {}", icon::STOP, tr(lang, "header.stop"))))
                    .clicked()
                {
                    command = Some(Command::Stop);
                }
            }
            ui.label(
                RichText::new(format!("{} {}", icon::CLOUD_ARROW_DOWN, human_speed(speed)))
                    .strong()
                    .color(if speed > 0 { theme::CYAN } else { theme::MUTED }),
            );
            let search = ui.add(egui::TextEdit::singleline(&mut filter_text).desired_width(180.0).hint_text(format!(
                "{} {}",
                icon::MAGNIFYING_GLASS,
                tr(lang, "header.search")
            )));
            if search.changed() {
                filter_changed = true;
            }
            if !filter_text.is_empty()
                && ui
                    .add(egui::Button::new(icon::X).frame(false))
                    .on_hover_text(tr(lang, "header.clear_search"))
                    .clicked()
            {
                filter_text.clear();
                filter_changed = true;
            }
            if ui
                .add_enabled(connected, egui::Button::new(format!("{} {}", icon::PLUS, tr(lang, "header.add"))))
                .clicked()
            {
                open_add = true;
            }
            let clip_active = self.config.clipboard_capture;
            let clip_tip = if let Some(err) = &self.clipboard_error {
                format!("{}: {err}", tr(lang, "clip.error"))
            } else if clip_active {
                tr(lang, "clip.on_tip").to_string()
            } else {
                tr(lang, "clip.off_tip").to_string()
            };
            let clip_label =
                format!("{} {}", if clip_active { icon::CHECK_SQUARE } else { icon::SQUARE }, tr(lang, "clip.button"));
            if ui
                .add_enabled(connected, egui::Button::selectable(clip_active, clip_label))
                .on_hover_text(clip_tip)
                .on_disabled_hover_text(tr(lang, "error.not_connected"))
                .clicked()
            {
                toggle_clipboard = true;
            }
        });

        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            let downloads_n = self.state.snapshot.downloads.len();
            let grabber_n = self.state.snapshot.grabber.len();
            let tab_label = |tab: Tab, n: usize| {
                let name = match tab {
                    Tab::Downloads => tr(lang, "tabs.downloads"),
                    Tab::Grabber => tr(lang, "tabs.grabber"),
                };
                format!("{name} ({n})")
            };
            if ui
                .selectable_label(!self.settings_open && tab == Tab::Downloads, tab_label(Tab::Downloads, downloads_n))
                .clicked()
            {
                switch_tab = Some(Tab::Downloads);
            }
            if ui
                .selectable_label(!self.settings_open && tab == Tab::Grabber, tab_label(Tab::Grabber, grabber_n))
                .clicked()
            {
                switch_tab = Some(Tab::Grabber);
            }
            if ui.selectable_label(self.settings_open, tr(lang, "tabs.settings")).clicked() {
                switch_settings = true;
            }
            if self.state.connection == ConnectionStatus::Connected {
                let (route_icon, route_color, route_text, route_tip) =
                    route_indicator(lang, self.state.snapshot.direct.as_deref());
                ui.label(RichText::new(format!("{route_icon} {route_text}")).color(route_color).strong().small())
                    .on_hover_text(route_tip);
            }
            let (state_text, state_color) = if self.state.is_paused() {
                (tr(lang, "summary.paused"), theme::YELLOW)
            } else if self.state.is_running() {
                (tr(lang, "summary.running"), theme::CYAN)
            } else {
                (tr(lang, "summary.idle"), theme::MUTED)
            };
            ui.label(RichText::new(state_text).color(state_color).strong());
            if let Some(note) = sync_note(&self.state, lang) {
                ui.add(egui::Spinner::new().size(12.0).color(note.color));
                ui.label(RichText::new(format!("· {}", note.text)).color(note.color).small());
            }
            if let Some(frac) = overall_progress(&self.state, Instant::now()) {
                theme::progress_bar(
                    ui,
                    frac as f32,
                    egui::vec2(120.0, 14.0),
                    theme::CYAN,
                    &format!("{:.0}%", frac * 100.0),
                );
            }
        });

        if let Some(id) = new_device {
            self.open_device(id);
        }
        if filter_changed {
            match tab {
                Tab::Downloads => self.filter_downloads = filter_text,
                Tab::Grabber => self.filter_grabber = filter_text,
            }
            self.view_gen = self.view_gen.wrapping_add(1);
        }
        if switch_settings {
            self.settings_open = true;
            self.selection.clear();
            self.anchor = None;
            self.package_props = None;
            self.pending_reveal = None;
        } else if let Some(new_tab) = switch_tab {
            self.settings_open = false;
            if new_tab != self.tab {
                self.tab = new_tab;
                self.selection.clear();
                self.anchor = None;
            }
        }
        if open_add {
            self.dialog = Some(Dialog::AddLinks(AddLinksForm::default()));
        }
        if open_cnl {
            self.dialog = Some(Dialog::CnlSettings {
                enabled: self.config.cnl_enabled,
                port: self.config.cnl_port.to_string(),
                default_device: self.config.cnl_default_device.clone(),
                error: self.cnl_error.clone(),
            });
        }
        if toggle_clipboard {
            let enabled = !self.config.clipboard_capture;
            self.set_clipboard_capture(enabled, &ctx);
        }
        if let Some(lang) = new_lang {
            self.set_lang(lang);
        }
        if let Some(percent) = new_zoom {
            self.set_zoom(&ctx, percent);
        }
        if let Some(cmd) = command {
            self.core.send(cmd);
        }
    }

    fn show_banners(&mut self, root_ui: &mut egui::Ui) {
        let lang = self.lang;
        let mut dismiss = false;

        if let Some(notice) = &self.state.notice {
            let text = notice.text.clone();
            let error = notice.error;
            egui::Panel::top("notice_banner")
                .resizable(false)
                .frame(
                    egui::Frame::new()
                        .fill(if error { Color32::from_rgb(66, 28, 32) } else { Color32::from_rgb(24, 54, 38) })
                        .inner_margin(egui::Margin::symmetric(12, 6)),
                )
                .show(root_ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(if error { icon::WARNING } else { icon::CHECK }).color(if error {
                            theme::RED
                        } else {
                            theme::GREEN
                        }));
                        ui.label(RichText::new(friendly_error(lang, &text)).color(if error {
                            Color32::from_rgb(254, 202, 202)
                        } else {
                            theme::GREEN
                        }));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button(tr(lang, "banner.dismiss")).clicked() {
                                dismiss = true;
                            }
                        });
                    });
                });
        }

        let offline = self.state.connection == ConnectionStatus::Offline && self.state.device_id.is_some();
        if offline {
            let fill = Color32::from_rgb(63, 47, 18);
            let detail = self.state.status_detail.clone();
            egui::Panel::top("state_banner")
                .resizable(false)
                .frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(12, 6)))
                .show(root_ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(icon::WARNING).color(theme::YELLOW));
                        ui.label(RichText::new(tr(lang, "banner.offline")).color(theme::YELLOW));
                        if let Some(detail) = detail {
                            ui.label(RichText::new(format!("({detail})")).color(theme::MUTED).small());
                        }
                    });
                });
        }

        if self.state.issues.any() {
            let mut details: Vec<String> = Vec::new();
            if let Some(error) = &self.state.issues.downloads {
                details.push(format!("{}: {error}", tr(lang, "tabs.downloads")));
            }
            if let Some(error) = &self.state.issues.grabber {
                details.push(format!("{}: {error}", tr(lang, "tabs.grabber")));
            }
            if let Some(error) = &self.state.issues.links {
                details.push(format!("{}: {error}", tr(lang, "table.loading_links")));
            }
            if let Some(error) = &self.state.issues.status {
                details.push(error.clone());
            }
            let detail = details.join(" · ");
            egui::Panel::top("issues_banner")
                .resizable(false)
                .frame(
                    egui::Frame::new().fill(Color32::from_rgb(63, 47, 18)).inner_margin(egui::Margin::symmetric(12, 6)),
                )
                .show(root_ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(icon::WARNING).color(theme::YELLOW));
                        ui.label(RichText::new(tr(lang, "banner.partial")).color(theme::YELLOW)).on_hover_text(detail);
                    });
                });
        }

        if dismiss {
            self.core.send(Command::DismissNotice);
        }
    }

    fn status_contents(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        let (conn_color, conn_key) = match self.state.connection {
            ConnectionStatus::Connected => (theme::GREEN, "conn.connected"),
            ConnectionStatus::Connecting => (theme::ACCENT, "conn.connecting"),
            ConnectionStatus::ChoosingDevice => (theme::ACCENT, "conn.choosing_device"),
            ConnectionStatus::Offline => (theme::YELLOW, "conn.offline"),
            ConnectionStatus::AuthFailed => (theme::RED, "conn.auth_failed"),
            ConnectionStatus::Disconnected => (theme::MUTED, "conn.disconnected"),
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("● {}", tr(lang, conn_key))).color(conn_color).small());
            if let Some(name) = &self.state.device_name {
                ui.label(RichText::new(format!("· {name}")).color(theme::MUTED).small());
            }
            if self.state.connection == ConnectionStatus::Connected {
                let (route_icon, route_color, route_text, route_tip) =
                    route_indicator(lang, self.state.snapshot.direct.as_deref());
                ui.label(RichText::new(format!("· {route_icon} {route_text}")).color(route_color).small())
                    .on_hover_text(route_tip);
            }
            if self.state.from_cache {
                ui.label(
                    RichText::new(format!("· {} {}", icon::CLOUD_ARROW_DOWN, tr(lang, "badge.cached")))
                        .color(theme::YELLOW)
                        .small(),
                );
            }
            if self.state.device_id.is_some()
                && (self.state.connection == ConnectionStatus::Connecting || self.state.from_cache)
            {
                ui.add(egui::Spinner::new().size(11.0).color(theme::ACCENT));
                ui.label(RichText::new(tr(lang, "banner.syncing")).color(theme::ACCENT).small());
            }
            ui.label(
                RichText::new(format!(
                    "· {} {}",
                    if self.state.events_live { icon::LIGHTNING } else { icon::ARROW_CLOCKWISE },
                    tr(lang, if self.state.events_live { "badge.events" } else { "badge.polling" })
                ))
                .color(if self.state.events_live { theme::GREEN } else { theme::MUTED })
                .small(),
            );
            let (cnl_color, cnl_tip) = if let Some(err) = &self.cnl_error {
                (theme::RED, format!("{}: {err}", tr(lang, "dialog.cnl.error")))
            } else if self.config.cnl_enabled && self.cnl_server.is_some() {
                (theme::GREEN, format!("{} 127.0.0.1:{}", tr(lang, "cnl.listening"), self.config.cnl_port))
            } else {
                (theme::MUTED, tr(lang, "cnl.disabled").to_string())
            };
            ui.label(RichText::new(format!("· {}", tr(lang, "cnl.badge"))).color(cnl_color).small())
                .on_hover_text(cnl_tip);
            if self.state.loading && self.state.connection == ConnectionStatus::Connected {
                ui.label(
                    RichText::new(format!("· {} {}", icon::CIRCLE_NOTCH, tr(lang, "badge.updating")))
                        .color(theme::ACCENT)
                        .small(),
                );
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.available_width() < 240.0 {
                    return;
                }
                if let Some(unix) = self.state.last_sync_unix {
                    ui.label(
                        RichText::new(format!(
                            "{} {} UTC",
                            tr(lang, "summary.updated"),
                            human_time(unix as i64 * 1000)
                        ))
                        .color(theme::MUTED)
                        .small(),
                    );
                } else {
                    ui.label(RichText::new(tr(lang, "summary.no_data")).color(theme::MUTED).small());
                }
            });
        });
    }

    /// JDownloader-style package properties panel, shown when exactly one
    /// package row is selected.
    fn package_properties_panel(&mut self, root_ui: &mut egui::Ui) {
        let tab = self.tab;
        self.ensure_rows(tab);
        let state = Arc::clone(&self.state);
        let packages = tab_packages(&state, tab);
        let selected = if self.selection.len() == 1 {
            let (kind, id) = *self.selection.iter().next().expect("len checked");
            if kind == RowKind::Package {
                packages.iter().find(|pkg| pkg.uuid == id).map(|pkg| {
                    (
                        pkg.uuid,
                        pkg.name.clone(),
                        pkg.save_to.clone().unwrap_or_default(),
                        pkg.comment.clone().unwrap_or_default(),
                        pkg.priority.clone().unwrap_or_else(|| "DEFAULT".to_string()),
                    )
                })
            } else {
                None
            }
        } else {
            None
        };
        let Some((package_id, pkg_name, pkg_path, pkg_comment, pkg_priority)) = selected else {
            self.package_props = None;
            return;
        };

        let mut request_archive = false;
        match &mut self.package_props {
            Some(form) if form.tab == tab && form.package_id == package_id => {
                if form.name == form.committed_name && form.name != pkg_name {
                    form.name.clone_from(&pkg_name);
                    form.committed_name = pkg_name.clone();
                }
                let expected_path = resolve_package_path(&form.committed_path, &pkg_name);
                if form.path == form.committed_path && expected_path != pkg_path {
                    let pretty = pretty_package_path(&pkg_path, &pkg_name, form.subfolder_by_package);
                    form.path.clone_from(&pretty);
                    form.committed_path = pretty;
                }
                if form.comment == form.committed_comment && form.comment != pkg_comment {
                    form.comment.clone_from(&pkg_comment);
                    form.committed_comment = pkg_comment;
                }
                if form.priority == form.committed_priority && form.priority != pkg_priority {
                    form.priority.clone_from(&pkg_priority);
                    form.committed_priority = pkg_priority;
                }
            }
            _ => {
                self.package_props =
                    Some(PackagePropsForm::new(tab, package_id, pkg_name, pkg_path, pkg_comment, pkg_priority));
                self.pending_reveal = Some((tab, (RowKind::Package, package_id)));
                request_archive = true;
            }
        }
        if request_archive {
            self.core.send(Command::ShowPackageArchiveSettings { tab, package_id });
        }

        let lang = self.lang;
        let connected = self.state.connection == ConnectionStatus::Connected;
        let folder_options = self.folder_options.clone();
        let mut close = false;
        let mut command: Option<Command> = None;
        let mut request_folder_options = false;
        let Some(form) = self.package_props.as_mut() else { return };

        egui::Panel::bottom("package_properties")
            .resizable(false)
            .frame(egui::Frame::new().fill(theme::PANEL).inner_margin(egui::Margin::symmetric(12, 6)))
            .show(root_ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icon::PACKAGE).color(theme::ACCENT));
                    ui.label(
                        RichText::new(format!("{}: {}", tr(lang, "props.title"), form.name))
                            .strong()
                            .color(theme::ACCENT),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(egui::Button::new(icon::X).frame(false))
                            .on_hover_text(tr(lang, "props.close"))
                            .clicked()
                        {
                            close = true;
                        }
                    });
                });

                let archive_pending = !form.archive_loaded;
                let archive_ready = form.archive_loaded && form.has_archive;
                let archive_hint =
                    if archive_pending { tr(lang, "props.loading_archive") } else { tr(lang, "props.no_archive") };
                // Measure the labels with the active font so the column always
                // fits the whole text in either language and at any zoom.
                let label_font = egui::TextStyle::Body.resolve(ui.style());
                let label_width = [
                    tr(lang, "props.name"),
                    tr(lang, "props.save_to"),
                    tr(lang, "props.comment"),
                    tr(lang, "props.archive_password"),
                ]
                .into_iter()
                .map(|text| ui.painter().layout_no_wrap(text.to_string(), label_font.clone(), theme::TEXT).size().x)
                .fold(0.0_f32, f32::max)
                    + 16.0;

                ui.spacing_mut().item_spacing.y = 6.0;
                let label_height = ui.spacing().interact_size.y;
                let label_cell = |ui: &mut egui::Ui, text: &str| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(label_width, label_height),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.label(RichText::new(text).color(theme::MUTED));
                        },
                    );
                };

                ui.horizontal(|ui| {
                    label_cell(ui, tr(lang, "props.name"));
                    let edit = ui.add_enabled(
                        connected,
                        egui::TextEdit::singleline(&mut form.name)
                            .desired_width(ui.available_width())
                            .hint_text(tr(lang, "props.name")),
                    );
                    if edit.lost_focus() {
                        let trimmed = form.name.trim().to_string();
                        if trimmed.is_empty() {
                            form.name.clone_from(&form.committed_name);
                        } else if trimmed != form.committed_name {
                            command = Some(Command::RenamePackage {
                                tab: form.tab,
                                package_id: form.package_id,
                                name: trimmed.clone(),
                            });
                            form.name.clone_from(&trimmed);
                            form.committed_name = trimmed;
                        } else {
                            form.name = trimmed;
                        }
                    }
                });

                ui.horizontal(|ui| {
                    label_cell(ui, tr(lang, "props.save_to"));
                    let explore_width = 118.0;
                    let path_width = (ui.available_width() - explore_width - 8.0).max(160.0);
                    let edit = ui.add_enabled(
                        connected,
                        egui::TextEdit::singleline(&mut form.path)
                            .desired_width(path_width)
                            .hint_text(tr(lang, "dialog.path.hint")),
                    );
                    if edit.lost_focus() {
                        let trimmed = form.path.trim().to_string();
                        if trimmed.is_empty() {
                            form.path.clone_from(&form.committed_path);
                        } else {
                            let display =
                                pretty_package_path(&trimmed, &form.committed_name, form.subfolder_by_package);
                            if display != form.committed_path {
                                let effective = resolve_package_path(&display, &form.committed_name);
                                command = Some(Command::SetDownloadDirectory {
                                    tab: form.tab,
                                    directory: effective,
                                    package_ids: vec![form.package_id],
                                });
                                form.path.clone_from(&display);
                                form.committed_path = display;
                            } else {
                                form.path = display;
                            }
                        }
                    }
                    let explore_label = format!("{} {}", icon::FOLDER_OPEN, tr(lang, "props.explore"));
                    ui.add_enabled_ui(connected, |ui| {
                        ui.menu_button(explore_label, |ui| {
                            let Some(options) = folder_options.as_ref() else {
                                request_folder_options = true;
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label(tr(lang, "props.loading_folders"));
                                });
                                return;
                            };
                            if options.history.is_empty() && options.roots.is_empty() {
                                ui.label(RichText::new(tr(lang, "props.no_folders")).color(theme::MUTED).small());
                                return;
                            }
                            if !options.history.is_empty() {
                                ui.label(RichText::new(tr(lang, "props.recent_folders")).color(theme::MUTED).small());
                                for folder in &options.history {
                                    if ui.button(folder).clicked() {
                                        let effective = resolve_package_path(folder, &form.committed_name);
                                        form.path.clone_from(folder);
                                        form.committed_path.clone_from(folder);
                                        command = Some(Command::SetDownloadDirectory {
                                            tab: form.tab,
                                            directory: effective,
                                            package_ids: vec![form.package_id],
                                        });
                                        ui.close();
                                    }
                                }
                            }
                            if !options.roots.is_empty() {
                                if !options.history.is_empty() {
                                    ui.separator();
                                }
                                ui.label(RichText::new(tr(lang, "props.mounts")).color(theme::MUTED).small());
                                for root in &options.roots {
                                    if ui.button(root).clicked() {
                                        let effective = resolve_package_path(root, &form.committed_name);
                                        form.path.clone_from(root);
                                        form.committed_path.clone_from(root);
                                        command = Some(Command::SetDownloadDirectory {
                                            tab: form.tab,
                                            directory: effective,
                                            package_ids: vec![form.package_id],
                                        });
                                        ui.close();
                                    }
                                }
                            }
                        });
                    });
                });

                ui.horizontal(|ui| {
                    label_cell(ui, tr(lang, "props.comment"));
                    let priority_width = 132.0;
                    let comment_width = (ui.available_width() - priority_width - 8.0).max(160.0);
                    let edit = ui.add_enabled(
                        connected,
                        egui::TextEdit::singleline(&mut form.comment)
                            .desired_width(comment_width)
                            .hint_text(tr(lang, "props.comment_hint")),
                    );
                    if edit.lost_focus() {
                        let trimmed = form.comment.trim().to_string();
                        if trimmed != form.committed_comment {
                            command = Some(Command::SetComment {
                                tab: form.tab,
                                link_ids: Vec::new(),
                                package_ids: vec![form.package_id],
                                all_package_links: false,
                                comment: trimmed.clone(),
                            });
                            form.comment.clone_from(&trimmed);
                            form.committed_comment = trimmed;
                        } else {
                            form.comment = trimmed;
                        }
                    }
                    egui::ComboBox::from_id_salt("package_props_priority")
                        .selected_text(priority_label(lang, &form.priority))
                        .width(priority_width)
                        .show_ui(ui, |ui| {
                            for priority in priorities() {
                                let selected = form.priority == *priority;
                                if ui
                                    .add_enabled(
                                        connected,
                                        egui::Button::selectable(selected, priority_label(lang, priority)),
                                    )
                                    .clicked()
                                {
                                    form.priority = (*priority).to_string();
                                    form.committed_priority = form.priority.clone();
                                    command = Some(Command::SetPriority {
                                        tab: form.tab,
                                        link_ids: Vec::new(),
                                        package_ids: vec![form.package_id],
                                        priority: (*priority).to_string(),
                                    });
                                    ui.close();
                                }
                            }
                        });
                });

                ui.horizontal(|ui| {
                    label_cell(ui, tr(lang, "props.archive_password"));
                    let auto_width = 230.0;
                    let password_width = (ui.available_width() - auto_width - 8.0).max(140.0);
                    let password_edit = ui
                        .add_enabled(
                            connected && archive_ready,
                            egui::TextEdit::singleline(&mut form.archive_password)
                                .desired_width(password_width)
                                .hint_text(tr(lang, "props.archive_password_hint")),
                        )
                        .on_disabled_hover_text(archive_hint);
                    if password_edit.lost_focus() {
                        if form.archive_password.is_empty() {
                            form.archive_password.clone_from(&form.committed_archive_password);
                        } else if form.archive_password != form.committed_archive_password {
                            command = Some(Command::SetPackageArchivePassword {
                                package_ids: vec![form.package_id],
                                password: form.archive_password.clone(),
                            });
                            form.committed_archive_password.clone_from(&form.archive_password);
                        }
                    }
                    let mut auto = form.auto_extract;
                    let auto_response = ui
                        .add_enabled(
                            connected && archive_ready,
                            egui::Checkbox::new(&mut auto, tr(lang, "props.auto_extract")),
                        )
                        .on_disabled_hover_text(archive_hint);
                    if auto_response.changed() {
                        form.auto_extract = auto;
                        form.committed_auto_extract = auto;
                        command =
                            Some(Command::SetPackageAutoExtract { package_ids: vec![form.package_id], enabled: auto });
                    }
                    if archive_pending {
                        ui.spinner();
                    }
                });
            });

        if close {
            self.selection.clear();
            self.anchor = None;
            self.package_props = None;
        }
        if request_folder_options && !self.folder_options_pending {
            self.folder_options_pending = true;
            self.core.send(Command::ShowFolderOptions);
        }
        if let Some(command) = command {
            self.core.send(command);
        }
    }

    fn selection_toolbar(&mut self, ui: &mut egui::Ui) {
        let tab = self.tab;
        self.ensure_rows(tab);
        let lang = self.lang;
        let connected = self.state.connection == ConnectionStatus::Connected;
        let targets = self.selected_rows(tab);
        let state = Arc::clone(&self.state);
        let packages = tab_packages(&state, tab);

        if targets.is_empty() {
            self.selection.clear();
            self.anchor = None;
            let idx = tab_index(tab);
            let all_keys: Vec<RowKey> = self.rows_cache[idx].iter().map(|r| r.key(packages)).collect();
            let package_keys: Vec<RowKey> =
                self.rows_cache[idx].iter().filter(|r| r.is_package()).map(|r| r.key(packages)).collect();
            let mut select_all = false;
            let mut select_packages = false;
            egui::Frame::new().fill(theme::PANEL_HI).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(tr(lang, "selection.none")).color(theme::MUTED).small());
                    ui.separator();
                    if ui
                        .add_enabled(!all_keys.is_empty(), egui::Button::new(tr(lang, "selection.select_all")))
                        .clicked()
                    {
                        select_all = true;
                    }
                    if ui
                        .add_enabled(!package_keys.is_empty(), egui::Button::new(tr(lang, "selection.select_packages")))
                        .clicked()
                    {
                        select_packages = true;
                    }
                    ui.label(RichText::new(tr(lang, "selection.esc_hint")).color(theme::MUTED).small());
                });
            });
            ui.add_space(4.0);
            if select_all {
                self.selection = all_keys.into_iter().collect();
                self.anchor = None;
            } else if select_packages {
                self.selection = package_keys.into_iter().collect();
                self.anchor = None;
            }
            return;
        }

        let all_enabled = targets.iter().all(|r| row_enabled_effective(&state, packages, r));
        let (link_ids, package_ids) = collect_ids(packages, &targets);
        let sort_active = self.sort_for(tab).key != SortKey::Server;
        let can_up = !sort_active && plan_reorder(packages, &link_ids, &package_ids, true).is_some();
        let can_down = !sort_active && plan_reorder(packages, &link_ids, &package_ids, false).is_some();
        let move_tip = tr(lang, "action.move_disabled");
        let mut menu_action: Option<MenuAction> = None;
        let mut clear = false;

        egui::Frame::new().fill(theme::PANEL_HI).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("{}: {}", tr(lang, "selection.label"), targets.len()))
                        .strong()
                        .color(theme::ACCENT),
                );
                ui.separator();
                let up = ui
                    .add_enabled(
                        connected && can_up,
                        egui::Button::new(format!("{} {}", icon::ARROW_UP, tr(lang, "action.move_up"))),
                    )
                    .on_disabled_hover_text(move_tip);
                if up.clicked() {
                    menu_action = Some(MenuAction::MoveUp);
                }
                let down = ui
                    .add_enabled(
                        connected && can_down,
                        egui::Button::new(format!("{} {}", icon::ARROW_DOWN, tr(lang, "action.move_down"))),
                    )
                    .on_disabled_hover_text(move_tip);
                if down.clicked() {
                    menu_action = Some(MenuAction::MoveDown);
                }
                ui.separator();
                let enable_label = if all_enabled { tr(lang, "action.disable") } else { tr(lang, "action.enable") };
                if ui.add_enabled(connected, egui::Button::new(enable_label)).clicked() {
                    menu_action = Some(MenuAction::SetEnabled(!all_enabled));
                }
                if tab == Tab::Downloads {
                    if ui.add_enabled(connected, egui::Button::new(tr(lang, "action.force"))).clicked() {
                        menu_action = Some(MenuAction::Force);
                    }
                    if ui.add_enabled(connected, egui::Button::new(tr(lang, "action.reset"))).clicked() {
                        menu_action = Some(MenuAction::Reset);
                    }
                } else if ui.add_enabled(connected, egui::Button::new(tr(lang, "action.move_to_downloads"))).clicked() {
                    menu_action = Some(MenuAction::MoveToDownloads);
                }
                if ui.add_enabled(connected, egui::Button::new(tr(lang, "action.move_to_new_package"))).clicked() {
                    menu_action = Some(MenuAction::MoveToNewPackage);
                }
                if ui
                    .add_enabled(connected && targets.len() == 1, egui::Button::new(tr(lang, "action.rename")))
                    .clicked()
                {
                    menu_action = Some(MenuAction::Rename);
                }
                if connected {
                    ui.menu_button(tr(lang, "action.priority"), |ui| {
                        for p in priorities() {
                            if ui.button(priority_label(lang, p)).clicked() {
                                menu_action = Some(MenuAction::Priority((*p).to_string()));
                                ui.close();
                            }
                        }
                    });
                } else {
                    ui.add_enabled(false, egui::Button::new(tr(lang, "action.priority")));
                }
                if ui
                    .add_enabled(
                        connected,
                        egui::Button::new(RichText::new(tr(lang, "action.remove")).color(theme::RED)),
                    )
                    .clicked()
                {
                    menu_action = Some(MenuAction::Remove);
                }
                if ui.button(tr(lang, "selection.clear")).clicked() {
                    clear = true;
                }
            });
        });
        ui.add_space(4.0);

        if clear {
            self.selection.clear();
            self.anchor = None;
        }
        if let Some(action) = menu_action {
            self.apply_menu_action(tab, action);
        }
    }

    pub(crate) fn request_remove(&mut self, tab: Tab, link_ids: Vec<i64>, package_ids: Vec<i64>, count: usize) {
        if self.config.confirm_delete {
            self.dialog = Some(Dialog::ConfirmRemove { tab, link_ids, package_ids, count, dont_show: false });
        } else {
            self.core.send(Command::Remove { tab, link_ids, package_ids });
            self.selection.clear();
            self.anchor = None;
            self.package_props = None;
        }
    }

    fn show_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.dialog.take() else { return };
        let lang = self.lang;
        let mut keep = true;
        let mut command: Option<Command> = None;
        let mut switch_to_grabber = false;
        let mut save_skip_confirm = false;
        let mut clear_selection = false;
        let mut save_cnl_default: Option<String> = None;
        let mut cnl_settings_save: Option<(bool, u16, Option<String>)> = None;

        match &mut dialog {
            Dialog::AddLinks(form) => {
                egui::Window::new(tr(lang, "dialog.add.title"))
                    .collapsible(false)
                    .resizable(false)
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .default_width(540.0)
                    .show(ctx, |ui| {
                        ui.label(tr(lang, "dialog.add.links"));
                        ui.add(
                            egui::TextEdit::multiline(&mut form.links)
                                .desired_rows(6)
                                .desired_width(f32::INFINITY)
                                .hint_text(tr(lang, "dialog.add.links_hint")),
                        );
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(tr(lang, "dialog.add.package")).small());
                            ui.label(RichText::new(tr(lang, "dialog.add.optional")).color(theme::MUTED).small());
                        });
                        ui.add(
                            egui::TextEdit::singleline(&mut form.package_name)
                                .desired_width(f32::INFINITY)
                                .hint_text(tr(lang, "dialog.add.optional")),
                        );
                        ui.add_space(6.0);
                        ui.label(RichText::new(tr(lang, "dialog.add.destination")).small());
                        ui.add(
                            egui::TextEdit::singleline(&mut form.destination)
                                .desired_width(f32::INFINITY)
                                .hint_text(tr(lang, "dialog.add.destination_hint")),
                        );
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(RichText::new(tr(lang, "dialog.add.extract_password")).small());
                                ui.add(
                                    egui::TextEdit::singleline(&mut form.extract_password)
                                        .desired_width(240.0)
                                        .hint_text(tr(lang, "dialog.add.optional")),
                                );
                            });
                            ui.vertical(|ui| {
                                ui.label(RichText::new(tr(lang, "dialog.add.download_password")).small());
                                ui.add(
                                    egui::TextEdit::singleline(&mut form.download_password)
                                        .desired_width(240.0)
                                        .hint_text(tr(lang, "dialog.add.optional")),
                                );
                            });
                        });
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(tr(lang, "dialog.add.priority")).small());
                            egui::ComboBox::from_id_salt("add_priority")
                                .selected_text(priority_label(lang, &form.priority))
                                .show_ui(ui, |ui| {
                                    for p in priorities() {
                                        ui.selectable_value(
                                            &mut form.priority,
                                            (*p).to_string(),
                                            priority_label(lang, p),
                                        );
                                    }
                                });
                            ui.add_space(10.0);
                            ui.checkbox(&mut form.autostart, tr(lang, "dialog.add.autostart"));
                        });
                        if let Some(error) = form.error {
                            ui.colored_label(theme::RED, error);
                        }
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button(tr(lang, "dialog.add.cancel")).clicked() {
                                keep = false;
                            }
                            if ui
                                .add_enabled(
                                    !form.links.trim().is_empty(),
                                    egui::Button::new(format!("{} {}", icon::PLUS, tr(lang, "dialog.add.submit"))),
                                )
                                .clicked()
                            {
                                if form.links.split_whitespace().count() == 0 {
                                    form.error = Some(tr(lang, "dialog.add.links_required"));
                                } else {
                                    switch_to_grabber = true;
                                    command = Some(Command::AddLinks(AddLinks {
                                        links: form.links.clone(),
                                        package_name: form.package_name.trim().to_string(),
                                        destination: form.destination.trim().to_string(),
                                        extract_password: form.extract_password.clone(),
                                        download_password: form.download_password.clone(),
                                        priority: form.priority.clone(),
                                        autostart: form.autostart,
                                    }));
                                    keep = false;
                                }
                            }
                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                keep = false;
                            }
                        });
                    });
            }
            Dialog::Rename { tab, target, name, error } => {
                egui::Window::new(tr(lang, "dialog.rename.title"))
                    .collapsible(false)
                    .resizable(false)
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .default_width(420.0)
                    .show(ctx, |ui| {
                        ui.label(tr(lang, "dialog.rename.name"));
                        let edit = ui.add(
                            egui::TextEdit::singleline(name)
                                .desired_width(f32::INFINITY)
                                .hint_text(tr(lang, "dialog.rename.name")),
                        );
                        edit.request_focus();
                        if let Some(error) = error {
                            ui.colored_label(theme::RED, *error);
                        }
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button(tr(lang, "dialog.rename.cancel")).clicked() {
                                keep = false;
                            }
                            let save = ui.button(tr(lang, "dialog.rename.save")).clicked()
                                || (edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                            if save {
                                let trimmed = name.trim();
                                if trimmed.is_empty() {
                                    *error = Some(tr(lang, "dialog.rename.empty"));
                                } else {
                                    command = Some(match target.0 {
                                        RowKind::Package => Command::RenamePackage {
                                            tab: *tab,
                                            package_id: target.1,
                                            name: trimmed.to_string(),
                                        },
                                        RowKind::Link => Command::RenameLink {
                                            tab: *tab,
                                            link_id: target.1,
                                            name: trimmed.to_string(),
                                        },
                                    });
                                    keep = false;
                                }
                            }
                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                keep = false;
                            }
                        });
                    });
            }
            Dialog::DownloadPath { tab, package_ids, path, error } => {
                egui::Window::new(tr(lang, "dialog.path.title"))
                    .collapsible(false)
                    .resizable(false)
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .default_width(520.0)
                    .show(ctx, |ui| {
                        ui.label(tr(lang, "dialog.path.label"));
                        let edit = ui.add(
                            egui::TextEdit::singleline(path)
                                .desired_width(f32::INFINITY)
                                .hint_text(tr(lang, "dialog.path.hint")),
                        );
                        edit.request_focus();
                        if let Some(error) = error {
                            ui.colored_label(theme::RED, *error);
                        }
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button(tr(lang, "dialog.rename.cancel")).clicked() {
                                keep = false;
                            }
                            let save = ui.button(tr(lang, "dialog.rename.save")).clicked()
                                || (edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                            if save {
                                let trimmed = path.trim();
                                if trimmed.is_empty() {
                                    *error = Some(tr(lang, "dialog.path.empty"));
                                } else {
                                    command = Some(Command::SetDownloadDirectory {
                                        tab: *tab,
                                        directory: trimmed.to_string(),
                                        package_ids: package_ids.clone(),
                                    });
                                    keep = false;
                                }
                            }
                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                keep = false;
                            }
                        });
                    });
            }
            Dialog::DownloadPassword { tab, link_ids, package_ids, password } => {
                egui::Window::new(tr(lang, "dialog.download_password.title"))
                    .collapsible(false)
                    .resizable(false)
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .default_width(460.0)
                    .show(ctx, |ui| {
                        ui.label(tr(lang, "dialog.download_password.label"));
                        let edit = ui.add(
                            egui::TextEdit::singleline(password)
                                .desired_width(f32::INFINITY)
                                .hint_text(tr(lang, "dialog.password.hint")),
                        );
                        edit.request_focus();
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button(tr(lang, "dialog.rename.cancel")).clicked() {
                                keep = false;
                            }
                            let save = ui.button(tr(lang, "dialog.rename.save")).clicked()
                                || (edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                            if save {
                                command = Some(Command::SetDownloadPassword {
                                    tab: *tab,
                                    link_ids: link_ids.clone(),
                                    package_ids: package_ids.clone(),
                                    password: password.clone(),
                                });
                                keep = false;
                            }
                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                keep = false;
                            }
                        });
                    });
            }
            Dialog::ArchivePassword { password, error } => {
                egui::Window::new(tr(lang, "dialog.archive_password.title"))
                    .collapsible(false)
                    .resizable(false)
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .default_width(460.0)
                    .show(ctx, |ui| {
                        ui.label(tr(lang, "dialog.archive_password.label"));
                        let edit = ui.add(
                            egui::TextEdit::singleline(password)
                                .desired_width(f32::INFINITY)
                                .hint_text(tr(lang, "dialog.password.hint")),
                        );
                        edit.request_focus();
                        if let Some(error) = error {
                            ui.colored_label(theme::RED, *error);
                        }
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button(tr(lang, "dialog.rename.cancel")).clicked() {
                                keep = false;
                            }
                            let save = ui.button(tr(lang, "dialog.rename.save")).clicked()
                                || (edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                            if save {
                                if password.is_empty() {
                                    *error = Some(tr(lang, "dialog.password.empty"));
                                } else {
                                    command = Some(Command::AddArchivePassword { password: password.clone() });
                                    keep = false;
                                }
                            }
                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                keep = false;
                            }
                        });
                    });
            }
            Dialog::ExtractionFolder { link_ids, package_ids, path, error } => {
                egui::Window::new(tr(lang, "dialog.extract_folder.title"))
                    .collapsible(false)
                    .resizable(false)
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .default_width(520.0)
                    .show(ctx, |ui| {
                        ui.label(tr(lang, "dialog.extract_folder.label"));
                        let edit = ui.add(
                            egui::TextEdit::singleline(path)
                                .desired_width(f32::INFINITY)
                                .hint_text(tr(lang, "dialog.path.hint")),
                        );
                        edit.request_focus();
                        if let Some(error) = error {
                            ui.colored_label(theme::RED, *error);
                        }
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button(tr(lang, "dialog.rename.cancel")).clicked() {
                                keep = false;
                            }
                            let save = ui.button(tr(lang, "dialog.rename.save")).clicked()
                                || (edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                            if save {
                                let trimmed = path.trim();
                                if trimmed.is_empty() {
                                    *error = Some(tr(lang, "dialog.path.empty"));
                                } else {
                                    command = Some(Command::SetExtractionFolder {
                                        link_ids: link_ids.clone(),
                                        package_ids: package_ids.clone(),
                                        folder: trimmed.to_string(),
                                    });
                                    keep = false;
                                }
                            }
                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                keep = false;
                            }
                        });
                    });
            }
            Dialog::MoveToNewPackage { tab, link_ids, package_ids, name, directory, error } => {
                egui::Window::new(tr(lang, "dialog.move_package.title"))
                    .collapsible(false)
                    .resizable(false)
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .default_width(480.0)
                    .show(ctx, |ui| {
                        ui.label(tr(lang, "dialog.move_package.name"));
                        let name_edit = ui.add(
                            egui::TextEdit::singleline(name)
                                .desired_width(f32::INFINITY)
                                .hint_text(tr(lang, "dialog.move_package.name")),
                        );
                        name_edit.request_focus();
                        ui.add_space(6.0);
                        ui.label(RichText::new(tr(lang, "dialog.move_package.directory")).small());
                        ui.add(
                            egui::TextEdit::singleline(directory)
                                .desired_width(f32::INFINITY)
                                .hint_text(tr(lang, "dialog.move_package.directory_hint")),
                        );
                        if let Some(error) = error {
                            ui.colored_label(theme::RED, *error);
                        }
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button(tr(lang, "dialog.rename.cancel")).clicked() {
                                keep = false;
                            }
                            let save = ui.button(tr(lang, "dialog.rename.save")).clicked()
                                || ui.input(|i| i.key_pressed(egui::Key::Enter));
                            if save {
                                let trimmed = name.trim();
                                if trimmed.is_empty() {
                                    *error = Some(tr(lang, "dialog.move_package.empty"));
                                } else {
                                    let directory_path = resolve_package_path(directory.trim(), trimmed);
                                    command = Some(Command::MoveToNewPackage {
                                        tab: *tab,
                                        link_ids: link_ids.clone(),
                                        package_ids: package_ids.clone(),
                                        name: trimmed.to_string(),
                                        directory: directory_path,
                                    });
                                    keep = false;
                                }
                            }
                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                keep = false;
                            }
                        });
                    });
            }
            Dialog::DownloadUrls { urls, copied } => {
                egui::Window::new(tr(lang, "dialog.urls.title"))
                    .collapsible(false)
                    .resizable(false)
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .default_width(640.0)
                    .show(ctx, |ui| {
                        if urls.is_empty() {
                            ui.label(tr(lang, "dialog.urls.empty"));
                        } else {
                            let text = urls.join("\n");
                            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                                ui.add(egui::Label::new(RichText::new(&text).monospace()).selectable(true));
                            });
                        }
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    !urls.is_empty(),
                                    egui::Button::new(format!("{} {}", icon::COPY, tr(lang, "dialog.urls.copy"))),
                                )
                                .clicked()
                            {
                                ui.ctx().copy_text(urls.join("\n"));
                                *copied = true;
                            }
                            if *copied {
                                ui.colored_label(theme::GREEN, tr(lang, "dialog.urls.copied"));
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.button(tr(lang, "dialog.rename.cancel")).clicked() {
                                    keep = false;
                                }
                            });
                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                keep = false;
                            }
                        });
                    });
            }
            Dialog::ConfirmRemove { tab, link_ids, package_ids, count, dont_show } => {
                egui::Window::new(tr(lang, "dialog.confirm_remove.title"))
                    .collapsible(false)
                    .resizable(false)
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .default_width(460.0)
                    .show(ctx, |ui| {
                        let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
                        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                        ui.label(tr(lang, "dialog.confirm_remove.message"));
                        ui.label(
                            RichText::new(format!("{}: {count}", tr(lang, "dialog.confirm_remove.count")))
                                .strong()
                                .color(theme::ACCENT),
                        );
                        ui.label(RichText::new(tr(lang, "dialog.confirm_remove.note")).color(theme::MUTED).small());
                        ui.add_space(6.0);
                        ui.checkbox(dont_show, tr(lang, "dialog.confirm_remove.dont_show"));
                        ui.separator();
                        ui.horizontal(|ui| {
                            if escape || ui.button(tr(lang, "dialog.confirm_remove.cancel")).clicked() {
                                keep = false;
                            }
                            let confirm = ui
                                .add(egui::Button::new(
                                    RichText::new(tr(lang, "dialog.confirm_remove.confirm")).color(theme::RED),
                                ))
                                .clicked()
                                || enter;
                            if !escape && confirm {
                                command = Some(Command::Remove {
                                    tab: *tab,
                                    link_ids: link_ids.clone(),
                                    package_ids: package_ids.clone(),
                                });
                                if *dont_show {
                                    save_skip_confirm = true;
                                }
                                clear_selection = true;
                                keep = false;
                            }
                        });
                    });
            }
            Dialog::CnlChoose { package, remember } => {
                let devices = self.state.devices.clone();
                let active_id = self.state.device_id.clone();
                egui::Window::new(tr(lang, "dialog.cnl.choose.title"))
                    .collapsible(false)
                    .resizable(false)
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .default_width(440.0)
                    .show(ctx, |ui| {
                        ui.label(tr(lang, "dialog.cnl.choose.message"));
                        ui.add_space(4.0);
                        if let Some(package_name) = &package.package {
                            ui.label(
                                RichText::new(format!("{}: {package_name}", tr(lang, "dialog.cnl.choose.package")))
                                    .strong(),
                            );
                        }
                        ui.label(
                            RichText::new(format!("{}: {}", tr(lang, "dialog.cnl.choose.links"), package.urls.len()))
                                .color(theme::MUTED),
                        );
                        ui.add_space(6.0);
                        ui.checkbox(remember, tr(lang, "dialog.cnl.choose.remember"));
                        ui.separator();
                        for device in &devices {
                            if ui.button(format!("{}  {}", icon::MONITOR, device.name)).clicked() {
                                command = Some(Command::AddLinksToDevice {
                                    device_id: device.id.clone(),
                                    req: add_links_from_cnl(package),
                                    origin: AddOrigin::ClickNLoad,
                                });
                                if *remember {
                                    save_cnl_default = Some(device.id.clone());
                                }
                                if active_id.as_deref() == Some(device.id.as_str()) {
                                    switch_to_grabber = true;
                                }
                                keep = false;
                            }
                        }
                        ui.separator();
                        if ui.button(tr(lang, "dialog.cnl.choose.cancel")).clicked() {
                            keep = false;
                        }
                    });
            }
            Dialog::CnlSettings { enabled, port, default_device, error } => {
                let devices = self.state.devices.clone();
                let status = if let Some(err) = &self.cnl_error {
                    (theme::RED, format!("{}: {err}", tr(lang, "dialog.cnl.error")))
                } else if self.cnl_server.is_some() && self.config.cnl_enabled {
                    (theme::GREEN, format!("{} 127.0.0.1:{}", tr(lang, "dialog.cnl.running"), self.config.cnl_port))
                } else {
                    (theme::MUTED, tr(lang, "dialog.cnl.stopped").to_string())
                };
                egui::Window::new(tr(lang, "dialog.cnl.settings.title"))
                    .collapsible(false)
                    .resizable(false)
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .default_width(520.0)
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(tr(lang, "dialog.cnl.status")).color(theme::MUTED));
                            ui.label(RichText::new(status.1.clone()).color(status.0).strong());
                        });
                        ui.add_space(4.0);
                        ui.checkbox(enabled, tr(lang, "dialog.cnl.enable"));
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(tr(lang, "dialog.cnl.port"));
                            let edit = ui.add(
                                egui::TextEdit::singleline(port)
                                    .desired_width(90.0)
                                    .hint_text(tr(lang, "dialog.cnl.port_hint")),
                            );
                            if edit.changed() && error.is_some() {
                                *error = None;
                            }
                        });
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(tr(lang, "dialog.cnl.default"));
                            let selected = default_device
                                .as_deref()
                                .and_then(|id| devices.iter().find(|d| d.id == id || d.name.eq_ignore_ascii_case(id)))
                                .map(|d| d.name.clone())
                                .unwrap_or_else(|| tr(lang, "dialog.cnl.auto").to_string());
                            egui::ComboBox::from_id_salt("cnl_default_device")
                                .selected_text(selected)
                                .width(260.0)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(default_device.is_none(), tr(lang, "dialog.cnl.auto"))
                                        .clicked()
                                    {
                                        *default_device = None;
                                        ui.close();
                                    }
                                    for device in &devices {
                                        let selected = default_device.as_deref() == Some(device.id.as_str());
                                        if ui
                                            .selectable_label(selected, format!("{} {}", icon::MONITOR, device.name))
                                            .clicked()
                                        {
                                            *default_device = Some(device.id.clone());
                                            ui.close();
                                        }
                                    }
                                });
                        });
                        ui.add_space(4.0);
                        ui.label(RichText::new(tr(lang, "dialog.cnl.note")).color(theme::MUTED).small());
                        if let Some(err) = error {
                            ui.colored_label(theme::RED, err);
                        }
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button(tr(lang, "dialog.rename.cancel")).clicked() {
                                keep = false;
                            }
                            if ui.button(tr(lang, "dialog.rename.save")).clicked() {
                                match port.trim().parse::<u16>() {
                                    Ok(value) if value >= 1024 => {
                                        cnl_settings_save = Some((*enabled, value, default_device.clone()));
                                        keep = false;
                                    }
                                    _ => *error = Some(tr(lang, "dialog.cnl.port_invalid").to_string()),
                                }
                            }
                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                keep = false;
                            }
                        });
                    });
            }
        }

        if save_skip_confirm {
            self.config.confirm_delete = false;
            if let Err(e) = self.config.save() {
                eprintln!("myjdowngui-rust: could not save config: {e}");
            }
        }
        if let Some(device_id) = save_cnl_default {
            self.config.cnl_default_device = Some(device_id);
            if let Err(e) = self.config.save() {
                eprintln!("myjdowngui-rust: could not save config: {e}");
            }
        }
        if let Some((enabled, port, default_device)) = cnl_settings_save {
            self.config.cnl_enabled = enabled;
            self.config.cnl_port = port;
            self.config.cnl_default_device = default_device;
            if let Err(e) = self.config.save() {
                eprintln!("myjdowngui-rust: could not save config: {e}");
            }
            self.restart_cnl(ctx);
            if let Some(err) = self.cnl_error.clone() {
                self.dialog = Some(Dialog::CnlSettings {
                    enabled: self.config.cnl_enabled,
                    port: self.config.cnl_port.to_string(),
                    default_device: self.config.cnl_default_device.clone(),
                    error: Some(format!("{}: {err}", tr(lang, "dialog.cnl.error"))),
                });
                keep = false;
            }
        }
        if clear_selection {
            self.selection.clear();
            self.anchor = None;
            self.package_props = None;
        }
        if let Some(command) = command {
            self.core.send(command);
            if switch_to_grabber {
                self.tab = Tab::Grabber;
                self.selection.clear();
                self.anchor = None;
            }
        }
        if keep {
            self.dialog = Some(dialog);
        }
    }
}

const ZOOM_PRESETS: &[u16] = &[75, 90, 100, 110, 125, 150, 175, 200];

/// Percentage dropdown used in the header menu, login card and device chooser.
pub(crate) fn zoom_combo(ui: &mut egui::Ui, current: u16, id_salt: &str) -> Option<u16> {
    let mut chosen = None;
    egui::ComboBox::from_id_salt(id_salt).selected_text(format!("{current}%")).width(78.0).show_ui(ui, |ui| {
        for &percent in ZOOM_PRESETS {
            if ui.selectable_label(current == percent, format!("{percent}%")).clicked() {
                chosen = Some(percent);
                ui.close();
            }
        }
    });
    chosen
}

/// Colour, icon, label and tooltip for the connection route: a direct
/// address when one answered, or the My.JDownloader relay as fallback.
pub(crate) struct SyncNote {
    text: &'static str,
    color: Color32,
}

/// Compact status note shown inline next to the "Idle"/"Downloading" state while
/// the view shows cached data or is still establishing the first sync.
fn sync_note(state: &CoreState, lang: Lang) -> Option<SyncNote> {
    if state.device_id.is_none() {
        None
    } else if state.from_cache {
        Some(SyncNote { text: tr(lang, "banner.cached"), color: theme::ACCENT })
    } else if state.connection == ConnectionStatus::Connecting {
        Some(SyncNote { text: tr(lang, "banner.syncing"), color: theme::ACCENT })
    } else {
        None
    }
}

fn route_indicator(lang: Lang, direct: Option<&str>) -> (&'static str, Color32, String, &'static str) {
    match direct {
        Some(address) => {
            let clean = address
                .strip_prefix("http://")
                .or_else(|| address.strip_prefix("https://"))
                .unwrap_or(address)
                .trim_end_matches('/');
            (
                icon::LIGHTNING,
                theme::GREEN,
                format!("{} · {clean}", tr(lang, "badge.direct")),
                tr(lang, "badge.direct_tip"),
            )
        }
        None => (icon::GLOBE, theme::YELLOW, tr(lang, "badge.relay").to_string(), tr(lang, "badge.relay_tip")),
    }
}

/// Extract downloadable links from arbitrary clipboard text.
fn extract_clipboard_links(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut links = Vec::new();
    for raw in text.split_whitespace() {
        let token = raw
            .trim_matches(|c: char| matches!(c, '"' | '\'' | '<' | '>' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';'))
            .trim_end_matches('.');
        if token.is_empty() {
            continue;
        }
        let lower = token.to_ascii_lowercase();
        let url = if lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("ftp://")
            || lower.starts_with("magnet:")
            || lower.starts_with("dlc://")
        {
            token.to_string()
        } else if lower.starts_with("www.") {
            format!("http://{token}")
        } else {
            continue;
        };
        if seen.insert(url.clone()) {
            links.push(url);
        }
    }
    links
}

fn focus_app(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
}

fn add_links_from_cnl(package: &CnlPackage) -> AddLinks {
    AddLinks {
        links: package.urls.join("\n"),
        package_name: package.package.clone().unwrap_or_default(),
        destination: String::new(),
        extract_password: package.passwords.first().cloned().unwrap_or_default(),
        download_password: String::new(),
        priority: "DEFAULT".to_string(),
        autostart: false,
    }
}

pub(crate) fn friendly_error(lang: Lang, text: &str) -> String {
    let upper = text.to_ascii_uppercase();
    if upper.contains("EMAIL_INVALID") {
        tr(lang, "error.email_invalid").to_string()
    } else if upper.contains("AUTH_FAILED") {
        tr(lang, "error.auth_failed").to_string()
    } else if upper.contains("OFFLINE") && !upper.contains("TIMEOUT") {
        tr(lang, "error.device_offline").to_string()
    } else if text.contains("No JDownloader device") {
        tr(lang, "error.no_device").to_string()
    } else if text == "JDownloader is not connected" {
        tr(lang, "error.not_connected").to_string()
    } else if upper.contains("TIMEOUT")
        || upper.contains("CONNECT")
        || upper.contains("DNS")
        || upper.contains("NETWORK")
    {
        tr(lang, "error.network").to_string()
    } else {
        text.to_string()
    }
}

pub(crate) fn row_enabled_effective(state: &CoreState, packages: &[jd_core::api::Package], row: &Row) -> bool {
    let pkg = &packages[row.package];
    match row.link {
        Some(i) => {
            let link = &pkg.links[i];
            state.overlay.enabled(link.uuid, link.is_enabled())
        }
        None => state.overlay.enabled(pkg.uuid, pkg.is_enabled()),
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.drain_states();
        let ctx = ui.ctx().clone();
        crate::scroll::apply(&ctx, &mut self.scroll_accel);
        self.poll_cnl(&ctx);
        self.poll_clipboard();
        if self.dialog.is_none() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.selection.clear();
            self.anchor = None;
        }
        let delete_pressed = self.dialog.is_none()
            && self.state.connection == ConnectionStatus::Connected
            && !ctx.egui_wants_keyboard_input()
            && !self.selection.is_empty()
            && ctx.input(|i| i.key_pressed(egui::Key::Delete));
        if delete_pressed {
            let tab = self.tab;
            self.ensure_rows(tab);
            let targets = self.selected_rows(tab);
            if !targets.is_empty() {
                let state = Arc::clone(&self.state);
                let packages = tab_packages(&state, tab);
                let (link_ids, package_ids) = collect_ids(packages, &targets);
                let count = targets.len();
                self.request_remove(tab, link_ids, package_ids, count);
            }
        }

        let busy = self.state.is_running()
            || self.state.pending_actions > 0
            || self.state.connection == ConnectionStatus::Connecting
            || self.state.from_cache
            || self.state.loading
            || self.login_submitted;
        if busy {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if self.config.clipboard_capture {
            ctx.request_repaint_after(Duration::from_millis(350));
        }

        if self.login_screen_needed() {
            self.show_login(ui);
        } else if self.state.connection == ConnectionStatus::ChoosingDevice {
            self.show_device_chooser(ui);
        } else {
            self.show_main(ui);
            self.show_dialog(&ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_path_shows_placeholder_only_with_subfolder_rule() {
        assert_eq!(pretty_package_path("/output/Primer", "Primer", true), "/output/<jd:packagename>");
        assert_eq!(pretty_package_path("/output/Primer/", "Primer", true), "/output/<jd:packagename>");
        assert_eq!(
            pretty_package_path("C:\\\\downloads\\\\Primer", "Primer", true),
            "C:\\\\downloads\\\\<jd:packagename>"
        );
        assert_eq!(pretty_package_path("/output/Primer", "Primer", false), "/output/Primer");
        assert_eq!(pretty_package_path("/output/Other", "Primer", true), "/output/Other");
        assert_eq!(pretty_package_path("/output/Primer", "", true), "/output/Primer");
    }

    #[test]
    fn clipboard_extracts_links_and_ignores_other_text() {
        let text =
            "mira esto: https://example.com/a, www.example.org/b\nmagnet:?xt=urn:btih:abc (https://example.com/a)";
        let links = extract_clipboard_links(text);
        assert_eq!(links, vec!["https://example.com/a", "http://www.example.org/b", "magnet:?xt=urn:btih:abc"]);
    }

    #[test]
    fn placeholder_resolves_to_package_name_before_sending() {
        assert_eq!(resolve_package_path("/output/<jd:packagename>", "Primer"), "/output/Primer");
        assert_eq!(resolve_package_path("/output/<jd:packagename>/sub", "Primer"), "/output/Primer/sub");
        assert_eq!(resolve_package_path("/output/Other", "Primer"), "/output/Other");
    }
}
