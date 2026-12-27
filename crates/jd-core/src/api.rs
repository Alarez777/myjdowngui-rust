//! JDownloader calls on one device, on top of the My.JDownloader transport.
//!
//! Field names follow the JDownloader API; `Option` marks what the device
//! only returns when asked for or when it has a value (a disabled link, for
//! instance, simply omits `enabled`).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

// Adapted from jdtui (https://github.com/rylos/jdtui), Copyright (c) 2026
// RyLoS, MIT License. See THIRD_PARTY.md.

use myjd::{Error, MyJd, Result};

pub type SharedApi = Arc<Mutex<JdApi>>;

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Package {
    pub uuid: i64,
    #[serde(default)]
    pub name: String,
    pub bytes_loaded: Option<i64>,
    pub bytes_total: Option<i64>,
    pub child_count: Option<i64>,
    pub comment: Option<String>,
    pub enabled: Option<bool>,
    pub eta: Option<i64>,
    pub finished: Option<bool>,
    pub priority: Option<String>,
    pub running: Option<bool>,
    pub save_to: Option<String>,
    pub speed: Option<i64>,
    pub status: Option<String>,
    pub hosts: Option<Vec<String>>,
    #[serde(alias = "onlineCount", alias = "availableOnlineCount")]
    pub available_online_count: Option<i64>,
    #[serde(alias = "offlineCount", alias = "availableOfflineCount")]
    pub available_offline_count: Option<i64>,
    #[serde(default)]
    pub links: Vec<Link>,
    /// Whether `links` holds the package's links (possibly none) or the
    /// list still has to be requested for this package.
    #[serde(default)]
    pub links_loaded: bool,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Link {
    pub uuid: i64,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "packageUUID")]
    pub package_uuid: i64,
    pub added_date: Option<i64>,
    pub availability: Option<String>,
    pub bytes_loaded: Option<i64>,
    pub bytes_total: Option<i64>,
    pub comment: Option<String>,
    pub enabled: Option<bool>,
    pub eta: Option<i64>,
    pub extraction_status: Option<String>,
    pub finished: Option<bool>,
    pub finished_date: Option<i64>,
    pub host: Option<String>,
    pub priority: Option<String>,
    /// The link offers several variants (video qualities, audio only…).
    pub variants: Option<bool>,
    /// The variant currently chosen, when the link has any.
    pub variant: Option<LinkVariant>,
    pub running: Option<bool>,
    /// The key of the icon JDownloader's own interface would draw. Mostly
    /// the hoster's, which says nothing, but `false` means it looked and
    /// the file is not there any more.
    #[serde(rename = "statusIconKey")]
    pub status_icon_key: Option<String>,
    /// The user told JDownloader to leave this link alone for now.
    pub skipped: Option<bool>,
    pub speed: Option<i64>,
    /// The sentence JDownloader wrote about this link, in the language it
    /// runs in — and, when something failed, a Java stack trace. Never a
    /// state: see `model::link_status`.
    pub status: Option<String>,
    pub url: Option<String>,
}

impl Package {
    pub fn is_enabled(&self) -> bool {
        self.enabled.unwrap_or(false)
    }
    pub fn is_finished(&self) -> bool {
        self.finished.unwrap_or(false)
    }
    pub fn is_running(&self) -> bool {
        self.running.unwrap_or(false)
    }
    pub fn progress(&self) -> f64 {
        if self.is_finished() {
            return 100.0;
        }
        match (self.bytes_loaded, self.bytes_total) {
            (Some(done), Some(total)) if total > 0 => (done as f64 / total as f64 * 100.0).min(100.0),
            _ => 0.0,
        }
    }
}

impl Link {
    /// JDownloader leaves `enabled` out when it is false (a `.rev` volume
    /// it added disabled has no `enabled` and no `status` at all), so a
    /// missing value means disabled.
    pub fn is_enabled(&self) -> bool {
        self.enabled.unwrap_or(false)
    }
    pub fn is_finished(&self) -> bool {
        self.finished.unwrap_or(false)
    }
    /// The file is gone from the hoster. JDownloader disables such a link,
    /// so without this it would read as merely disabled, like a `.rev` it
    /// chose not to download.
    pub fn is_offline(&self) -> bool {
        self.status_icon_key.as_deref() == Some("false")
            || self.availability.as_deref().is_some_and(|a| a.eq_ignore_ascii_case("OFFLINE"))
    }
    pub fn progress(&self) -> f64 {
        if self.is_finished() {
            return 100.0;
        }
        match (self.bytes_loaded, self.bytes_total) {
            (Some(done), Some(total)) if total > 0 => (done as f64 / total as f64 * 100.0).min(100.0),
            _ => 0.0,
        }
    }
}

/// What changes rarely, refreshed less often than the lists.
#[derive(Debug, Clone, Default)]
pub struct Status {
    pub stop_mark: Option<i64>,
    pub collecting: bool,
    pub extracting: Vec<ArchiveStatus>,
    pub captchas: Vec<CaptchaJob>,
}

/// Everything the interface shows, fetched in one round.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub state: String,
    /// Bytes per second, as the controller reports it: includes traffic
    /// the per-link figures miss (rar extraction aside).
    pub speed: i64,
    /// Uuid of the link or package downloads stop after, if set.
    pub stop_mark: Option<i64>,
    /// The Link Grabber is still crawling what was added.
    pub collecting: bool,
    /// Archives being extracted or queued for it.
    pub extracting: Vec<ArchiveStatus>,
    /// Captchas JDownloader is waiting on; nothing downloads from those
    /// hosters until someone solves them.
    pub captchas: Vec<CaptchaJob>,
    pub downloads: Vec<Package>,
    pub grabber: Vec<Package>,
    /// Address the calls went to directly, bypassing the relay, if any.
    pub direct: Option<String>,
    /// When the asking started. A snapshot begun before a change the app
    /// made shows the list as it was, and the app throws it away.
    pub taken: Option<Instant>,
}

impl Snapshot {
    /// The download controller is active, paused or not. States are those
    /// of JDownloader's DownloadWatchDog: IDLE, RUNNING, PAUSE, STOPPING,
    /// STOPPED_STATE.
    pub fn is_running(&self) -> bool {
        matches!(self.state.as_str(), "RUNNING" | "PAUSE")
    }

    pub fn is_paused(&self) -> bool {
        self.state == "PAUSE"
    }
}

/// What to do with the files of a package being removed, mirroring the
/// three choices the desktop GUI offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveMode {
    /// Take it off the list, leave the files where they are.
    ListOnly,
    /// Move the files to the system recycle bin.
    Recycle,
    /// Delete the files for good.
    DeleteFiles,
}

