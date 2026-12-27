//! Core worker: owns the device connection, publishes immutable state to the
//! UI and keeps network waits off the command loop.
//!
//! Snapshots are fetched by background tasks (one generation per device
//! choice) using cheap clones of the API client. Switching devices bumps the
//! generation, so results from the old machine are ignored and the new one
//! starts loading immediately instead of waiting for the old timeout.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use myjd::{Device, Error as MyJdError, MyJd};
use serde_json::Value;

use crate::api::{AddLinks, ArchiveToggle, CleanupAction, JdApi, Link, Package, Snapshot, Status};
use crate::cache::SnapshotStore;
use crate::model::Tab;
use crate::state::{ConnectionStatus, CoreState, Notice, QueryResult};

const CACHE_EVERY: Duration = Duration::from_secs(10);
const EVENT_WAKE_DEBOUNCE: Duration = Duration::from_millis(120);
/// Fetch the slow-changing status (stop mark, extraction, captchas) every
/// this many polls even without an event asking for it.
const STATUS_EVERY: u32 = 5;
/// If a poll task stops reporting for this long, abandon it and retry.
const POLL_WATCHDOG: Duration = Duration::from_secs(90);

#[derive(Debug, Clone)]
pub struct LoginRequest {
    pub email: String,
    pub password: String,
    /// Device id or name to pick; when absent or unknown the UI is asked to
    /// choose a device before anything is loaded.
    pub preferred_device: Option<String>,
    pub direct: bool,
    pub events: bool,
    /// Direct addresses JDownloader cannot report for itself, keyed by
    /// device id or name (for instance a Docker host).
    pub direct_addresses: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddOrigin {
    ClickNLoad,
    Clipboard,
}

#[derive(Debug, Clone)]
pub enum Command {
    Login(LoginRequest),
    Disconnect,
    SelectDevice(String),
    RefreshNow,
    Start,
    Stop,
    Pause(bool),
    SetEnabled {
        tab: Tab,
        link_ids: Vec<i64>,
        package_ids: Vec<i64>,
        enabled: bool,
    },
    Remove {
        tab: Tab,
        link_ids: Vec<i64>,
        package_ids: Vec<i64>,
    },
    RenamePackage {
        tab: Tab,
        package_id: i64,
        name: String,
    },
    RenameLink {
        tab: Tab,
        link_id: i64,
        name: String,
    },
    SetPriority {
        tab: Tab,
        link_ids: Vec<i64>,
        package_ids: Vec<i64>,
        priority: String,
    },
    ForceDownload {
        link_ids: Vec<i64>,
        package_ids: Vec<i64>,
    },
    Reset {
        link_ids: Vec<i64>,
        package_ids: Vec<i64>,
    },
    /// Add the LinkGrabber selection to the download list and start it.
    MoveToDownloads {
        link_ids: Vec<i64>,
        package_ids: Vec<i64>,
    },
    ClearGrabber,
    AddLinks(AddLinks),
    /// Add links to a specific device without switching the active one.
    AddLinksToDevice {
        device_id: String,
        req: AddLinks,
        origin: AddOrigin,
    },
    SkipCaptcha {
        id: i64,
    },
    /// Packages currently expanded in the UI. Their links are fetched and
    /// refreshed on their own; collapsed packages never need the whole list.
    SetExpanded {
        downloads: Vec<i64>,
        grabber: Vec<i64>,
    },
    DismissNotice,
    CheckOnlineStatus {
        tab: Tab,
        link_ids: Vec<i64>,
        package_ids: Vec<i64>,
    },
    SetDownloadDirectory {
        tab: Tab,
        directory: String,
        package_ids: Vec<i64>,
    },
    SetDownloadPassword {
        tab: Tab,
        link_ids: Vec<i64>,
        package_ids: Vec<i64>,
        password: String,
    },
    SetStopMark {
        link_id: i64,
    },
    RemoveStopMark,
    Resume {
        link_ids: Vec<i64>,
        package_ids: Vec<i64>,
    },
    MoveToNewPackage {
        tab: Tab,
        link_ids: Vec<i64>,
        package_ids: Vec<i64>,
        name: String,
        directory: String,
    },
    SplitByHoster {
        tab: Tab,
        link_ids: Vec<i64>,
        package_ids: Vec<i64>,
    },
    ExtractNow {
        link_ids: Vec<i64>,
        package_ids: Vec<i64>,
    },
    AddArchivePassword {
        password: String,
    },
    SetExtractionFolder {
        link_ids: Vec<i64>,
        package_ids: Vec<i64>,
        folder: String,
    },
    ToggleArchiveSetting {
        link_ids: Vec<i64>,
        package_ids: Vec<i64>,
        toggle: ArchiveToggle,
    },
    Cleanup {
        link_ids: Vec<i64>,
        package_ids: Vec<i64>,
        action: CleanupAction,
    },
    ShowDownloadUrls {
        tab: Tab,
        link_ids: Vec<i64>,
        package_ids: Vec<i64>,
    },
    MovePackages {
        tab: Tab,
        package_ids: Vec<i64>,
        after: i64,
    },
    MoveLinks {
        tab: Tab,
        link_ids: Vec<i64>,
        after: i64,
        package_id: i64,
    },
    SetComment {
        tab: Tab,
        link_ids: Vec<i64>,
        package_ids: Vec<i64>,
        all_package_links: bool,
        comment: String,
    },
    SetPackageArchivePassword {
        package_ids: Vec<i64>,
        password: String,
    },
    SetPackageAutoExtract {
        package_ids: Vec<i64>,
        enabled: bool,
    },
    ShowPackageArchiveSettings {
        tab: Tab,
        package_id: i64,
    },
    ShowFolderOptions,
    LoadConfig {
        tag: String,
        pattern: String,
    },
    LoadPlugins,
    LoadPluginConfig {
        class_name: String,
    },
    LoadExtensions,
    LoadAccounts,
    LoadBasicAuth,
    LoadAbout,
    CreateLog,
    SetConfig {
        interface: String,
        storage: String,
        key: String,
        value: Value,
    },
    SetPluginConfig {
        interface: String,
        display_name: String,
        key: String,
        value: Value,
    },
    AddAccount {
        hoster: String,
        username: String,
        password: String,
    },
    RemoveAccount {
        id: i64,
    },
    RefreshAccounts,
    AddBasicAuth {
        kind: String,
        hostmask: String,
        username: String,
        password: String,
    },
    RemoveBasicAuth {
        id: i64,
    },
    SetExtensionEnabled {
        id: String,
        enabled: bool,
    },
    InstallExtension {
        id: String,
    },
    RunUpdateCheck,
    UpdateAndRestart,
    RestartJd,
    ExitJd,
    ShutdownOs,
    HibernateOs,
    StandbyOs,
}

#[derive(Debug)]
enum EventMsg {
    Wake,
    Live(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Controller,
    Status,
    Downloads,
    Grabber,
    Links,
}

#[derive(Debug)]
struct TaskError {
    text: String,
    auth: bool,
}

#[derive(Debug)]
enum PollMsg {
    Controller { state: String, speed: i64, direct: Option<String> },
    Direct { direct: Option<String> },
    Status { status: Status },
    Packages { tab: Tab, packages: Vec<Package> },
    Links { tab: Tab, requested: Vec<i64>, links: Vec<Link> },
    Error { part: Part, error: String, auth: bool },
    Finished,
}

#[derive(Debug)]
enum WorkerMsg {
    User(Command),
    Events { generation: u64, msg: EventMsg },
    Poll { generation: u64, poll_id: u64, device_id: String, msg: PollMsg },
    Links { generation: u64, device_id: String, tab: Tab, requested: Vec<i64>, result: Result<Vec<Link>, TaskError> },
}

#[derive(Clone)]
pub struct CoreHandle {
    tx: Sender<WorkerMsg>,
}

impl CoreHandle {
    /// Start the core worker and return a handle plus the stream of states.
    /// `wake` is called after every publish (typically `egui::Context::request_repaint`).
    pub fn spawn(store: SnapshotStore, wake: Arc<dyn Fn() + Send + Sync>) -> (Self, Receiver<Arc<CoreState>>) {
        let (tx, rx) = mpsc::channel();
        let (state_tx, state_rx) = mpsc::channel();
        let events_gen = Arc::new(AtomicU64::new(0));
        let worker = Worker {
            tx: tx.clone(),
            state_tx,
            wake,
            store,
            state: CoreState::default(),
            revision: 0,
            api: None,
            credentials: None,
            settings: None,
            events_gen: Arc::clone(&events_gen),
            current_gen: 0,
            device: None,
            status: Status::default(),
            status_dirty: true,
            poll_count: 0,
            next_poll: None,
            fail_backoff: Duration::from_secs(2),
            last_cache_save: None,
            poll_in_flight: false,
            poll_again: false,
            poll_seq: 0,
            current_poll: None,
            expanded: [HashSet::new(), HashSet::new()],
            links_in_flight: HashSet::new(),
        };
        thread::Builder::new().name("jd-core".into()).spawn(move || worker.run(rx)).expect("spawn jd-core worker");
        (Self { tx }, state_rx)
    }

