//! The state the core publishes to any front end, plus the optimistic
//! overlay that makes actions feel local while the device catches up.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::api::Snapshot;

pub const OVERLAY_TTL: Duration = Duration::from_secs(12);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionStatus {
    Disconnected,
    Connecting,
    /// Credentials accepted, but the account has no remembered device:
    /// the user has to pick one in the UI.
    ChoosingDevice,
    Connected,
    AuthFailed,
    Offline,
}

impl ConnectionStatus {
    pub fn key(self) -> &'static str {
        match self {
            ConnectionStatus::Disconnected => "conn.disconnected",
            ConnectionStatus::Connecting => "conn.connecting",
            ConnectionStatus::ChoosingDevice => "conn.choosing_device",
            ConnectionStatus::Connected => "conn.connected",
            ConnectionStatus::AuthFailed => "conn.auth_failed",
            ConnectionStatus::Offline => "conn.offline",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Notice {
    pub text: String,
    pub error: bool,
    pub at: Instant,
}

/// Local guesses for actions whose answer has not reached the next snapshot
/// yet. Entries are removed as soon as a snapshot confirms them, or when
/// they expire, whichever comes first.
#[derive(Debug, Clone, Default)]
pub struct Overlay {
    pub controller: Option<String>,
    pub enabled: HashMap<i64, bool>,
    pub renames: HashMap<i64, String>,
    pub hidden: HashSet<i64>,
    expires_at: Option<Instant>,
}

fn controller_matches(want: &str, base: &str) -> bool {
    match want {
        "RUNNING" => base == "RUNNING",
        "PAUSE" => base == "PAUSE",
        _ => !matches!(base, "RUNNING" | "PAUSE"),
    }
}

impl Overlay {
    fn touch(&mut self, now: Instant) {
        self.expires_at = Some(now + OVERLAY_TTL);
    }

    pub fn is_empty(&self) -> bool {
        self.controller.is_none() && self.enabled.is_empty() && self.renames.is_empty() && self.hidden.is_empty()
    }

    pub fn set_controller(&mut self, state: &str, now: Instant) {
        self.controller = Some(state.to_string());
        self.touch(now);
    }

    pub fn set_enabled(&mut self, ids: impl IntoIterator<Item = i64>, enabled: bool, now: Instant) {
        for id in ids {
            self.enabled.insert(id, enabled);
        }
        self.touch(now);
    }

    pub fn hide(&mut self, ids: impl IntoIterator<Item = i64>, now: Instant) {
        for id in ids {
            self.hidden.insert(id);
        }
        self.touch(now);
    }

    pub fn rename(&mut self, id: i64, name: String, now: Instant) {
        self.renames.insert(id, name);
        self.touch(now);
    }

    /// Drop every optimistic value; pending counters live elsewhere.
    pub fn clear_optimistic(&mut self) {
        self.controller = None;
        self.enabled.clear();
        self.renames.clear();
        self.hidden.clear();
        self.expires_at = None;
    }

    pub fn controller_state<'a>(&'a self, base: &'a str) -> &'a str {
        self.controller.as_deref().unwrap_or(base)
    }

    pub fn enabled(&self, uuid: i64, base: bool) -> bool {
        self.enabled.get(&uuid).copied().unwrap_or(base)
    }

    pub fn name<'a>(&'a self, uuid: i64, base: &'a str) -> &'a str {
        self.renames.get(&uuid).map(String::as_str).unwrap_or(base)
    }

    /// Confirm or expire guesses against a fresh base snapshot. Cheap when
    /// the overlay is empty, which is the common case.
    pub fn prune(&mut self, snap: &Snapshot, now: Instant) {
        if self.is_empty() {
            self.expires_at = None;
            return;
        }
        if self.expires_at.is_some_and(|e| now >= e) {
            self.clear_optimistic();
            return;
        }
        let mut base: HashMap<i64, (bool, &str)> = HashMap::new();
        for pkg in snap.downloads.iter().chain(snap.grabber.iter()) {
            base.insert(pkg.uuid, (pkg.is_enabled(), pkg.name.as_str()));
            for link in &pkg.links {
                base.insert(link.uuid, (link.is_enabled(), link.name.as_str()));
            }
        }
        if let Some(ctrl) = &self.controller
            && controller_matches(ctrl, &snap.state)
        {
            self.controller = None;
        }
        self.enabled.retain(|id, want| base.get(id).is_some_and(|(actual, _)| actual != want));
        self.renames.retain(|id, want| base.get(id).is_some_and(|(_, name)| *name != want));
        self.hidden.retain(|id| base.contains_key(id));
        if self.is_empty() {
            self.expires_at = None;
        }
    }
}

/// Per-part fetch errors of the last snapshot cycle. An empty field means
/// that part is healthy; the previous good data for it is kept meanwhile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnapshotIssues {
    pub downloads: Option<String>,
    pub grabber: Option<String>,
    pub links: Option<String>,
    pub status: Option<String>,
}

impl SnapshotIssues {
    pub fn any(&self) -> bool {
        self.downloads.is_some() || self.grabber.is_some() || self.links.is_some() || self.status.is_some()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// Answers to one-off queries that do not belong in the periodic snapshot.
#[derive(Debug, Clone)]
pub enum QueryResult {
    DownloadUrls {
        urls: Vec<String>,
    },
    PackageArchiveSettings {
        tab: crate::model::Tab,
        package_id: i64,
        has_archive: bool,
        archive_password: Option<String>,
        auto_extract: Option<bool>,
        folder_policy: Option<crate::api::FolderPolicy>,
    },
    FolderOptions {
        history: Vec<String>,
        roots: Vec<String>,
    },
    ConfigEntries {
        tag: String,
        entries: Vec<crate::api::ConfigEntry>,
    },
    Plugins {
        plugins: Vec<crate::api::Plugin>,
    },
    Extensions {
        extensions: Vec<crate::api::Extension>,
    },
    Accounts {
        accounts: Vec<crate::api::Account>,
    },
    BasicAuth {
        entries: Vec<crate::api::BasicAuth>,
    },
    About {
        about: Box<crate::api::About>,
    },
    LogCreated {
        id: Option<String>,
    },
}

#[derive(Debug, Clone)]
pub struct CoreState {
    pub revision: u64,
    pub connection: ConnectionStatus,
    /// Last transport/API error detail, when there is one.
    pub status_detail: Option<String>,
    pub devices: Vec<myjd::Device>,
    pub device_id: Option<String>,
    pub device_name: Option<String>,
    pub snapshot: Arc<Snapshot>,
    /// The snapshot currently shown came from disk and has not been
    /// refreshed from the device yet.
    pub from_cache: bool,
    pub events_live: bool,
    pub last_sync: Option<Instant>,
    /// Unix seconds of the last successful sync (or cache write).
    pub last_sync_unix: Option<u64>,
    pub overlay: Overlay,
    pub pending_actions: usize,
    pub notice: Option<Notice>,
    /// Fetch errors for individual parts of the list; other parts may still
    /// be fresh and usable.
    pub issues: SnapshotIssues,
    /// A snapshot or link fetch is currently in flight.
    pub loading: bool,
    /// Monotonic sequence for `query`; the UI handles each answer once.
    pub query_seq: u64,
    /// Last answer to a one-off query, if any.
    pub query: Option<QueryResult>,
    /// Bumped after settings-changing actions so the settings tab can reload.
    pub settings_rev: u64,
}

impl Default for CoreState {
    fn default() -> Self {
        Self {
            revision: 0,
            connection: ConnectionStatus::Disconnected,
            status_detail: None,
            devices: Vec::new(),
            device_id: None,
            device_name: None,
            snapshot: Arc::new(Snapshot::default()),
            from_cache: false,
            events_live: false,
            last_sync: None,
            last_sync_unix: None,
            overlay: Overlay::default(),
            pending_actions: 0,
            notice: None,
            issues: SnapshotIssues::default(),
            loading: false,
            query_seq: 0,
            query: None,
            settings_rev: 0,
        }
    }
}

impl CoreState {
    pub fn controller_state(&self) -> &str {
        self.overlay.controller_state(&self.snapshot.state)
    }

    pub fn is_running(&self) -> bool {
        matches!(self.controller_state(), "RUNNING" | "PAUSE")
    }

    pub fn is_paused(&self) -> bool {
        self.controller_state() == "PAUSE"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Link, Package};

    fn snapshot(state: &str, enabled: bool, name: &str) -> Snapshot {
        Snapshot {
            state: state.into(),
            downloads: vec![Package {
                uuid: 1,
                name: name.into(),
                enabled: Some(enabled),
                links: vec![Link { uuid: 2, name: "l".into(), enabled: Some(enabled), ..Default::default() }],
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn controller_guess_is_shown_until_snapshot_confirms_it() {
        let now = Instant::now();
        let mut o = Overlay::default();
        o.set_controller("PAUSE", now);
        assert_eq!(o.controller_state("RUNNING"), "PAUSE");
        o.prune(&snapshot("RUNNING", true, "a"), now);
        assert_eq!(o.controller, Some("PAUSE".into()));
        o.prune(&snapshot("PAUSE", true, "a"), now);
        assert_eq!(o.controller, None);
    }

    #[test]
    fn enabled_and_rename_are_confirmed_then_dropped() {
        let now = Instant::now();
        let mut o = Overlay::default();
        o.set_enabled([1, 2], false, now);
        o.rename(1, "renamed".into(), now);
        assert!(!o.enabled(1, true));
        assert_eq!(o.name(1, "a"), "renamed");
        o.prune(&snapshot("IDLE", true, "a"), now);
        assert!(o.enabled.contains_key(&1));
        assert!(o.enabled.contains_key(&2));
        assert!(o.renames.contains_key(&1));
        let mut s = snapshot("IDLE", true, "a");
        s.downloads[0].name = "renamed".into();
        s.downloads[0].enabled = Some(false);
        s.downloads[0].links[0].enabled = Some(false);
        o.prune(&s, now);
        assert!(o.is_empty(), "{o:?}");
    }

    #[test]
    fn hidden_row_disappears_until_it_is_gone_from_the_base() {
        let now = Instant::now();
        let mut o = Overlay::default();
        o.hide([1], now);
        o.prune(&snapshot("IDLE", true, "a"), now);
        assert!(o.hidden.contains(&1));
        let mut s = snapshot("IDLE", true, "a");
        s.downloads.clear();
        o.prune(&s, now);
        assert!(!o.hidden.contains(&1));
    }

    #[test]
    fn overlay_expires_if_nothing_confirms_it() {
        let now = Instant::now();
        let mut o = Overlay::default();
        o.set_controller("IDLE", now);
        o.prune(&snapshot("RUNNING", true, "a"), now + Duration::from_secs(13));
        assert!(o.is_empty());
    }
}