impl RemoveMode {
    pub fn as_str(self) -> &'static str {
        match self {
            RemoveMode::ListOnly => "REMOVE_LINKS_ONLY",
            RemoveMode::Recycle => "REMOVE_LINKS_AND_RECYCLE_FILES",
            RemoveMode::DeleteFiles => "REMOVE_LINKS_AND_DELETE_FILES",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            RemoveMode::ListOnly => "Remove from the list only",
            RemoveMode::Recycle => "Remove and move files to the recycle bin",
            RemoveMode::DeleteFiles => "Remove and delete files from disk",
        }
    }

    /// Whether it touches data on disk.
    pub fn touches_files(self) -> bool {
        self != RemoveMode::ListOnly
    }
}

/// How JDownloader places new packages: its default folder, and whether
/// the packagizer's "subfolder by package name" rule is on. Read from the
/// config, so the interface can say where files will go before adding.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderPolicy {
    pub default_folder: String,
    pub subfolder_by_package: bool,
}

/// A mount point on the JDownloader machine.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct StorageInfo {
    pub path: Option<String>,
    pub free: Option<i64>,
    pub size: Option<i64>,
}

/// What the machine running JDownloader says about itself.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    pub arch_string: Option<String>,
    pub docker: Option<bool>,
    pub headless: Option<bool>,
    pub heap_committed: Option<i64>,
    pub heap_max: Option<i64>,
    pub heap_used: Option<i64>,
    pub java_name: Option<String>,
    pub java_vendor: Option<String>,
    pub java_version_string: Option<String>,
    pub operating_system: Option<String>,
    pub os_family: Option<String>,
    pub os_string: Option<String>,
    pub snap: Option<bool>,
    /// Milliseconds since the epoch.
    pub startup_time_stamp: Option<i64>,
}

/// Everything the About panel shows, gathered in one round.
#[derive(Debug, Clone, Default)]
pub struct About {
    pub version: i64,
    pub core_revision: i64,
    /// Milliseconds JDownloader has been up.
    pub uptime: i64,
    pub system: SystemInfo,
    pub storage: Vec<StorageInfo>,
    pub update_available: bool,
    /// The address device calls go to, or `None` through the relay.
    pub direct: Option<String>,
}

/// One setting of JDownloader's advanced configuration, as `/config/list`
/// reports it. `value` and `default_value` are whatever the setting holds,
/// so they stay `Value`; `abstract_type` says how to edit it: BOOLEAN, INT,
/// LONG, STRING, ENUM, and a handful of shapes jdtui does not offer.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigEntry {
    pub interface_name: String,
    pub key: String,
    pub storage: Option<String>,
    pub abstract_type: Option<String>,
    /// The Java type. For an ENUM this is what `config_enum` takes.
    #[serde(rename = "type")]
    pub kind: Option<String>,
    /// The developers' own one-line description, in English whatever the
    /// language of the JDownloader.
    pub docs: Option<String>,
    pub value: Option<Value>,
    pub default_value: Option<Value>,
    #[serde(default)]
    pub enum_options: Vec<Vec<Option<String>>>,
    pub enum_label: Option<String>,
}

impl ConfigEntry {
    /// What `/config/get` and `/config/set` want as the storage argument:
    /// the literal string "null" when the setting has no named storage.
    pub fn storage_arg(&self) -> &str {
        self.storage.as_deref().unwrap_or("null")
    }
}

/// One choice of an ENUM setting. `label` is JDownloader's own wording,
/// translated into the language it runs in and often missing; the Options
/// panel does not use it, so that it can stay in one language. What matters
/// here is `name`, the constant the setting is written with.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct EnumOption {
    pub name: String,
    pub label: Option<String>,
}

/// One notification from the JDownloader event channel.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Event {
    pub eventid: String,
    pub publisher: String,
    #[serde(rename = "eventData")]
    pub event_data: Option<Value>,
}

/// One of the forms a link can be downloaded in, such as a video quality.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LinkVariant {
    pub id: Option<String>,
    pub name: Option<String>,
}

/// One archive in the extraction queue.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveStatus {
    pub archive_id: Option<String>,
    /// The archive without its volume suffix, `video.part01.rar` filed
    /// under `video`.
    pub archive_name: Option<String>,
    pub controller_id: Option<i64>,
    /// `RUNNING` or `QUEUED` while it is in the queue, `NA` otherwise.
    pub controller_status: Option<String>,
    /// The files the archive is made of, each `COMPLETE`, `INCOMPLETE` or
    /// `MISSING`. These are link names, which is how an archive in the
    /// queue is matched to the package it belongs to.
    #[serde(default)]
    pub states: BTreeMap<String, String>,
}

/// Per-archive extraction settings (`/extraction/getArchiveSettings`).
///
/// `None` means "use JDownloader's default"; fields marked with
/// `skip_serializing_if` are only sent when set, so a patch never touches
/// settings it does not mean to change.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_extract: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extract_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_password: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passwords: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remove_download_links_after_extraction: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remove_files_after_extraction: Option<bool>,
}

/// Per-archive boolean options exposed by the `Archive Settings` menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveToggle {
    AutoExtract,
    RemoveFilesAfterExtraction,
    RemoveDownloadLinksAfterExtraction,
}

/// Cleanup actions accepted by `/downloadsV2/cleanup`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanupAction {
    Disabled,
    Failed,
    Finished,
    Offline,
    Dupe,
}

impl CleanupAction {
    pub fn as_str(self) -> &'static str {
        match self {
            CleanupAction::Disabled => "DELETE_DISABLED",
            CleanupAction::Failed => "DELETE_FAILED",
            CleanupAction::Finished => "DELETE_FINISHED",
            CleanupAction::Offline => "DELETE_OFFLINE",
            CleanupAction::Dupe => "DELETE_DUPE",
        }
    }
}

/// A captcha JDownloader is waiting on.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptchaJob {
    pub id: i64,
    pub hoster: Option<String>,
    pub link: Option<i64>,
    pub created: Option<i64>,
    pub timeout: Option<i64>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub explain: Option<String>,
}

/// A premium (or free) account JDownloader knows about.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub uuid: i64,
    pub hostname: Option<String>,
    pub username: Option<String>,
    pub enabled: Option<bool>,
    pub valid: Option<bool>,
    pub valid_until: Option<i64>,
    pub traffic_left: Option<i64>,
    pub traffic_max: Option<i64>,
    pub error_type: Option<String>,
    pub error_string: Option<String>,
}

/// An installed or optional JDownloader extension from `/extensions/list`.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Extension {
    pub id: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub enabled: Option<bool>,
    pub installed: Option<bool>,
    pub icon_key: Option<String>,
    pub config_interface: Option<String>,
}

/// A plugin with its own settings from `/plugins/list`.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plugin {
    pub class_name: Option<String>,
    pub display_name: Option<String>,
    pub pattern: Option<String>,
    pub version: Option<String>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
}