    pub fn send(&self, command: Command) {
        let _ = self.tx.send(WorkerMsg::User(command));
    }
}

struct LoginSettings {
    direct: bool,
    events: bool,
    extras: BTreeMap<String, Vec<String>>,
}

struct Worker {
    tx: Sender<WorkerMsg>,
    state_tx: Sender<Arc<CoreState>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    store: SnapshotStore,
    state: CoreState,
    revision: u64,
    api: Option<JdApi>,
    credentials: Option<(String, String)>,
    settings: Option<LoginSettings>,
    events_gen: Arc<AtomicU64>,
    current_gen: u64,
    device: Option<Device>,
    status: Status,
    status_dirty: bool,
    poll_count: u32,
    next_poll: Option<Instant>,
    fail_backoff: Duration,
    last_cache_save: Option<Instant>,
    poll_in_flight: bool,
    poll_again: bool,
    poll_seq: u64,
    current_poll: Option<u64>,
    expanded: [HashSet<i64>; 2],
    links_in_flight: HashSet<(Tab, i64)>,
}

fn tab_slice_mut(snapshot: &mut Snapshot, tab: Tab) -> &mut Vec<Package> {
    match tab {
        Tab::Downloads => &mut snapshot.downloads,
        Tab::Grabber => &mut snapshot.grabber,
    }
}

impl Worker {
    fn publish(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.state.revision = self.revision;
        let state = Arc::new(self.state.clone());
        let _ = self.state_tx.send(state);
        (self.wake)();
    }

    fn run(mut self, rx: Receiver<WorkerMsg>) {
        self.publish();
        loop {
            if self.next_poll.is_some() && (self.api.is_none() || self.device.is_none()) {
                self.next_poll = None;
            }
            if !self.poll_in_flight
                && self.next_poll.is_some_and(|at| Instant::now() >= at)
                && self.api.is_some()
                && self.device.is_some()
            {
                self.start_poll();
                continue;
            }
            let msg = if self.poll_in_flight {
                match rx.recv_timeout(POLL_WATCHDOG) {
                    Ok(msg) => Some(msg),
                    Err(RecvTimeoutError::Timeout) => {
                        self.poll_watchdog();
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => None,
                }
            } else {
                match self.next_poll {
                    Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                        Ok(msg) => Some(msg),
                        Err(RecvTimeoutError::Timeout) => continue,
                        Err(RecvTimeoutError::Disconnected) => None,
                    },
                    None => rx.recv().ok(),
                }
            };
            let Some(msg) = msg else { break };
            match msg {
                WorkerMsg::User(command) => self.handle_command(command),
                WorkerMsg::Events { generation, msg } => self.handle_event(generation, msg),
                WorkerMsg::Poll { generation, poll_id, device_id, msg } => {
                    self.handle_poll(generation, poll_id, &device_id, msg);
                }
                WorkerMsg::Links { generation, device_id, tab, requested, result } => {
                    self.handle_links(generation, &device_id, tab, requested, result);
                }
            }
        }
        self.save_cache_now();
    }

    fn handle_event(&mut self, generation: u64, msg: EventMsg) {
        if generation != self.current_gen {
            return;
        }
        match msg {
            EventMsg::Wake => {
                if self.api.is_some() {
                    // Events carry changes the periodic list poll does not:
                    // captchas, extraction queue, stop mark.
                    self.status_dirty = true;
                    self.request_poll_soon(EVENT_WAKE_DEBOUNCE);
                }
            }
            EventMsg::Live(live) => {
                if self.state.events_live != live {
                    self.state.events_live = live;
                    if !live && self.api.is_some() {
                        let fallback = if self.is_running() { Duration::from_secs(1) } else { Duration::from_secs(5) };
                        self.request_poll_soon(fallback);
                    }
                    self.publish();
                }
            }
        }
    }

    fn request_poll_soon(&mut self, delay: Duration) {
        if self.api.is_none() || self.device.is_none() {
            return;
        }
        if self.poll_in_flight {
            self.poll_again = true;
            return;
        }
        let at = Instant::now() + delay;
        self.next_poll = Some(self.next_poll.map_or(at, |current| current.min(at)));
    }

    fn is_running(&self) -> bool {
        self.state.is_running()
    }

    fn current_device_id(&self) -> Option<&str> {
        self.device.as_ref().map(|d| d.id.as_str())
    }

    fn handle_command(&mut self, command: Command) {
        match command {
            Command::Login(req) => self.login(req),
            Command::Disconnect => self.disconnect(),
            Command::SelectDevice(id) => self.select_device(&id),
            Command::RefreshNow => {
                if self.api.is_some() && self.device.is_some() {
                    if self.poll_in_flight {
                        self.poll_again = true;
                    } else {
                        self.next_poll = Some(Instant::now());
                    }
                }
            }
            Command::SetExpanded { downloads, grabber } => self.set_expanded(downloads, grabber),
            Command::DismissNotice => {
                self.state.notice = None;
                self.publish();
            }
            Command::ShowDownloadUrls { .. }
            | Command::ShowPackageArchiveSettings { .. }
            | Command::ShowFolderOptions
            | Command::LoadConfig { .. }
            | Command::LoadPlugins
            | Command::LoadPluginConfig { .. }
            | Command::LoadExtensions
            | Command::LoadAccounts
            | Command::LoadBasicAuth
            | Command::LoadAbout
            | Command::CreateLog => self.query(command),
            Command::AddLinksToDevice { device_id, req, origin } => self.add_links_to_device(device_id, req, origin),
            other => self.action(other),
        }
    }

    // --- connection -----------------------------------------------------

    fn reset_transient(&mut self) {
        self.events_gen.fetch_add(1, Ordering::SeqCst);
        self.current_gen = self.events_gen.load(Ordering::SeqCst);
        self.api = None;
        self.credentials = None;
        self.settings = None;
        self.device = None;
        self.status = Status::default();
        self.status_dirty = true;
        self.poll_count = 0;
        self.fail_backoff = Duration::from_secs(2);
        self.next_poll = None;
        self.last_cache_save = None;
        self.poll_in_flight = false;
        self.poll_again = false;
        self.current_poll = None;
        self.expanded = [HashSet::new(), HashSet::new()];
        self.links_in_flight.clear();
        self.state.loading = false;
        self.state.issues.clear();
        self.state.overlay.clear_optimistic();
        self.state.pending_actions = 0;
        self.state.events_live = false;
        self.state.last_sync = None;
        self.state.last_sync_unix = None;
    }

    fn reset_to_connecting(&mut self) {
        self.reset_transient();
        self.state.connection = ConnectionStatus::Connecting;
        self.state.status_detail = None;
        self.state.notice = None;
        self.state.devices.clear();
        self.state.device_id = None;
        self.state.device_name = None;
        self.state.snapshot = Arc::new(Snapshot::default());
        self.state.from_cache = false;
    }

    fn login(&mut self, req: LoginRequest) {
        self.reset_to_connecting();
        self.publish();

        let mut myjd = MyJd::new(&req.email, &req.password);
        if let Err(e) = myjd.connect() {
            self.login_failed(e);
            return;
        }
        let devices = match myjd.list_devices() {
            Ok(devices) => devices,
            Err(e) => {
                self.login_failed(e);
                return;
            }
        };
        if devices.is_empty() {
            self.state.connection = ConnectionStatus::Offline;
            self.state.status_detail = Some("No JDownloader device is connected to this account".into());
            self.set_notice("No JDownloader device is connected to this account", true);
            self.publish();
            return;
        }
        let settings = LoginSettings { direct: req.direct, events: req.events, extras: req.direct_addresses };
        self.credentials = Some((req.email, req.password));
        self.settings = Some(settings);
        self.state.devices = devices;

        let chosen = find_preferred_device(&self.state.devices, req.preferred_device.as_deref()).cloned();
        match chosen {
            Some(device) => {
                self.api = Some(JdApi::new(myjd, device.id.clone()));
                self.install_device(device);
            }
            None => {
                // Authenticated, but the user has not chosen a device yet
                // (first sign-in or the remembered one is gone).
                self.api = Some(JdApi::new(myjd, String::new()));
                self.state.connection = ConnectionStatus::ChoosingDevice;
                self.state.device_id = None;
                self.state.device_name = None;
                self.state.snapshot = Arc::new(Snapshot::default());
                self.state.from_cache = false;
                self.publish();
            }
        }
    }

    fn login_failed(&mut self, e: MyJdError) {
        let text = e.to_string();
        self.state.connection =
            if e.is_auth_failure() { ConnectionStatus::AuthFailed } else { ConnectionStatus::Offline };
        self.state.status_detail = Some(text.clone());
        self.state.notice = Some(Notice { text, error: true, at: Instant::now() });
        self.publish();
    }

    fn extras_for(&self, device: &Device) -> Vec<String> {
        let Some(settings) = &self.settings else { return Vec::new() };
        settings
            .extras
            .iter()
            .filter(|(key, _)| key.as_str() == device.id || key.eq_ignore_ascii_case(&device.name))
            .flat_map(|(_, addrs)| addrs.iter().cloned())
            .collect()
    }

    fn install_device(&mut self, device: Device) {
        self.events_gen.fetch_add(1, Ordering::SeqCst);
        self.current_gen = self.events_gen.load(Ordering::SeqCst);
        let generation = self.current_gen;
        self.device = Some(device.clone());
        self.poll_in_flight = false;
        self.poll_again = false;
        self.current_poll = None;
        self.expanded = [HashSet::new(), HashSet::new()];
        self.links_in_flight.clear();
        self.state.loading = false;
        self.state.issues.clear();

        let (direct, events, extras) = match &self.settings {
            Some(s) => (s.direct, s.events, self.extras_for(&device)),
            None => (true, true, Vec::new()),
        };
        if let Some(api) = self.api.as_mut() {
            api.set_device(device.id.clone());
            api.set_direct_config(direct, extras.clone());
        }

        self.status = Status::default();
        self.status_dirty = true;
        self.poll_count = 0;
        self.fail_backoff = Duration::from_secs(2);
        self.last_cache_save = None;

        self.state.device_id = Some(device.id.clone());
        self.state.device_name = Some(device.name.clone());
        self.state.from_cache = false;
        self.state.events_live = false;
        self.state.last_sync = None;
        self.state.last_sync_unix = None;
        self.state.overlay.clear_optimistic();
        self.state.pending_actions = 0;
        self.state.notice = None;
        self.state.status_detail = None;
        self.state.connection = ConnectionStatus::Connecting;
        self.state.snapshot = Arc::new(Snapshot::default());

        if let Some(mut loaded) = self.store.load(&device.id) {
            for pkg in loaded.snapshot.downloads.iter_mut().chain(loaded.snapshot.grabber.iter_mut()) {
                if !pkg.links.is_empty() {
                    pkg.links_loaded = true;
                }
            }
            self.state.snapshot = Arc::new(loaded.snapshot);
            self.state.from_cache = true;
            self.state.last_sync_unix = Some(loaded.saved_at);
        }

        self.next_poll = Some(Instant::now());
        self.publish();

        if events && let Some(credentials) = self.credentials.clone() {
            spawn_event_listener(
                self.tx.clone(),
                generation,
                Arc::clone(&self.events_gen),
                credentials,
                device,
                direct,
                extras,
            );
        }
    }