/// HTTP/FTP basic authentication entry from `/accountsV2/listBasicAuth`.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BasicAuth {
    pub id: i64,
    pub hostmask: Option<String>,
    pub username: Option<String>,
    pub enabled: Option<bool>,
    pub created: Option<i64>,
    pub last_validated: Option<i64>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
}

/// The GUI's "add links" dialog, field by field.
#[derive(Debug, Clone, Default)]
pub struct AddLinks {
    pub links: String,
    pub package_name: String,
    pub destination: String,
    pub extract_password: String,
    pub download_password: String,
    pub priority: String,
    pub autostart: bool,
}

#[derive(Clone)]
pub struct JdApi {
    myjd: MyJd,
    device_id: String,
    /// When to look for a direct connection again; `None` right away.
    next_probe: Option<Instant>,
    /// How long the next fruitless probe will wait before trying again.
    probe_wait: Duration,
    /// Whether to look for a direct connection at all.
    direct_enabled: bool,
    /// Addresses to try besides those JDownloader reports; they belong to
    /// the current device only, so `set_device` drops them.
    direct_extra: Vec<String>,
}

/// How long a direct address gets to answer a ping.
const PROBE_TIMEOUT: Duration = Duration::from_millis(1000);
/// How long to stay on the relay after the first probe that finds nothing.
/// A direct route usually goes missing for a moment — the JDownloader is
/// restarting, the wifi hiccuped — and five minutes of relay for a blip
/// that lasted two seconds is a poor trade.
const PROBE_FIRST_RETRY: Duration = Duration::from_secs(15);
/// The ceiling that waiting doubles up to, for a JDownloader that is
/// genuinely somewhere else. Each probe asks the device for its addresses
/// and then pings them, so this is not free.
const PROBE_RETRY: Duration = Duration::from_secs(300);
/// Reading settings walks JDownloader's whole configuration on the device
/// side and takes far longer than a list call, especially over the relay.
const CONFIG_TIMEOUT: Duration = Duration::from_secs(30);

/// `host:port` as given in the config, with a scheme if it has none.
fn base_url(address: &str) -> String {
    let a = address.trim().trim_end_matches('/');
    if a.contains("://") { a.to_string() } else { format!("http://{a}") }
}

fn opt(s: &str) -> Value {
    if s.trim().is_empty() { Value::Null } else { Value::String(s.trim().to_string()) }
}

impl JdApi {
    pub fn new(myjd: MyJd, device_id: String) -> Self {
        Self {
            myjd,
            device_id,
            next_probe: None,
            probe_wait: PROBE_FIRST_RETRY,
            direct_enabled: true,
            direct_extra: Vec::new(),
        }
    }

    pub fn list_devices(&mut self) -> Result<Vec<myjd::Device>> {
        let stale = self.myjd.current_session_token();
        match self.myjd.list_devices() {
            Err(e) if e.is_session_expired() => {
                self.myjd.reconnect_if_stale(stale.as_deref())?;
                self.myjd.list_devices()
            }
            other => other,
        }
    }

    /// Point the same session at another JDownloader of the account.
    pub fn set_device(&mut self, device_id: String) {
        self.device_id = device_id;
        self.myjd.set_direct(None);
        self.next_probe = None;
        self.probe_wait = PROBE_FIRST_RETRY;
        // The extra addresses named a machine, not an account: they say
        // nothing about the JDownloader we just moved to.
        self.direct_extra.clear();
    }

    /// Whether to look for a direct connection, and the addresses to try
    /// besides those this JDownloader reports about itself. Set it after
    /// every `set_device`, which clears the addresses.
    pub fn set_direct_config(&mut self, enabled: bool, extra: Vec<String>) {
        self.direct_enabled = enabled;
        self.direct_extra = extra;
        self.myjd.set_direct(None);
        self.next_probe = None;
        self.probe_wait = PROBE_FIRST_RETRY;
    }

    /// The direct address in use, or none for the relay.
    pub fn direct(&self) -> Option<String> {
        self.myjd.direct()
    }

    /// Keep the direct connection up: nothing to do while one is in use;
    /// otherwise, at most every `PROBE_RETRY`, ping the addresses
    /// JDownloader reports for itself plus `extra` (the ones only the user
    /// knows, such as a Docker host) and take the fastest. Returns whether
    /// calls go direct afterwards.
    pub fn ensure_direct(&mut self) -> bool {
        if !self.direct_enabled {
            return false;
        }
        if self.myjd.direct().is_some() {
            return true;
        }
        if self.next_probe.is_some_and(|t| Instant::now() < t) {
            return false;
        }
        // JDownloader takes a second or two over this: it works out its
        // own addresses on every call.
        let mut candidates: Vec<String> = self.direct_connection_infos().unwrap_or_default();
        candidates.extend(self.direct_extra.iter().map(|a| base_url(a)));
        candidates.sort();
        candidates.dedup();
        let found =
            !candidates.is_empty() && self.myjd.probe_direct(&self.device_id, &candidates, PROBE_TIMEOUT).is_some();
        if found {
            // Nothing to wait for: should this route go missing later, the
            // next refresh looks again at once. Holding the clock against a
            // probe that worked is what used to leave a two-second hiccup
            // costing five minutes of relay.
            self.next_probe = None;
            self.probe_wait = PROBE_FIRST_RETRY;
        } else {
            self.next_probe = Some(Instant::now() + self.probe_wait);
            // Back off, so a JDownloader that is really out of reach is not
            // pinged every fifteen seconds for the rest of the session.
            self.probe_wait = (self.probe_wait * 2).min(PROBE_RETRY);
        }
        found
    }

    /// The addresses JDownloader believes it can be reached at, as base
    /// urls. The payload is encrypted either way, so plain http will do;
    /// the web interface only goes through https for the browser's sake.
    fn direct_connection_infos(&mut self) -> Result<Vec<String>> {
        #[derive(Deserialize)]
        struct Info {
            ip: String,
            port: u16,
        }
        #[derive(Deserialize)]
        struct Infos {
            #[serde(default)]
            infos: Vec<Info>,
        }
        let infos: Infos = self.call("/device/getDirectConnectionInfos", &[])?;
        Ok(infos
            .infos
            .into_iter()
            .map(|i| {
                if i.ip.contains(':') {
                    format!("http://[{}]:{}", i.ip.trim_matches(['[', ']']), i.port)
                } else {
                    format!("http://{}:{}", i.ip, i.port)
                }
            })
            .collect())
    }

    /// One device call, with a single transparent reconnect when the session
    /// has expired in the meantime.
    fn call<T: serde::de::DeserializeOwned>(&mut self, path: &str, params: &[Value]) -> Result<T> {
        let stale = self.myjd.current_session_token();
        match self.myjd.device_call(&self.device_id, path, params) {
            Err(e) if e.is_session_expired() => {
                self.myjd.reconnect_if_stale(stale.as_deref())?;
                self.myjd.device_call(&self.device_id, path, params)
            }
            other => other,
        }
    }