    fn select_device(&mut self, id: &str) {
        if self.api.is_none() {
            return;
        }
        let Some(device) = self.state.devices.iter().find(|d| d.id == id || d.name.eq_ignore_ascii_case(id)).cloned()
        else {
            return;
        };
        if self.device.as_ref().is_some_and(|d| d.id == device.id)
            && self.state.connection != ConnectionStatus::ChoosingDevice
        {
            return;
        }
        // Keep the last known state of the machine we are leaving.
        self.save_cache_now();
        self.install_device(device);
    }

    fn disconnect(&mut self) {
        self.save_cache_now();
        self.reset_transient();
        self.state.connection = ConnectionStatus::Disconnected;
        self.state.status_detail = None;
        self.state.devices.clear();
        self.state.device_id = None;
        self.state.device_name = None;
        self.state.snapshot = Arc::new(Snapshot::default());
        self.state.from_cache = false;
        self.state.notice = None;
        self.publish();
    }

    fn auth_lost(&mut self, text: String) {
        self.reset_transient();
        self.state.connection = ConnectionStatus::AuthFailed;
        self.state.status_detail = Some(text.clone());
        self.state.notice = Some(Notice { text, error: true, at: Instant::now() });
        self.publish();
    }

    // --- expansion and link tasks --------------------------------------

    fn set_expanded(&mut self, downloads: Vec<i64>, grabber: Vec<i64>) {
        for (idx, tab, ids) in [(0, Tab::Downloads, downloads), (1, Tab::Grabber, grabber)] {
            let new_set: HashSet<i64> = ids.into_iter().collect();
            let added: Vec<i64> = new_set.difference(&self.expanded[idx]).copied().collect();
            self.expanded[idx] = new_set;
            if !added.is_empty() {
                self.spawn_link_task(tab, added);
            }
        }
    }

    fn spawn_link_task(&mut self, tab: Tab, ids: Vec<i64>) {
        let (Some(api), Some(device)) = (self.api.clone(), self.device.clone()) else { return };
        let ids: Vec<i64> = ids.into_iter().filter(|id| self.links_in_flight.insert((tab, *id))).collect();
        if ids.is_empty() {
            return;
        }
        let generation = self.current_gen;
        let tx = self.tx.clone();
        let device_id = device.id;
        let requested = ids.clone();
        let spawned = thread::Builder::new().name(format!("jd-links-{generation}")).spawn(move || {
            let mut api = api;
            let result = match tab {
                Tab::Downloads => api.download_links(&ids),
                Tab::Grabber => api.grabber_links(&ids),
            }
            .map_err(classify_error);
            let _ = tx.send(WorkerMsg::Links { generation, device_id, tab, requested: ids, result });
        });
        if let Err(e) = spawned {
            for id in requested {
                self.links_in_flight.remove(&(tab, id));
            }
            self.state.issues.links = Some(format!("could not start link task: {e}"));
            self.publish();
        }
    }

    fn handle_links(
        &mut self,
        generation: u64,
        device_id: &str,
        tab: Tab,
        requested: Vec<i64>,
        result: Result<Vec<Link>, TaskError>,
    ) {
        if generation != self.current_gen || self.current_device_id() != Some(device_id) {
            return;
        }
        for id in &requested {
            self.links_in_flight.remove(&(tab, *id));
        }
        match result {
            Ok(links) => {
                self.apply_links(tab, &requested, links);
            }
            Err(e) => {
                if e.auth {
                    self.auth_lost(e.text);
                } else {
                    self.state.issues.links = Some(e.text);
                    self.publish();
                }
            }
        }
    }

    // --- polling --------------------------------------------------------

    fn start_poll(&mut self) {
        let (Some(api), Some(device)) = (self.api.clone(), self.device.clone()) else {
            self.next_poll = None;
            return;
        };
        let fetch_status = self.status_dirty || self.poll_count.is_multiple_of(STATUS_EVERY);
        self.poll_count = self.poll_count.wrapping_add(1);
        self.poll_seq = self.poll_seq.wrapping_add(1);
        let poll_id = self.poll_seq;
        self.current_poll = Some(poll_id);
        self.poll_in_flight = true;
        self.poll_again = false;
        self.next_poll = None;
        self.state.loading = true;
        self.publish();

        let generation = self.current_gen;
        let tx = self.tx.clone();
        let device_id = device.id;
        let expanded = [
            self.expanded[0].iter().copied().collect::<Vec<_>>(),
            self.expanded[1].iter().copied().collect::<Vec<_>>(),
        ];
        let spawned = thread::Builder::new()
            .name(format!("jd-poll-{generation}"))
            .spawn(move || spawn_poll(tx, generation, poll_id, device_id, api, expanded, fetch_status));
        if let Err(e) = spawned {
            self.poll_in_flight = false;
            self.current_poll = None;
            self.state.loading = false;
            let delay = self.fail_backoff;
            self.fail_backoff = (self.fail_backoff * 2).min(Duration::from_secs(20));
            self.next_poll = Some(Instant::now() + delay);
            self.state.connection = ConnectionStatus::Offline;
            self.state.status_detail = Some(format!("could not start poll task: {e}"));
            self.publish();
        }
    }

    fn poll_watchdog(&mut self) {
        self.current_poll = None;
        self.poll_in_flight = false;
        self.poll_again = false;
        self.state.loading = false;
        self.state.connection = ConnectionStatus::Offline;
        self.state.status_detail = Some("snapshot timed out".into());
        let delay = self.fail_backoff;
        self.fail_backoff = (self.fail_backoff * 2).min(Duration::from_secs(20));
        self.next_poll = Some(Instant::now() + delay);
        self.publish();
    }

    fn handle_poll(&mut self, generation: u64, poll_id: u64, device_id: &str, msg: PollMsg) {
        if generation != self.current_gen
            || self.current_device_id() != Some(device_id)
            || self.current_poll != Some(poll_id)
        {
            return;
        }
        match msg {
            PollMsg::Controller { state, speed, direct } => {
                if !self.poll_in_flight {
                    return;
                }
                self.fail_backoff = Duration::from_secs(2);
                self.state.connection = ConnectionStatus::Connected;
                self.state.status_detail = None;
                let now = Instant::now();
                let snapshot = Arc::make_mut(&mut self.state.snapshot);
                snapshot.state = state;
                snapshot.speed = speed;
                snapshot.direct = direct;
                snapshot.taken = Some(now);
                self.state.overlay.prune(snapshot, now);
                self.state.last_sync = Some(now);
                self.state.last_sync_unix = Some(unix_now());
                self.publish();
            }
            PollMsg::Direct { direct } => {
                if !self.poll_in_flight {
                    return;
                }
                let snapshot = Arc::make_mut(&mut self.state.snapshot);
                if snapshot.direct != direct {
                    snapshot.direct = direct;
                    self.publish();
                }
            }
            PollMsg::Status { status } => {
                if !self.poll_in_flight {
                    return;
                }
                self.status = status.clone();
                self.status_dirty = false;
                self.state.issues.status = None;
                let snapshot = Arc::make_mut(&mut self.state.snapshot);
                snapshot.stop_mark = status.stop_mark;
                snapshot.collecting = status.collecting;
                snapshot.extracting = status.extracting;
                snapshot.captchas = status.captchas;
                self.publish();
            }
            PollMsg::Packages { tab, packages } => {
                if !self.poll_in_flight {
                    return;
                }
                self.apply_packages(tab, packages);
            }
            PollMsg::Links { tab, requested, links } => {
                if !self.poll_in_flight {
                    return;
                }
                self.apply_links(tab, &requested, links);
            }
            PollMsg::Error { part, error, auth } => {
                if !self.poll_in_flight {
                    return;
                }
                if auth {
                    self.auth_lost(error);
                    return;
                }
                match part {
                    Part::Controller => {
                        self.state.connection = ConnectionStatus::Offline;
                        self.state.status_detail = Some(error);
                    }
                    Part::Status => {
                        self.state.issues.status = Some(error);
                    }
                    Part::Downloads => {
                        self.state.issues.downloads = Some(error);
                    }
                    Part::Grabber => {
                        self.state.issues.grabber = Some(error);
                    }
                    Part::Links => {
                        self.state.issues.links = Some(error);
                    }
                }
                self.publish();
            }
            PollMsg::Finished => {
                self.current_poll = None;
                self.poll_in_flight = false;
                self.state.loading = false;
                let now = Instant::now();
                if self.state.connection == ConnectionStatus::Offline {
                    let delay = self.fail_backoff;
                    self.fail_backoff = (self.fail_backoff * 2).min(Duration::from_secs(20));
                    self.next_poll = Some(now + delay);
                } else if self.poll_again {
                    self.poll_again = false;
                    self.next_poll = Some(now + EVENT_WAKE_DEBOUNCE);
                } else {
                    self.schedule_next_poll();
                }
                self.maybe_save_cache();
                self.publish();
            }
        }
    }

    fn apply_packages(&mut self, tab: Tab, packages: Vec<Package>) {
        let snapshot = Arc::make_mut(&mut self.state.snapshot);
        let old = std::mem::take(tab_slice_mut(snapshot, tab));
        let mut old_by_id: HashMap<i64, Package> = old.into_iter().map(|p| (p.uuid, p)).collect();
        let mut merged = packages;
        for pkg in &mut merged {
            if let Some(mut previous) = old_by_id.remove(&pkg.uuid)
                && (previous.links_loaded || !previous.links.is_empty())
            {
                pkg.links = std::mem::take(&mut previous.links);
                pkg.links_loaded = true;
            }
        }
        *tab_slice_mut(snapshot, tab) = merged;
        self.state.from_cache = false;
        match tab {
            Tab::Downloads => self.state.issues.downloads = None,
            Tab::Grabber => self.state.issues.grabber = None,
        }
        self.state.overlay.prune(snapshot, Instant::now());
        self.publish();
    }

    fn apply_links(&mut self, tab: Tab, requested: &[i64], links: Vec<Link>) {
        let snapshot = Arc::make_mut(&mut self.state.snapshot);
        let mut by_package: HashMap<i64, Vec<Link>> = HashMap::new();
        for link in links {
            by_package.entry(link.package_uuid).or_default().push(link);
        }
        let requested: HashSet<i64> = requested.iter().copied().collect();
        let packages = tab_slice_mut(snapshot, tab);
        for pkg in packages.iter_mut() {
            if requested.contains(&pkg.uuid) {
                pkg.links = by_package.remove(&pkg.uuid).unwrap_or_default();
                pkg.links_loaded = true;
            }
        }
        self.state.issues.links = None;
        self.maybe_save_cache();
        self.publish();
    }

    fn schedule_next_poll(&mut self) {
        let running = matches!(self.state.controller_state(), "RUNNING" | "PAUSE");
        let events = self.state.events_live && self.settings.as_ref().is_some_and(|s| s.events);
        let interval = if events {
            if running { Duration::from_secs(1) } else { Duration::from_secs(30) }
        } else if running {
            Duration::from_secs(1)
        } else {
            Duration::from_secs(5)
        };
        self.next_poll = Some(Instant::now() + interval);
    }

    fn maybe_save_cache(&mut self) {
        let due = self.last_cache_save.is_none_or(|at| at.elapsed() >= CACHE_EVERY);
        if !due {
            return;
        }
        if self.save_cache_now() {
            self.last_cache_save = Some(Instant::now());
        }
    }

    fn save_cache_now(&mut self) -> bool {
        let (Some(device), Some(_)) = (&self.device, &self.api) else { return false };
        match self.store.save(&device.id, &self.state.snapshot) {
            Ok(()) => true,
            Err(e) => {
                eprintln!("myjdowngui-rust: could not write snapshot cache: {e}");
                false
            }
        }
    }

    // --- actions --------------------------------------------------------

    fn action(&mut self, command: Command) {
        if self.api.is_none() || self.state.connection != ConnectionStatus::Connected {
            self.set_notice("JDownloader is not connected", true);
            self.publish();
            return;
        }
        self.apply_optimistic(&command);
        self.state.pending_actions = self.state.pending_actions.wrapping_add(1);
        self.publish();

        let result = perform(self.api.as_mut().expect("checked above"), &command);
        self.state.pending_actions = self.state.pending_actions.saturating_sub(1);

        match result {
            Ok(()) => {
                self.state.notice = None;
                if touches_settings(&command) {
                    self.state.settings_rev = self.state.settings_rev.wrapping_add(1);
                }
                self.status_dirty = true;
                self.publish();
                if self.poll_in_flight {
                    self.poll_again = true;
                } else {
                    self.next_poll = Some(Instant::now());
                }
            }
            Err(e) if is_auth_error(&e) => self.auth_lost(e.to_string()),
            Err(e) => {
                let text = e.to_string();
                self.state.overlay.clear_optimistic();
                self.state.status_detail = Some(text.clone());
                self.state.notice = Some(Notice { text, error: true, at: Instant::now() });
                self.publish();
                if self.poll_in_flight {
                    self.poll_again = true;
                } else {
                    self.next_poll = Some(Instant::now());
                }
            }
        }
    }