    /// Like `call`, for calls that block on the device side.
    fn call_long<T: serde::de::DeserializeOwned>(
        &mut self,
        path: &str,
        params: &[Value],
        timeout: Duration,
    ) -> Result<T> {
        let stale = self.myjd.current_session_token();
        match self.myjd.device_call_with_timeout(&self.device_id, path, params, Some(timeout)) {
            Err(e) if e.is_session_expired() => {
                self.myjd.reconnect_if_stale(stale.as_deref())?;
                self.myjd.device_call_with_timeout(&self.device_id, path, params, Some(timeout))
            }
            other => other,
        }
    }

    fn call_unit(&mut self, path: &str, params: &[Value]) -> Result<()> {
        let _: Value = self.call(path, params)?;
        Ok(())
    }

    // --- reads ---------------------------------------------------------

    pub fn state(&mut self) -> Result<String> {
        self.call("/downloadcontroller/getCurrentState", &[])
    }

    pub fn speed(&mut self) -> Result<i64> {
        self.call("/downloadcontroller/getSpeedInBps", &[])
    }

    pub fn downloads_packages(&mut self) -> Result<Vec<Package>> {
        self.call(
            "/downloadsV2/queryPackages",
            &[json!({
                "availableOnlineCount": true, "availableOfflineCount": true,
                "bytesLoaded": true, "bytesTotal": true, "childCount": true,
                "comment": true, "enabled": true, "eta": true, "finished": true,
                "hosts": true, "priority": true, "running": true, "saveTo": true, "speed": true,
                "status": true, "maxResults": -1, "startAt": 0,
            })],
        )
    }

    /// Links of the given download packages; an empty slice asks for all.
    pub fn download_links(&mut self, package_ids: &[i64]) -> Result<Vec<Link>> {
        self.call(
            "/downloadsV2/queryLinks",
            &[json!({
                "addedDate": true, "availability": true, "bytesLoaded": true, "bytesTotal": true,
                "comment": true, "enabled": true, "eta": true, "extractionStatus": true,
                "finished": true, "finishedDate": true, "host": true, "packageUUIDs": package_ids,
                "priority": true, "running": true, "skipped": true, "speed": true,
                "status": true, "statusIconKey": true, "url": true, "maxResults": -1, "startAt": 0,
            })],
        )
    }

    pub fn downloads(&mut self) -> Result<Vec<Package>> {
        let packages = self.downloads_packages()?;
        let links = self.download_links(&[])?;
        Ok(attach(packages, links))
    }

    pub fn grabber_packages(&mut self) -> Result<Vec<Package>> {
        self.call(
            "/linkgrabberv2/queryPackages",
            &[json!({
                "availableOnlineCount": true, "availableOfflineCount": true,
                "bytesTotal": true, "childCount": true, "comment": true,
                "enabled": true, "hosts": true, "priority": true, "saveTo": true,
                "status": true, "maxResults": -1, "startAt": 0,
            })],
        )
    }

    /// Links of the given LinkGrabber packages; an empty slice asks for all.
    pub fn grabber_links(&mut self, package_ids: &[i64]) -> Result<Vec<Link>> {
        self.call(
            "/linkgrabberv2/queryLinks",
            &[json!({
                "availability": true, "bytesTotal": true, "comment": true,
                "enabled": true, "host": true, "packageUUIDs": package_ids, "priority": true,
                "status": true, "url": true, "variants": true, "variantID": true,
                "variantName": true, "maxResults": -1, "startAt": 0,
            })],
        )
    }

    pub fn grabber(&mut self) -> Result<Vec<Package>> {
        let packages = self.grabber_packages()?;
        let links = self.grabber_links(&[])?;
        Ok(attach(packages, links))
    }

    /// The slow-changing part of a snapshot: four round trips that need
    /// not run on every refresh.
    pub fn status(&mut self) -> Result<Status> {
        Ok(Status {
            stop_mark: self.stop_mark()?,
            collecting: self.is_collecting()?,
            extracting: self.extraction_queue()?,
            captchas: self.captchas()?,
        })
    }

    /// The lists and the controller state, four round trips, around a
    /// `status` fetched earlier.
    pub fn snapshot(&mut self, status: Status) -> Result<Snapshot> {
        Ok(Snapshot {
            state: self.state()?,
            speed: self.speed()?,
            stop_mark: status.stop_mark,
            collecting: status.collecting,
            extracting: status.extracting,
            captchas: status.captchas,
            downloads: self.downloads()?,
            grabber: self.grabber()?,
            direct: self.myjd.direct(),
            taken: None,
        })
    }

    // --- actions -------------------------------------------------------
    //
    // Every action takes link ids and package ids the way the API does, so
    // a mixed selection goes out in one call.

    pub fn start(&mut self) -> Result<()> {
        self.call_unit("/downloadcontroller/start", &[])
    }

    pub fn stop(&mut self) -> Result<()> {
        self.call_unit("/downloadcontroller/stop", &[])
    }

    /// Pause (`true`) or resume (`false`). JDownloader only pauses from
    /// RUNNING; anywhere else the call is silently ignored.
    pub fn pause(&mut self, value: bool) -> Result<()> {
        self.call_unit("/downloadcontroller/pause", &[json!(value)])
    }

    pub fn set_enabled(&mut self, enable: bool, links: &[i64], packages: &[i64], grabber: bool) -> Result<()> {
        let path = if grabber { "/linkgrabberv2/setEnabled" } else { "/downloadsV2/setEnabled" };
        self.call_unit(path, &[json!(enable), json!(links), json!(packages)])
    }

    pub fn force_download(&mut self, links: &[i64], packages: &[i64]) -> Result<()> {
        self.call_unit("/downloadsV2/forceDownload", &[json!(links), json!(packages)])
    }

    pub fn reset(&mut self, links: &[i64], packages: &[i64]) -> Result<()> {
        self.call_unit("/downloadsV2/resetLinks", &[json!(links), json!(packages)])
    }

    pub fn remove(&mut self, links: &[i64], packages: &[i64], grabber: bool) -> Result<()> {
        let path = if grabber { "/linkgrabberv2/removeLinks" } else { "/downloadsV2/removeLinks" };
        self.call_unit(path, &[json!(links), json!(packages)])
    }

    /// Remove from the download list, deciding what happens to the files
    /// already on disk. `removeLinks` always keeps them, so this goes through
    /// cleanup, which is what the GUI's delete dialog does.
    pub fn remove_with_files(&mut self, links: &[i64], packages: &[i64], mode: RemoveMode) -> Result<()> {
        self.call_unit(
            "/downloadsV2/cleanup",
            &[json!(links), json!(packages), json!("DELETE_ALL"), json!(mode.as_str()), json!("SELECTED")],
        )
    }

    /// Delete the finished entries of the selection, like the GUI's Cleanup.
    pub fn cleanup_finished(&mut self, links: &[i64], packages: &[i64]) -> Result<()> {
        self.call_unit(
            "/downloadsV2/cleanup",
            &[json!(links), json!(packages), json!("DELETE_FINISHED"), json!("REMOVE_LINKS_ONLY"), json!("SELECTED")],
        )
    }

    /// Remove the selected links that match `action` from the download list,
    /// keeping the files on disk (`REMOVE_LINKS_ONLY`).
    pub fn cleanup(&mut self, links: &[i64], packages: &[i64], action: CleanupAction) -> Result<()> {
        self.call_unit(
            "/downloadsV2/cleanup",
            &[
                json!(links),
                json!(packages),
                json!(action.as_str()),
                json!(RemoveMode::ListOnly.as_str()),
                json!("SELECTED"),
            ],
        )
    }

    pub fn set_priority(&mut self, priority: &str, links: &[i64], packages: &[i64], grabber: bool) -> Result<()> {
        let path = if grabber { "/linkgrabberv2/setPriority" } else { "/downloadsV2/setPriority" };
        self.call_unit(path, &[json!(priority), json!(links), json!(packages)])
    }

    /// Put `packages` right after the package `after`, or first with `-1`,
    /// keeping their order among themselves.
    pub fn move_packages(&mut self, packages: &[i64], after: i64, grabber: bool) -> Result<()> {
        let path = if grabber { "/linkgrabberv2/movePackages" } else { "/downloadsV2/movePackages" };
        self.call_unit(path, &[json!(packages), json!(after)])
    }

    /// Put `links` right after the link `after` inside `package`, or first
    /// with `-1`.
    pub fn move_links(&mut self, links: &[i64], after: i64, package: i64, grabber: bool) -> Result<()> {
        let path = if grabber { "/linkgrabberv2/moveLinks" } else { "/downloadsV2/moveLinks" };
        self.call_unit(path, &[json!(links), json!(after), json!(package)])
    }

    /// Change the comment of the selection. Package comments are not pushed
    /// to their links unless `all_package_links` is set.
    pub fn set_comment(
        &mut self,
        links: &[i64],
        packages: &[i64],
        all_package_links: bool,
        comment: &str,
        grabber: bool,
    ) -> Result<()> {
        let path = if grabber { "/linkgrabberv2/setComment" } else { "/downloadsV2/setComment" };
        self.call_unit(path, &[json!(links), json!(packages), json!(all_package_links), json!(comment)])
    }

    pub fn rename_package(&mut self, package: i64, name: &str, grabber: bool) -> Result<()> {
        let path = if grabber { "/linkgrabberv2/renamePackage" } else { "/downloadsV2/renamePackage" };
        self.call_unit(path, &[json!(package), json!(name)])
    }

    pub fn rename_link(&mut self, link: i64, name: &str, grabber: bool) -> Result<()> {
        let path = if grabber { "/linkgrabberv2/renameLink" } else { "/downloadsV2/renameLink" };
        self.call_unit(path, &[json!(link), json!(name)])
    }

    /// Packages only: the API has no per-link download folder.
    pub fn set_download_directory(&mut self, directory: &str, packages: &[i64], grabber: bool) -> Result<()> {
        let path = if grabber { "/linkgrabberv2/setDownloadDirectory" } else { "/downloadsV2/setDownloadDirectory" };
        self.call_unit(path, &[json!(directory), json!(packages)])
    }

    pub fn set_download_password(
        &mut self,
        links: &[i64],
        packages: &[i64],
        password: &str,
        grabber: bool,
    ) -> Result<()> {
        let path = if grabber { "/linkgrabberv2/setDownloadPassword" } else { "/downloadsV2/setDownloadPassword" };
        self.call_unit(path, &[json!(links), json!(packages), json!(password)])
    }

    /// Continue interrupted links from where they stopped, unlike `reset`.
    pub fn resume(&mut self, links: &[i64], packages: &[i64]) -> Result<()> {
        self.call_unit("/downloadsV2/resumeLinks", &[json!(links), json!(packages)])
    }

    /// Uuid of the link or package downloads stop after, `None` when unset.
    pub fn stop_mark(&mut self) -> Result<Option<i64>> {
        let id: i64 = self.call("/downloadsV2/getStopMark", &[])?;
        Ok((id > 0).then_some(id))
    }

    /// The API marks links only: given a package id it marks the first
    /// link of it, so callers pick the link themselves.
    pub fn set_stop_mark(&mut self, link: i64) -> Result<()> {
        self.call_unit("/downloadsV2/setStopMark", &[json!(link), json!(-1)])
    }

    pub fn remove_stop_mark(&mut self) -> Result<()> {
        self.call_unit("/downloadsV2/removeStopMark", &[])
    }

    /// Move the selection into a new package. Empty `directory` keeps the
    /// current folder.
    pub fn move_to_new_package(
        &mut self,
        links: &[i64],
        packages: &[i64],
        name: &str,
        directory: &str,
        grabber: bool,
    ) -> Result<()> {
        let path = if grabber { "/linkgrabberv2/movetoNewPackage" } else { "/downloadsV2/movetoNewPackage" };
        self.call_unit(path, &[json!(links), json!(packages), json!(name), opt(directory)])
    }

    pub fn split_by_hoster(&mut self, links: &[i64], packages: &[i64], grabber: bool) -> Result<()> {
        let path = if grabber { "/linkgrabberv2/splitPackageByHoster" } else { "/downloadsV2/splitPackageByHoster" };
        self.call_unit(path, &[json!(links), json!(packages)])
    }

    /// The content urls of the selection, one per distinct url.
    pub fn download_urls(&mut self, links: &[i64], packages: &[i64], grabber: bool) -> Result<Vec<String>> {
        let path = if grabber { "/linkgrabberv2/getDownloadUrls" } else { "/downloadsV2/getDownloadUrls" };
        let map: std::collections::BTreeMap<String, Vec<i64>> =
            self.call(path, &[json!(links), json!(packages), json!(["CONTENT"])])?;
        Ok(map.into_keys().collect())
    }

    /// Clear the skip reason of the selection, whatever it was.
    pub fn unskip(&mut self, links: &[i64], packages: &[i64]) -> Result<()> {
        // Package ids first: this one takes them the other way round.
        self.call_unit("/downloadsV2/unskip", &[json!(packages), json!(links), Value::Null])
    }

    pub fn check_online_status(&mut self, links: &[i64], packages: &[i64], grabber: bool) -> Result<()> {
        let path =
            if grabber { "/linkgrabberv2/startOnlineStatusCheck" } else { "/downloadsV2/startOnlineStatusCheck" };
        self.call_unit(path, &[json!(links), json!(packages)])
    }