    /// Add a Click'N'Load package to a specific device. The active device is
    /// used directly; another device gets a short-lived session of its own so
    /// the visible device and its direct route are left untouched.
    fn add_links_to_device(&mut self, device_id: String, req: AddLinks, origin: AddOrigin) {
        if self.api.is_none() || self.state.connection != ConnectionStatus::Connected {
            self.set_notice("JDownloader is not connected", true);
            self.publish();
            return;
        }
        self.state.pending_actions = self.state.pending_actions.wrapping_add(1);
        self.publish();

        let active = self.device.as_ref().is_some_and(|device| device.id == device_id);
        let result = if active {
            self.api.as_mut().expect("checked above").add_links(&req)
        } else if let Some((email, password)) = self.credentials.clone() {
            let mut myjd = MyJd::new(&email, &password);
            myjd.connect().and_then(|()| JdApi::new(myjd, device_id.clone()).add_links(&req))
        } else {
            Err(MyJdError::NotConnected)
        };
        self.state.pending_actions = self.state.pending_actions.saturating_sub(1);

        match result {
            Ok(()) => {
                let name = self
                    .state
                    .devices
                    .iter()
                    .find(|device| device.id == device_id)
                    .map(|device| device.name.clone())
                    .unwrap_or(device_id);
                let count = req.links.split_whitespace().count();
                let label = match origin {
                    AddOrigin::ClickNLoad => "Click'N'Load",
                    AddOrigin::Clipboard => "Clipboard",
                };
                self.state.notice = Some(Notice {
                    text: format!("{label}: {count} link(s) added to {name}"),
                    error: false,
                    at: Instant::now(),
                });
                self.status_dirty = true;
                self.publish();
                if active {
                    if self.poll_in_flight {
                        self.poll_again = true;
                    } else {
                        self.next_poll = Some(Instant::now());
                    }
                }
            }
            Err(e) if is_auth_error(&e) => self.auth_lost(e.to_string()),
            Err(e) => {
                let text = e.to_string();
                self.state.overlay.clear_optimistic();
                self.state.status_detail = Some(text.clone());
                self.state.notice = Some(Notice { text, error: true, at: Instant::now() });
                self.publish();
                if self.poll_in_flight {
                    self.poll_again = true;
                } else {
                    self.next_poll = Some(Instant::now());
                }
            }
        }
    }

    /// Run a read-only command whose result is published in `CoreState::query`.
    fn query(&mut self, command: Command) {
        if self.api.is_none() || self.state.connection != ConnectionStatus::Connected {
            self.set_notice("JDownloader is not connected", true);
            self.publish();
            return;
        }
        self.state.pending_actions = self.state.pending_actions.wrapping_add(1);
        self.publish();

        let result = perform_query(self.api.as_mut().expect("checked above"), &command);
        self.state.pending_actions = self.state.pending_actions.saturating_sub(1);

        match result {
            Ok(response) => {
                self.state.notice = None;
                self.state.query = Some(response);
                self.state.query_seq = self.state.query_seq.wrapping_add(1);
                self.publish();
            }
            Err(e) if is_auth_error(&e) => self.auth_lost(e.to_string()),
            Err(e) => {
                let text = e.to_string();
                self.state.status_detail = Some(text.clone());
                self.state.notice = Some(Notice { text, error: true, at: Instant::now() });
                self.publish();
            }
        }
    }

    fn apply_optimistic(&mut self, command: &Command) {
        let now = Instant::now();
        let overlay = &mut self.state.overlay;
        match command {
            Command::Start => overlay.set_controller("RUNNING", now),
            Command::Stop => overlay.set_controller("IDLE", now),
            Command::Pause(paused) => overlay.set_controller(if *paused { "PAUSE" } else { "RUNNING" }, now),
            Command::SetEnabled { link_ids, package_ids, enabled, .. } => {
                overlay.set_enabled(link_ids.iter().chain(package_ids.iter()).copied(), *enabled, now);
            }
            Command::Remove { link_ids, package_ids, .. } => {
                overlay.hide(link_ids.iter().chain(package_ids.iter()).copied(), now);
            }
            Command::RenamePackage { package_id, name, .. } => overlay.rename(*package_id, name.clone(), now),
            Command::RenameLink { link_id, name, .. } => overlay.rename(*link_id, name.clone(), now),
            _ => {}
        }
    }