    // --- extraction, captchas, accounts ---------------------------------

    pub fn extraction_queue(&mut self) -> Result<Vec<ArchiveStatus>> {
        self.call("/extraction/getQueue", &[])
    }

    /// Queue the complete archives of the selection for extraction now.
    pub fn extract_now(&mut self, links: &[i64], packages: &[i64]) -> Result<()> {
        self.call_unit("/extraction/startExtractionNow", &[json!(links), json!(packages)])
    }

    pub fn add_archive_password(&mut self, password: &str) -> Result<()> {
        self.call_unit("/extraction/addArchivePassword", &[json!(password)])
    }

    /// The archive entries belonging to a selection, as reported by
    /// `/extraction/getArchiveInfo`.
    pub fn get_archive_info(&mut self, links: &[i64], packages: &[i64]) -> Result<Vec<ArchiveStatus>> {
        self.call("/extraction/getArchiveInfo", &[json!(links), json!(packages)])
    }

    pub fn get_archive_settings(&mut self, archive_ids: &[String]) -> Result<Vec<ArchiveSettings>> {
        self.call("/extraction/getArchiveSettings", &[json!(archive_ids)])
    }

    pub fn set_archive_settings(&mut self, archive_id: &str, settings: &ArchiveSettings) -> Result<()> {
        let _: bool = self.call("/extraction/setArchiveSettings", &[json!(archive_id), json!(settings)])?;
        Ok(())
    }

    /// Archive ids for a selection; errors when the selection has no archive
    /// JDownloader can apply extraction settings to.
    fn archive_ids(&mut self, links: &[i64], packages: &[i64]) -> Result<Vec<String>> {
        let info = self.get_archive_info(links, packages)?;
        let ids: Vec<String> =
            info.into_iter().filter_map(|archive| archive.archive_id).filter(|id| !id.is_empty()).collect();
        if ids.is_empty() {
            return Err(Error::Message("No archives found in the selection".to_string()));
        }
        Ok(ids)
    }

    pub fn set_archive_extraction_folder(&mut self, links: &[i64], packages: &[i64], folder: &str) -> Result<()> {
        let ids = self.archive_ids(links, packages)?;
        let settings = ArchiveSettings { extract_path: Some(folder.to_string()), ..Default::default() };
        for id in ids {
            self.set_archive_settings(&id, &settings)?;
        }
        Ok(())
    }

    /// Set the final extraction password for all archives of a package.
    pub fn set_package_archive_password(&mut self, packages: &[i64], password: &str) -> Result<()> {
        if password.is_empty() {
            return Err(Error::Message("The archive password cannot be empty".to_string()));
        }
        let ids = self.archive_ids(&[], packages)?;
        let patch = ArchiveSettings { final_password: Some(password.to_string()), ..Default::default() };
        for id in ids {
            self.set_archive_settings(&id, &patch)?;
        }
        Ok(())
    }

    /// Explicitly enable or disable auto-extraction for all archives of a package.
    pub fn set_package_auto_extract(&mut self, packages: &[i64], enabled: bool) -> Result<()> {
        let ids = self.archive_ids(&[], packages)?;
        let patch = ArchiveSettings { auto_extract: Some(enabled), ..Default::default() };
        for id in ids {
            self.set_archive_settings(&id, &patch)?;
        }
        Ok(())
    }

    /// Flip one boolean archive setting for every archive in the selection.
    pub fn toggle_archive_setting(&mut self, links: &[i64], packages: &[i64], toggle: ArchiveToggle) -> Result<()> {
        let ids = self.archive_ids(links, packages)?;
        for id in ids {
            let current = self.get_archive_settings(std::slice::from_ref(&id))?.into_iter().next().unwrap_or_default();
            let mut patch = ArchiveSettings::default();
            match toggle {
                ArchiveToggle::AutoExtract => {
                    patch.auto_extract = Some(!current.auto_extract.unwrap_or(false));
                }
                ArchiveToggle::RemoveFilesAfterExtraction => {
                    patch.remove_files_after_extraction = Some(!current.remove_files_after_extraction.unwrap_or(false));
                }
                ArchiveToggle::RemoveDownloadLinksAfterExtraction => {
                    patch.remove_download_links_after_extraction =
                        Some(!current.remove_download_links_after_extraction.unwrap_or(false));
                }
            }
            self.set_archive_settings(&id, &patch)?;
        }
        Ok(())
    }

    // --- advanced configuration -----------------------------------------

    /// The settings whose `interfaceName.key` matches `pattern`, with their
    /// values, defaults and descriptions.
    ///
    /// The unfiltered list is over two thousand entries and most of them
    /// belong to single hoster plugins, so jdtui never asks for all of it:
    /// `crate::options` names the handful it shows and this is called once
    /// per interface.
    pub fn config_list(&mut self, pattern: &str) -> Result<Vec<ConfigEntry>> {
        self.call_long(
            "/config/list",
            &[json!(pattern), json!(true), json!(true), json!(true), json!(true)],
            CONFIG_TIMEOUT,
        )
    }

    /// Write one setting. The device answers whether it took it.
    pub fn config_set(&mut self, interface: &str, storage: &str, key: &str, value: &Value) -> Result<bool> {
        self.call_long("/config/set", &[json!(interface), json!(storage), json!(key), value.clone()], CONFIG_TIMEOUT)
    }

    /// The choices of an ENUM setting, named by its `kind`.
    pub fn config_enum(&mut self, kind: &str) -> Result<Vec<EnumOption>> {
        self.call_long("/config/listEnum", &[json!(kind)], CONFIG_TIMEOUT)
    }

    pub fn captchas(&mut self) -> Result<Vec<CaptchaJob>> {
        self.call("/captcha/list", &[])
    }

    /// Give up on one captcha; the link it blocks is skipped.
    pub fn skip_captcha(&mut self, id: i64) -> Result<()> {
        self.call_unit("/captcha/skip", &[json!(id), json!("SINGLE")])
    }

    pub fn accounts(&mut self) -> Result<Vec<Account>> {
        self.call(
            "/accountsV2/listAccounts",
            &[json!({
                "enabled": true, "error": true, "trafficLeft": true, "trafficMax": true,
                "userName": true, "valid": true, "validUntil": true, "maxResults": -1, "startAt": 0,
            })],
        )
    }

    pub fn set_accounts_enabled(&mut self, enable: bool, ids: &[i64]) -> Result<()> {
        let path = if enable { "/accountsV2/enableAccounts" } else { "/accountsV2/disableAccounts" };
        self.call_unit(path, &[json!(ids)])
    }

    pub fn refresh_accounts(&mut self, ids: &[i64]) -> Result<()> {
        self.call_unit("/accountsV2/refreshAccounts", &[json!(ids)])
    }

    pub fn add_account(&mut self, hoster: &str, username: &str, password: &str) -> Result<()> {
        self.call_unit("/accountsV2/addAccount", &[json!(hoster), json!(username), json!(password)])
    }

    pub fn remove_accounts(&mut self, ids: &[i64]) -> Result<()> {
        self.call_unit("/accountsV2/removeAccounts", &[json!(ids)])
    }

    pub fn basic_auth_list(&mut self) -> Result<Vec<BasicAuth>> {
        self.call("/accountsV2/listBasicAuth", &[])
    }

    pub fn add_basic_auth(&mut self, kind: &str, hostmask: &str, username: &str, password: &str) -> Result<()> {
        let _: i64 =
            self.call("/accountsV2/addBasicAuth", &[json!(kind), json!(hostmask), json!(username), json!(password)])?;
        Ok(())
    }

    pub fn remove_basic_auth(&mut self, ids: &[i64]) -> Result<()> {
        let _: bool = self.call("/accountsV2/removeBasicAuths", &[json!(ids)])?;
        Ok(())
    }

    pub fn extensions(&mut self) -> Result<Vec<Extension>> {
        self.call(
            "/extensions/list",
            &[json!({
                "installed": true, "enabled": true, "name": true, "iconKey": true,
                "description": true, "configInterface": true,
            })],
        )
    }

    pub fn set_extension_enabled(&mut self, id: &str, enabled: bool) -> Result<()> {
        let _: bool = self.call("/extensions/setEnabled", &[json!(id), json!(enabled)])?;
        Ok(())
    }

    pub fn install_extension(&mut self, id: &str) -> Result<()> {
        let _: bool = self.call("/extensions/install", &[json!(id)])?;
        Ok(())
    }

    pub fn plugins(&mut self) -> Result<Vec<Plugin>> {
        self.call("/plugins/list", &[json!({})])
    }

    /// Settings of one plugin, addressed through the same legacy interface
    /// prefix the JDownloader web UI uses.
    pub fn plugin_config(&mut self, class_name: &str) -> Result<Vec<ConfigEntry>> {
        self.call_long(
            "/plugins/query",
            &[json!({
                "configInterface": format!("deprecated.{class_name}"),
                "description": true, "values": true, "defaultValues": true, "enumInfo": true,
            })],
            CONFIG_TIMEOUT,
        )
    }

    pub fn set_plugin_config(&mut self, interface: &str, display_name: &str, key: &str, value: &Value) -> Result<()> {
        let ok: bool = self.call_long(
            "/plugins/set",
            &[json!(interface), json!(display_name), json!(key), value.clone()],
            CONFIG_TIMEOUT,
        )?;
        if ok { Ok(()) } else { Err(Error::Message("JDownloader rejected the plugin setting".to_string())) }
    }

    // --- the JDownloader itself -----------------------------------------

    pub fn update_available(&mut self) -> Result<bool> {
        self.call("/update/isUpdateAvailable", &[])
    }

    pub fn run_update_check(&mut self) -> Result<()> {
        self.call_unit("/update/runUpdateCheck", &[])
    }

    /// Restart into the updater, which applies what was downloaded.
    pub fn update_and_restart(&mut self) -> Result<()> {
        self.call_unit("/update/restartAndUpdate", &[])
    }

    pub fn restart_jd(&mut self) -> Result<()> {
        self.call_unit("/system/restartJD", &[])
    }

    pub fn exit_jd(&mut self) -> Result<()> {
        self.call_unit("/system/exitJD", &[])
    }

    pub fn shutdown_os(&mut self) -> Result<()> {
        self.call_unit("/system/shutdownOS", &[json!(false)])
    }

    pub fn hibernate_os(&mut self) -> Result<()> {
        self.call_unit("/system/hibernateOS", &[])
    }

    pub fn standby_os(&mut self) -> Result<()> {
        self.call_unit("/system/standbyOS", &[])
    }

    /// Ask JDownloader to assemble and upload a session log; returns its ID.
    pub fn create_log(&mut self) -> Result<Option<String>> {
        #[derive(Deserialize)]
        struct Folder {
            created: i64,
            #[serde(default)]
            current: bool,
            #[serde(default)]
            last_modified: i64,
        }
        let folders: Vec<Folder> = self.call("/logs/getAvailableLogs", &[])?;
        let Some(chosen) = folders.iter().find(|folder| folder.current).or_else(|| folders.first()) else {
            return Ok(None);
        };
        let payload = json!([{
            "created": chosen.created,
            "current": chosen.current,
            "lastModified": chosen.last_modified,
        }]);
        let id: Option<String> = self.call_long("/logs/sendLogFile", &[payload], Duration::from_secs(90))?;
        Ok(id.filter(|value| !value.is_empty()))
    }

    /// Ask the router for a new IP, as configured in JDownloader.
    pub fn reconnect(&mut self) -> Result<()> {
        self.call_unit("/reconnect/doReconnect", &[])
    }

    /// The variants a grabber link offers; empty when it has none.
    pub fn variants(&mut self, link: i64) -> Result<Vec<LinkVariant>> {
        self.call("/linkgrabberv2/getVariants", &[json!(link)])
    }

    pub fn set_variant(&mut self, link: i64, variant_id: &str) -> Result<()> {
        self.call_unit("/linkgrabberv2/setVariant", &[json!(link), json!(variant_id)])
    }

    // --- events -----------------------------------------------------------
    //
    // Everything that changes what the interface shows, minus the per-second
    // progress noise, which the periodic refresh covers while downloading.
    // Patterns are Java regexes searched in "publisher.eventid".