    fn set_notice(&mut self, text: impl Into<String>, error: bool) {
        self.state.notice = Some(Notice { text: text.into(), error, at: Instant::now() });
    }
}

fn perform(api: &mut JdApi, command: &Command) -> myjd::Result<()> {
    match command {
        Command::Start => api.start(),
        Command::Stop => api.stop(),
        Command::Pause(paused) => api.pause(*paused),
        Command::SetEnabled { tab, link_ids, package_ids, enabled } => {
            api.set_enabled(*enabled, link_ids, package_ids, tab.is_grabber())
        }
        Command::Remove { tab, link_ids, package_ids } => api.remove(link_ids, package_ids, tab.is_grabber()),
        Command::RenamePackage { tab, package_id, name } => api.rename_package(*package_id, name, tab.is_grabber()),
        Command::RenameLink { tab, link_id, name } => api.rename_link(*link_id, name, tab.is_grabber()),
        Command::SetPriority { tab, link_ids, package_ids, priority } => {
            api.set_priority(priority, link_ids, package_ids, tab.is_grabber())
        }
        Command::ForceDownload { link_ids, package_ids } => api.force_download(link_ids, package_ids),
        Command::Reset { link_ids, package_ids } => api.reset(link_ids, package_ids),
        Command::MoveToDownloads { link_ids, package_ids } => {
            api.move_to_downloads(link_ids, package_ids)?;
            api.start()
        }
        Command::ClearGrabber => api.clear_grabber(),
        Command::AddLinks(req) => api.add_links(req),
        Command::SkipCaptcha { id } => api.skip_captcha(*id),
        Command::CheckOnlineStatus { tab, link_ids, package_ids } => {
            api.check_online_status(link_ids, package_ids, tab.is_grabber())
        }
        Command::SetDownloadDirectory { tab, directory, package_ids } => {
            api.set_download_directory(directory, package_ids, tab.is_grabber())
        }
        Command::SetDownloadPassword { tab, link_ids, package_ids, password } => {
            api.set_download_password(link_ids, package_ids, password, tab.is_grabber())
        }
        Command::SetStopMark { link_id } => api.set_stop_mark(*link_id),
        Command::RemoveStopMark => api.remove_stop_mark(),
        Command::Resume { link_ids, package_ids } => api.resume(link_ids, package_ids),
        Command::MoveToNewPackage { tab, link_ids, package_ids, name, directory } => {
            api.move_to_new_package(link_ids, package_ids, name, directory, tab.is_grabber())
        }
        Command::SplitByHoster { tab, link_ids, package_ids } => {
            api.split_by_hoster(link_ids, package_ids, tab.is_grabber())
        }
        Command::ExtractNow { link_ids, package_ids } => api.extract_now(link_ids, package_ids),
        Command::AddArchivePassword { password } => api.add_archive_password(password),
        Command::SetExtractionFolder { link_ids, package_ids, folder } => {
            api.set_archive_extraction_folder(link_ids, package_ids, folder)
        }
        Command::ToggleArchiveSetting { link_ids, package_ids, toggle } => {
            api.toggle_archive_setting(link_ids, package_ids, *toggle)
        }
        Command::Cleanup { link_ids, package_ids, action } => api.cleanup(link_ids, package_ids, *action),
        Command::ShowDownloadUrls { .. } => Ok(()),
        Command::MovePackages { tab, package_ids, after } => api.move_packages(package_ids, *after, tab.is_grabber()),
        Command::MoveLinks { tab, link_ids, after, package_id } => {
            api.move_links(link_ids, *after, *package_id, tab.is_grabber())
        }
        Command::SetComment { tab, link_ids, package_ids, all_package_links, comment } => {
            api.set_comment(link_ids, package_ids, *all_package_links, comment, tab.is_grabber())
        }
        Command::SetPackageArchivePassword { package_ids, password } => {
            api.set_package_archive_password(package_ids, password)
        }
        Command::SetPackageAutoExtract { package_ids, enabled } => api.set_package_auto_extract(package_ids, *enabled),
        Command::SetConfig { interface, storage, key, value } => {
            let ok = api.config_set(interface, storage, key, value)?;
            if ok { Ok(()) } else { Err(MyJdError::Message("JDownloader rejected the setting value".into())) }
        }
        Command::SetPluginConfig { interface, display_name, key, value } => {
            api.set_plugin_config(interface, display_name, key, value)
        }
        Command::AddAccount { hoster, username, password } => api.add_account(hoster, username, password),
        Command::RemoveAccount { id } => api.remove_accounts(&[*id]),
        Command::RefreshAccounts => api.refresh_accounts(&[]),
        Command::AddBasicAuth { kind, hostmask, username, password } => {
            api.add_basic_auth(kind, hostmask, username, password)
        }
        Command::RemoveBasicAuth { id } => api.remove_basic_auth(&[*id]),
        Command::SetExtensionEnabled { id, enabled } => api.set_extension_enabled(id, *enabled),
        Command::InstallExtension { id } => api.install_extension(id),
        Command::RunUpdateCheck => api.run_update_check(),
        Command::UpdateAndRestart => api.update_and_restart(),
        Command::RestartJd => api.restart_jd(),
        Command::ExitJd => api.exit_jd(),
        Command::ShutdownOs => api.shutdown_os(),
        Command::HibernateOs => api.hibernate_os(),
        Command::StandbyOs => api.standby_os(),
        _ => Ok(()),
    }
}

fn touches_settings(command: &Command) -> bool {
    matches!(
        command,
        Command::AddAccount { .. }
            | Command::RemoveAccount { .. }
            | Command::RefreshAccounts
            | Command::AddBasicAuth { .. }
            | Command::RemoveBasicAuth { .. }
            | Command::SetExtensionEnabled { .. }
            | Command::InstallExtension { .. }
            | Command::RunUpdateCheck
            | Command::UpdateAndRestart
            | Command::RestartJd
            | Command::ExitJd
            | Command::ShutdownOs
            | Command::HibernateOs
            | Command::StandbyOs
    )
}

fn perform_query(api: &mut JdApi, command: &Command) -> myjd::Result<QueryResult> {
    match command {
        Command::ShowDownloadUrls { tab, link_ids, package_ids } => {
            let urls = api.download_urls(link_ids, package_ids, tab.is_grabber())?;
            Ok(QueryResult::DownloadUrls { urls })
        }
        Command::ShowPackageArchiveSettings { tab, package_id } => {
            let folder_policy = api.folder_policy().ok();
            let info = api.get_archive_info(&[], &[*package_id])?;
            let ids: Vec<String> = info.into_iter().filter_map(|a| a.archive_id).filter(|id| !id.is_empty()).collect();
            if ids.is_empty() {
                return Ok(QueryResult::PackageArchiveSettings {
                    tab: *tab,
                    package_id: *package_id,
                    has_archive: false,
                    archive_password: None,
                    auto_extract: None,
                    folder_policy,
                });
            }
            let settings = api.get_archive_settings(&ids)?;
            let archive_password =
                settings.iter().filter_map(|s| s.final_password.clone()).find(|password| !password.is_empty());
            let first_auto = settings.first().and_then(|s| s.auto_extract);
            let uniform_auto = settings.iter().all(|s| s.auto_extract == first_auto);
            let auto_extract = if uniform_auto { first_auto } else { None };
            Ok(QueryResult::PackageArchiveSettings {
                tab: *tab,
                package_id: *package_id,
                has_archive: true,
                archive_password,
                auto_extract,
                folder_policy,
            })
        }
        Command::ShowFolderOptions => {
            let history = api.folder_history().unwrap_or_default();
            let roots = api.storage_roots().unwrap_or_default().into_iter().filter_map(|root| root.path).collect();
            Ok(QueryResult::FolderOptions { history, roots })
        }
        Command::LoadConfig { tag, pattern } => {
            let entries = api.config_list(pattern)?;
            Ok(QueryResult::ConfigEntries { tag: tag.clone(), entries })
        }
        Command::LoadPlugins => Ok(QueryResult::Plugins { plugins: api.plugins()? }),
        Command::LoadPluginConfig { class_name } => Ok(QueryResult::ConfigEntries {
            tag: format!("plugin:{class_name}"),
            entries: api.plugin_config(class_name)?,
        }),
        Command::LoadExtensions => Ok(QueryResult::Extensions { extensions: api.extensions()? }),
        Command::LoadAccounts => Ok(QueryResult::Accounts { accounts: api.accounts()? }),
        Command::LoadBasicAuth => Ok(QueryResult::BasicAuth { entries: api.basic_auth_list()? }),
        Command::LoadAbout => Ok(QueryResult::About { about: Box::new(api.about()?) }),
        Command::CreateLog => Ok(QueryResult::LogCreated { id: api.create_log()? }),
        _ => Err(MyJdError::Message("unsupported query".to_string())),
    }
}

fn find_preferred_device<'a>(devices: &'a [Device], preferred: Option<&str>) -> Option<&'a Device> {
    let wanted = preferred?;
    devices.iter().find(|d| d.id == wanted).or_else(|| devices.iter().find(|d| d.name.eq_ignore_ascii_case(wanted)))
}