    pub const EVENT_SUBSCRIPTIONS: &'static [&'static str] = &[
        "^downloadwatchdog",
        "^downloads\\.(REFRESH_STRUCTURE|REMOVE_|ADD_|REFRESH_CONTENT)",
        "^downloads\\.(LINK|PACKAGE)_UPDATE\\.(enabled|finished|priority|saveTo|skipped|extractionStatus)$",
        "^linkcollector",
        "^linkcrawler",
        "^captchas",
        "^extraction",
    ];

    /// Poll timeout JDownloader applies to `listen`; its default.
    pub const EVENT_POLL: Duration = Duration::from_secs(25);

    /// Open an event subscription; returns its id.
    pub fn subscribe_events(&mut self) -> Result<i64> {
        #[derive(Deserialize)]
        struct Sub {
            subscriptionid: i64,
        }
        let sub: Sub = self.call("/events/subscribe", &[json!(Self::EVENT_SUBSCRIPTIONS), json!([])])?;
        Ok(sub.subscriptionid)
    }

    /// Block until events arrive or the poll timeout passes (then empty).
    pub fn listen_events(&mut self, subscription: i64) -> Result<Vec<Event>> {
        self.call_long("/events/listen", &[json!(subscription)], Self::EVENT_POLL + Duration::from_secs(15))
    }

    pub fn unsubscribe_events(&mut self, subscription: i64) -> Result<()> {
        self.call_unit("/events/unsubscribe", &[json!(subscription)])
    }

    /// Three config reads: the default folder, whether the packagizer runs
    /// at all, and its rule list, where "subfolder by package name" is the
    /// static rule `SubFolderByPackageRule`.
    pub fn folder_policy(&mut self) -> Result<FolderPolicy> {
        const GENERAL: &str = "org.jdownloader.settings.GeneralSettings";
        const PACKAGIZER: &str = "org.jdownloader.controlling.packagizer.PackagizerSettings";
        let default_folder: String =
            self.call("/config/get", &[json!(GENERAL), Value::Null, json!("DefaultDownloadFolder")])?;
        let enabled: bool = self.call("/config/get", &[json!(PACKAGIZER), Value::Null, json!("PackagizerEnabled")])?;
        let rules: Vec<Value> = self.call("/config/get", &[json!(PACKAGIZER), Value::Null, json!("RuleList")])?;
        let subfolder_by_package = enabled
            && rules.iter().any(|r| {
                let by_package = r["id"] == "SubFolderByPackageRule"
                    || r["downloadDestination"].as_str().is_some_and(|d| d.contains("<jd:packagename>"));
                by_package && r["enabled"] == true && r["matchAlwaysFilter"]["enabled"] == true
            });
        Ok(FolderPolicy { default_folder, subfolder_by_package })
    }

    /// The download folders used lately, as the GUI's folder combo lists
    /// them, placeholders such as `<jd:packagename>` included.
    pub fn folder_history(&mut self) -> Result<Vec<String>> {
        self.call("/linkgrabberv2/getDownloadFolderHistorySelectionBase", &[])
    }

    /// The mount points JDownloader sees, with their free space.
    /// The JDownloader and the machine under it, for the About panel.
    /// Six round trips, so it is fetched when the panel opens and not on
    /// every refresh. The two that some setups refuse are tolerated.
    pub fn about(&mut self) -> Result<About> {
        Ok(About {
            version: self.call("/jd/version", &[])?,
            core_revision: self.call("/jd/getCoreRevision", &[])?,
            uptime: self.call("/jd/uptime", &[])?,
            system: self.call("/system/getSystemInfos", &[])?,
            storage: self.storage_roots().unwrap_or_default(),
            update_available: self.update_available().unwrap_or(false),
            direct: self.myjd.direct(),
        })
    }

    pub fn storage_roots(&mut self) -> Result<Vec<StorageInfo>> {
        self.call("/system/getStorageInfos", &[Value::Null])
    }

    pub fn is_collecting(&mut self) -> Result<bool> {
        self.call("/linkgrabberv2/isCollecting", &[])
    }

    /// Stop every running crawl job.
    pub fn abort_collecting(&mut self) -> Result<()> {
        self.call_unit("/linkgrabberv2/abort", &[])
    }

    pub fn clear_grabber(&mut self) -> Result<()> {
        self.call_unit("/linkgrabberv2/clearList", &[])
    }

    pub fn move_to_downloads(&mut self, links: &[i64], packages: &[i64]) -> Result<()> {
        self.call_unit("/linkgrabberv2/moveToDownloadlist", &[json!(links), json!(packages)])
    }

    /// Hand JDownloader a container file: DLC, CCF, RSDF. It wants the
    /// bytes as a base64 data URL and uses `kind` as the file extension it
    /// saves them under, so that is the container's own extension.
    pub fn add_container(&mut self, kind: &str, bytes: &[u8]) -> Result<()> {
        use base64::Engine as _;
        let content =
            format!("data:application/octet-stream;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes));
        self.call_unit("/linkgrabberv2/addContainer", &[json!(kind), json!(content)])
    }

    pub fn add_links(&mut self, req: &AddLinks) -> Result<()> {
        let priority = if req.priority.is_empty() { "DEFAULT" } else { req.priority.as_str() };
        self.call_unit(
            "/linkgrabberv2/addLinks",
            &[json!({
                "links": req.links.split_whitespace().collect::<Vec<_>>().join("\n"),
                "packageName": opt(&req.package_name),
                "destinationFolder": opt(&req.destination),
                "extractPassword": opt(&req.extract_password),
                "downloadPassword": opt(&req.download_password),
                "priority": priority,
                "autostart": req.autostart,
                "overwritePackagizerRules": false,
            })],
        )
    }
}

/// Hang every link under its package, the way the GUI tree does.
fn attach(mut packages: Vec<Package>, links: Vec<Link>) -> Vec<Package> {
    let mut by_package: std::collections::HashMap<i64, Vec<Link>> = std::collections::HashMap::new();
    for link in links {
        by_package.entry(link.package_uuid).or_default().push(link);
    }
    for pkg in &mut packages {
        pkg.links = by_package.remove(&pkg.uuid).unwrap_or_default();
        pkg.links_loaded = true;
    }
    packages
}

pub fn describe_error(e: &Error) -> String {
    match e {
        Error::Api { kind, .. } if kind == "OFFLINE" => "device is offline".to_string(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_settings_patch_only_sends_set_fields() {
        let patch = ArchiveSettings { auto_extract: Some(true), ..Default::default() };
        let value = serde_json::to_value(&patch).unwrap();
        assert_eq!(value, json!({ "autoExtract": true }));
        let path = ArchiveSettings { extract_path: Some("/tmp/extract".into()), ..Default::default() };
        let value = serde_json::to_value(&path).unwrap();
        assert_eq!(value, json!({ "extractPath": "/tmp/extract" }));
    }

    #[test]
    fn config_entries_accept_null_enum_labels() {
        let entry: ConfigEntry = serde_json::from_value(serde_json::json!({
            "abstractType": "ENUM",
            "defaultValue": "AUTO",
            "enumOptions": [["OFF", null], ["AUTO", "Automatic"]],
            "interfaceName": "org.jdownloader.settings.GeneralSettings",
            "key": "DelayWriteMode",
            "type": "org.jdownloader.settings.DelayWriteMode",
            "value": "AUTO"
        }))
        .unwrap();
        assert_eq!(entry.enum_options.len(), 2);
        assert_eq!(entry.enum_options[0][0].as_deref(), Some("OFF"));
        assert!(entry.enum_options[0][1].is_none());
    }

    #[test]
    fn cleanup_action_names_match_api() {
        assert_eq!(CleanupAction::Disabled.as_str(), "DELETE_DISABLED");
        assert_eq!(CleanupAction::Failed.as_str(), "DELETE_FAILED");
        assert_eq!(CleanupAction::Finished.as_str(), "DELETE_FINISHED");
        assert_eq!(CleanupAction::Offline.as_str(), "DELETE_OFFLINE");
        assert_eq!(CleanupAction::Dupe.as_str(), "DELETE_DUPE");
    }
}