fn is_auth_error(e: &MyJdError) -> bool {
    e.is_auth_failure()
        || matches!(e, MyJdError::Api { kind, .. } if matches!(kind.as_str(), "TOKEN_INVALID" | "SESSION_EXPIRED"))
}

fn classify_error(e: MyJdError) -> TaskError {
    TaskError { auth: is_auth_error(&e), text: e.to_string() }
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

// --- background poll ---------------------------------------------------------

/// Routing fields every message of one poll task carries.
#[derive(Clone)]
struct PollRoute {
    tx: Sender<WorkerMsg>,
    generation: u64,
    poll_id: u64,
    device_id: String,
}

impl PollRoute {
    fn send(&self, msg: PollMsg) {
        let _ = self.tx.send(WorkerMsg::Poll {
            generation: self.generation,
            poll_id: self.poll_id,
            device_id: self.device_id.clone(),
            msg,
        });
    }
}

/// Fetch one coherent snapshot. The fast controller state/speed go first;
/// the slower lists and status then run in parallel, each reporting as soon
/// as it arrives so one slow list never hides the others.
fn spawn_poll(
    tx: Sender<WorkerMsg>,
    generation: u64,
    poll_id: u64,
    device_id: String,
    mut api: JdApi,
    expanded: [Vec<i64>; 2],
    fetch_status: bool,
) {
    let route = PollRoute { tx, generation, poll_id, device_id };

    // Ask for the controller state first: it is two small calls and lets
    // the UI show "connected" long before the lists arrive. The direct
    // probe can take a second or two and is only needed for the lists.
    let controller = (|| -> myjd::Result<(String, i64)> { Ok((api.state()?, api.speed()?)) })();
    match controller {
        Ok((state, speed)) => route.send(PollMsg::Controller { state, speed, direct: api.direct() }),
        Err(e) => {
            let auth = is_auth_error(&e);
            route.send(PollMsg::Error { part: Part::Controller, error: e.to_string(), auth });
            route.send(PollMsg::Finished);
            return;
        }
    }

    api.ensure_direct();
    route.send(PollMsg::Direct { direct: api.direct() });

    std::thread::scope(|scope| {
        if fetch_status {
            let route = route.clone();
            let mut api = api.clone();
            scope.spawn(move || {
                let msg = match api.status() {
                    Ok(status) => PollMsg::Status { status },
                    Err(e) => PollMsg::Error { part: Part::Status, error: e.to_string(), auth: is_auth_error(&e) },
                };
                route.send(msg);
            });
        }

        for (slot, tab, part) in [(0, Tab::Downloads, Part::Downloads), (1, Tab::Grabber, Part::Grabber)] {
            let route = route.clone();
            let api = api.clone();
            let ids = expanded[slot].clone();
            scope.spawn(move || fetch_list_phase(&route, tab, part, api, &ids));
        }
    });

    route.send(PollMsg::Direct { direct: api.direct() });
    route.send(PollMsg::Finished);
}

fn fetch_list_phase(route: &PollRoute, tab: Tab, part: Part, mut api: JdApi, expanded_ids: &[i64]) {
    let packages = match tab {
        Tab::Downloads => api.downloads_packages(),
        Tab::Grabber => api.grabber_packages(),
    };
    match packages {
        Ok(packages) => route.send(PollMsg::Packages { tab, packages }),
        Err(e) => {
            route.send(PollMsg::Error { part, error: e.to_string(), auth: is_auth_error(&e) });
            return;
        }
    }
    if expanded_ids.is_empty() {
        return;
    }
    let links = match tab {
        Tab::Downloads => api.download_links(expanded_ids),
        Tab::Grabber => api.grabber_links(expanded_ids),
    };
    match links {
        Ok(links) => route.send(PollMsg::Links { tab, requested: expanded_ids.to_vec(), links }),
        Err(e) => route.send(PollMsg::Error { part: Part::Links, error: e.to_string(), auth: is_auth_error(&e) }),
    }
}

// --- event listener ----------------------------------------------------------

/// Separate session for the device's event channel: `listen` blocks for up
/// to 25 seconds and must not hold the worker's session.
fn spawn_event_listener(
    tx: Sender<WorkerMsg>,
    generation: u64,
    generation_counter: Arc<AtomicU64>,
    credentials: (String, String),
    device: Device,
    direct: bool,
    extras: Vec<String>,
) {
    let spawned = thread::Builder::new().name(format!("jd-events-{generation}")).spawn(move || {
        let mut backoff = Duration::from_secs(2);
        let send = |msg: EventMsg| {
            let _ = tx.send(WorkerMsg::Events { generation, msg });
        };
        loop {
            if generation_counter.load(Ordering::SeqCst) != generation {
                break;
            }
            let mut myjd = MyJd::new(&credentials.0, &credentials.1);
            if myjd.connect().is_err() {
                send(EventMsg::Live(false));
                thread::sleep(backoff);
                backoff = (backoff * 2).min(Duration::from_secs(10));
                continue;
            }
            let mut api = JdApi::new(myjd, device.id.clone());
            api.set_direct_config(direct, extras.clone());
            api.ensure_direct();
            let subscription = match api.subscribe_events() {
                Ok(sub) => sub,
                Err(_) => {
                    send(EventMsg::Live(false));
                    thread::sleep(backoff);
                    backoff = (backoff * 2).min(Duration::from_secs(10));
                    continue;
                }
            };
            backoff = Duration::from_secs(2);
            send(EventMsg::Live(true));
            loop {
                if generation_counter.load(Ordering::SeqCst) != generation {
                    break;
                }
                match api.listen_events(subscription) {
                    Ok(events) => {
                        if !events.is_empty() {
                            send(EventMsg::Wake);
                        }
                    }
                    Err(_) => {
                        send(EventMsg::Live(false));
                        break;
                    }
                }
            }
            if generation_counter.load(Ordering::SeqCst) != generation {
                break;
            }
            thread::sleep(backoff);
        }
    });
    if let Err(e) = spawned {
        eprintln!("myjdowngui-rust: could not start event listener: {e}");
    }
}
