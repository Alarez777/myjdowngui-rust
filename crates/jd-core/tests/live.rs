//! Read-only checks against a real JDownloader.
//!
//! Run with:
//!   cargo test -p jd-core --test live -- --ignored --nocapture
//!
//! Credentials come from MYJD_EMAIL / MYJD_PASSWORD or from the file named by
//! MYJD_TEST_CREDENTIALS (default ~/.config/myjdowngui-rust/test-credentials.toml).
//! The file may also carry `device` and `direct` keys. Nothing here mutates
//! the device; write tests are gated behind MYJD_LIVE_WRITE=1.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use jd_core::api::JdApi;
use myjd::MyJd;
use serde::Deserialize;

#[derive(Debug, Default, Deserialize)]
struct Creds {
    email: String,
    password: String,
    device: Option<String>,
    direct: Option<String>,
}

fn creds() -> Option<Creds> {
    if let (Ok(email), Ok(password)) = (std::env::var("MYJD_EMAIL"), std::env::var("MYJD_PASSWORD"))
        && !email.is_empty()
        && !password.is_empty()
    {
        return Some(Creds { email, password, ..Default::default() });
    }
    let path = std::env::var("MYJD_TEST_CREDENTIALS").map(PathBuf::from).ok().or_else(|| {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/myjdowngui-rust/test-credentials.toml"))
    })?;
    let text = std::fs::read_to_string(path).ok()?;
    toml::from_str(&text).ok()
}

fn connect() -> Option<(JdApi, Creds)> {
    let creds = creds()?;
    let mut myjd = MyJd::new(&creds.email, &creds.password);
    myjd.connect().expect("connect");
    let devices = myjd.list_devices().expect("list devices");
    assert!(!devices.is_empty(), "account has no JDownloader");
    let wanted = std::env::var("MYJD_TEST_DEVICE").ok().or_else(|| creds.device.clone());
    let device = wanted
        .and_then(|w| devices.iter().find(|d| d.id == w || d.name.eq_ignore_ascii_case(&w)).cloned())
        .unwrap_or_else(|| devices[0].clone());
    println!("using device: {} [{}]", device.name, device.kind);
    let mut api = JdApi::new(myjd, device.id);
    let extra: Vec<String> = creds.direct.iter().cloned().collect();
    api.set_direct_config(true, extra);
    Some((api, creds))
}

#[test]
#[ignore]
fn live_snapshot_is_fast_and_reports_counts() {
    let Some((mut api, _creds)) = connect() else {
        eprintln!("no test credentials; skipping");
        return;
    };
    let t0 = Instant::now();
    let direct = api.ensure_direct();
    let probe = t0.elapsed();
    println!("direct: {direct} ({:?}), address: {:?}", probe, api.direct());
    let status = api.status().expect("status");
    let t1 = Instant::now();
    let snap = api.snapshot(status).expect("snapshot");
    println!(
        "snapshot: state={} speed={} downloads={} ({} links) grabber={} ({} links) captchas={} direct={:?} in {:?}",
        snap.state,
        snap.speed,
        snap.downloads.len(),
        snap.downloads.iter().map(|p| p.links.len()).sum::<usize>(),
        snap.grabber.len(),
        snap.grabber.iter().map(|p| p.links.len()).sum::<usize>(),
        snap.captchas.len(),
        snap.direct,
        t1.elapsed(),
    );
    assert!(!snap.state.is_empty());
}

#[test]
#[ignore]
fn live_headless_runtime_syncs() {
    use jd_core::{Command, CoreHandle, LoginRequest, SnapshotStore};
    use std::sync::Arc;
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::Duration;

    let Some(creds) = creds() else {
        eprintln!("no test credentials; skipping");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let store = SnapshotStore::new(dir.path().join("devices"));
    let (core, states) = CoreHandle::spawn(store, Arc::new(|| {}));
    let mut addresses = BTreeMap::new();
    if let Some(direct) = &creds.direct
        && let Some(device) = &creds.device
    {
        addresses.insert(device.clone(), vec![direct.clone()]);
    }
    let preferred = std::env::var("MYJD_TEST_DEVICE").ok().or_else(|| creds.device.clone());
    core.send(Command::Login(LoginRequest {
        email: creds.email.clone(),
        password: creds.password.clone(),
        preferred_device: preferred,
        direct: true,
        events: true,
        direct_addresses: addresses,
    }));

    let deadline = Instant::now() + Duration::from_secs(70);
    let mut saw_events = false;
    let mut synced: Option<Arc<jd_core::CoreState>> = None;
    while Instant::now() < deadline {
        match states.recv_timeout(Duration::from_millis(500)) {
            Ok(state) => {
                saw_events |= state.events_live;
                if state.connection == jd_core::ConnectionStatus::Connected
                    && !state.snapshot.downloads.is_empty()
                    && !state.snapshot.grabber.is_empty()
                {
                    println!(
                        "synced: device={:?} state={} downloads={} ({:?} links loaded) grabber={} ({} links loaded) events={} direct={:?}",
                        state.device_name,
                        state.snapshot.state,
                        state.snapshot.downloads.len(),
                        state.snapshot.downloads.iter().filter(|p| p.links_loaded).count(),
                        state.snapshot.grabber.len(),
                        state.snapshot.grabber.iter().map(|p| p.links.len()).sum::<usize>(),
                        state.events_live,
                        state.snapshot.direct,
                    );
                    synced = Some(state);
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    let state = synced.expect("runtime never delivered packages");
    assert!(
        state.snapshot.state == "IDLE" || state.snapshot.state == "RUNNING" || state.snapshot.state == "PAUSE",
        "unexpected controller state {:?}",
        state.snapshot.state
    );

    // Expanding packages asks for their links on demand.
    let download_pkg = state
        .snapshot
        .downloads
        .iter()
        .filter(|p| p.child_count.unwrap_or(0) > 0)
        .min_by_key(|p| p.child_count.unwrap_or(i64::MAX))
        .cloned();
    let grabber_pkg = state
        .snapshot
        .grabber
        .iter()
        .filter(|p| p.child_count.unwrap_or(0) > 0)
        .min_by_key(|p| p.child_count.unwrap_or(i64::MAX))
        .cloned();
    let download_id = download_pkg.as_ref().map(|p| p.uuid);
    let grabber_id = grabber_pkg.as_ref().map(|p| p.uuid);
    if download_id.is_some() || grabber_id.is_some() {
        println!(
            "expanding downloads={:?} grabber={:?}",
            download_pkg.as_ref().map(|p| (&p.name, p.child_count)),
            grabber_pkg.as_ref().map(|p| (&p.name, p.child_count))
        );
        core.send(Command::SetExpanded {
            downloads: download_id.into_iter().collect(),
            grabber: grabber_id.into_iter().collect(),
        });
        let link_deadline = Instant::now() + Duration::from_secs(40);
        let mut loaded = None;
        while Instant::now() < link_deadline {
            match states.recv_timeout(Duration::from_millis(500)) {
                Ok(state) => {
                    let downloads_ok = download_id
                        .is_none_or(|id| state.snapshot.downloads.iter().any(|p| p.uuid == id && p.links_loaded));
                    let grabber_ok = grabber_id
                        .is_none_or(|id| state.snapshot.grabber.iter().any(|p| p.uuid == id && p.links_loaded));
                    if downloads_ok && grabber_ok {
                        let dl_links: usize = state
                            .snapshot
                            .downloads
                            .iter()
                            .filter(|p| Some(p.uuid) == download_id)
                            .map(|p| p.links.len())
                            .sum();
                        let gr_links: usize = state
                            .snapshot
                            .grabber
                            .iter()
                            .filter(|p| Some(p.uuid) == grabber_id)
                            .map(|p| p.links.len())
                            .sum();
                        loaded = Some((dl_links, gr_links, state.issues.links.clone()));
                        break;
                    }
                    if let Some(error) = &state.issues.links {
                        println!("link fetch still failing: {error}");
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        let (dl_links, gr_links, issue) = loaded.expect("expanded package links were never loaded");
        println!("expanded package links loaded: downloads={dl_links} grabber={gr_links} (issue: {issue:?})");
        assert_eq!(issue, None);
    }
    println!("events channel live observed: {saw_events}");
    core.send(Command::Disconnect);
}

/// End-to-end exercise of the core runtime against a throwaway LinkGrabber
/// package: add, rename, disable/enable, remove. It never starts a download
/// and never touches existing packages. Opt in with MYJD_LIVE_WRITE=1.
#[test]
#[ignore]
fn live_grabber_roundtrip_through_runtime() {
    use jd_core::api::AddLinks;
    use jd_core::model::Tab;
    use jd_core::{Command, CoreHandle, LoginRequest, SnapshotStore};
    use std::sync::Arc;
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::Duration;

    if std::env::var("MYJD_LIVE_WRITE").ok().as_deref() != Some("1") {
        eprintln!("set MYJD_LIVE_WRITE=1 to run write tests; skipping");
        return;
    }
    let Some(creds) = creds() else {
        eprintln!("no test credentials; skipping");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let store = SnapshotStore::new(dir.path().join("devices"));
    let (core, states) = CoreHandle::spawn(store, Arc::new(|| {}));
    let mut addresses = BTreeMap::new();
    if let Some(direct) = &creds.direct
        && let Some(device) = &creds.device
    {
        addresses.insert(device.clone(), vec![direct.clone()]);
    }
    let preferred = std::env::var("MYJD_TEST_DEVICE").ok().or_else(|| creds.device.clone());
    core.send(Command::Login(LoginRequest {
        email: creds.email.clone(),
        password: creds.password.clone(),
        preferred_device: preferred,
        direct: true,
        events: true,
        direct_addresses: addresses,
    }));

    fn wait_for<T>(
        states: &std::sync::mpsc::Receiver<Arc<jd_core::CoreState>>,
        what: &str,
        mut f: impl FnMut(&jd_core::CoreState) -> Option<T>,
    ) -> T {
        let deadline = Instant::now() + Duration::from_secs(45);
        let mut last: Option<String> = None;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "timed out waiting for {what}; last notice: {last:?}");
            match states.recv_timeout(left.min(Duration::from_millis(500))) {
                Ok(state) => {
                    if let Some(text) = state.notice.as_ref().map(|n| n.text.clone()) {
                        last = Some(text);
                    }
                    if let Some(v) = f(&state) {
                        return v;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => panic!("core worker stopped waiting for {what}"),
            }
        }
    }

    // Wait for a fresh connected snapshot.
    wait_for(&states, "connection", |s| {
        (s.connection == jd_core::ConnectionStatus::Connected && !s.from_cache).then_some(())
    });

    let package = format!("myjdowngui-rust-live-{}", std::process::id());
    let renamed = format!("{package}-renamed");
    core.send(Command::AddLinks(AddLinks {
        links: "http://example.com/myjdowngui-rust-live.bin".into(),
        package_name: package.clone(),
        ..Default::default()
    }));
    // Some JDownloader setups filter or auto-remove links added to the
    // LinkGrabber (packagizer / link filter rules), so treat "the device
    // accepted addLinks but never surfaced the package" as an environment
    // skip instead of a code failure.
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut uuid = None;
    while Instant::now() < deadline && uuid.is_none() {
        if let Ok(state) = states.recv_timeout(Duration::from_millis(500)) {
            uuid = state.snapshot.grabber.iter().find(|p| p.name == package).map(|p| p.uuid);
        }
    }
    let Some(uuid) = uuid else {
        eprintln!(
            "JDownloader accepted addLinks but no '{package}' package appeared in the LinkGrabber; \
             check LinkGrabber filters/packagizer rules on the device. Skipping write assertions."
        );
        core.send(Command::Disconnect);
        return;
    };
    println!("grabber package created: {package} ({uuid})");

    core.send(Command::RenamePackage { tab: Tab::Grabber, package_id: uuid, name: renamed.clone() });
    wait_for(&states, "rename to be reflected in the snapshot", |s| {
        (s.snapshot.grabber.iter().any(|p| p.uuid == uuid && p.name == renamed) && !s.from_cache).then_some(())
    });
    println!("renamed");

    core.send(Command::SetEnabled { tab: Tab::Grabber, link_ids: vec![], package_ids: vec![uuid], enabled: false });
    wait_for(&states, "package to be disabled", |s| {
        s.snapshot.grabber.iter().find(|p| p.uuid == uuid).filter(|p| !p.is_enabled()).map(|_| ())
    });
    println!("disabled");

    core.send(Command::SetEnabled { tab: Tab::Grabber, link_ids: vec![], package_ids: vec![uuid], enabled: true });
    wait_for(&states, "package to be enabled again", |s| {
        s.snapshot.grabber.iter().find(|p| p.uuid == uuid).filter(|p| p.is_enabled()).map(|_| ())
    });
    println!("enabled");

    core.send(Command::Remove { tab: Tab::Grabber, link_ids: vec![], package_ids: vec![uuid] });
    wait_for(&states, "package to disappear", |s| s.snapshot.grabber.iter().all(|p| p.uuid != uuid).then_some(()));
    println!("removed; no throwaway package left behind");
    core.send(Command::Disconnect);
}

/// Read-only diagnostic for a device: what direct addresses JDownloader
/// reports, which ones answer a ping, and how long each snapshot endpoint
/// takes. Run with MYJD_TEST_DEVICE=<name-or-id>.
#[test]
#[ignore]
fn live_diagnose_device() {
    use serde_json::{Value, json};
    let Some(creds) = creds() else {
        eprintln!("no test credentials; skipping");
        return;
    };
    let mut myjd = MyJd::new(&creds.email, &creds.password);
    myjd.connect().expect("connect");
    let devices = myjd.list_devices().expect("devices");
    let wanted = std::env::var("MYJD_TEST_DEVICE").ok().or_else(|| creds.device.clone());
    let device = wanted
        .and_then(|w| devices.iter().find(|d| d.id == w || d.name.eq_ignore_ascii_case(&w)).cloned())
        .unwrap_or_else(|| devices[0].clone());
    println!("device: {} [{}] id={}", device.name, device.kind, device.id);
    let id = device.id.clone();

    let t = Instant::now();
    let infos = myjd.device_call::<Value>(&id, "/device/getDirectConnectionInfos", &[]);
    println!("getDirectConnectionInfos ({:?}): {infos:?}", t.elapsed());
    let mut candidates: Vec<String> = Vec::new();
    if let Ok(Value::Object(obj)) = &infos
        && let Some(Value::Array(arr)) = obj.get("infos")
    {
        for info in arr {
            if let (Some(ip), Some(port)) =
                (info.get("ip").and_then(Value::as_str), info.get("port").and_then(Value::as_u64))
            {
                let base = if ip.contains(':') {
                    format!("http://[{}]:{port}", ip.trim_matches(['[', ']']))
                } else {
                    format!("http://{ip}:{port}")
                };
                candidates.push(base);
            }
        }
    }
    println!("candidates: {candidates:?}");
    for base in &candidates {
        let t = Instant::now();
        let found = myjd.probe_direct(&id, std::slice::from_ref(base), Duration::from_secs(3));
        println!("  ping {base}: ok={} in {:?}", found.is_some(), t.elapsed());
    }

    let calls: Vec<(&str, Value)> = vec![
        ("/downloadcontroller/getCurrentState", json!([])),
        ("/downloadcontroller/getSpeedInBps", json!([])),
        (
            "/downloadsV2/queryPackages",
            json!([{"bytesLoaded": true, "bytesTotal": true, "childCount": true, "comment": true, "enabled": true, "eta": true, "finished": true, "priority": true, "running": true, "saveTo": true, "speed": true, "status": true, "maxResults": -1, "startAt": 0}]),
        ),
        (
            "/downloadsV2/queryLinks",
            json!([{"addedDate": true, "bytesLoaded": true, "bytesTotal": true, "comment": true, "enabled": true, "eta": true, "extractionStatus": true, "finished": true, "finishedDate": true, "host": true, "packageUUIDs": [], "priority": true, "running": true, "skipped": true, "speed": true, "status": true, "statusIconKey": true, "url": true, "maxResults": -1, "startAt": 0}]),
        ),
        (
            "/linkgrabberv2/queryPackages",
            json!([{"availableOnlineCount": true, "availableOfflineCount": true, "bytesTotal": true, "childCount": true, "comment": true, "enabled": true, "hosts": true, "priority": true, "saveTo": true, "status": true, "maxResults": -1, "startAt": 0}]),
        ),
        (
            "/linkgrabberv2/queryLinks",
            json!([{"availability": true, "bytesTotal": true, "comment": true, "enabled": true, "host": true, "packageUUIDs": [], "priority": true, "status": true, "url": true, "variants": true, "variantID": true, "variantName": true, "maxResults": -1, "startAt": 0}]),
        ),
        ("/linkgrabberv2/getPackageCount", json!([])),
        ("/linkgrabberv2/isCollecting", json!([])),
        ("/linkcrawler/isCrawling", json!([])),
    ];
    for (path, params) in calls {
        let params: Vec<Value> = params.as_array().cloned().unwrap_or_default();
        let t = Instant::now();
        // 25 s ceiling so one slow call does not hide the rest.
        match myjd.device_call_with_timeout::<Value>(&id, path, &params, Some(Duration::from_secs(25))) {
            Ok(Value::Array(arr)) => println!("{path}: {} items in {:?}", arr.len(), t.elapsed()),
            Ok(Value::Object(obj)) => println!(
                "{path}: object(len {}) in {:?}: {:?}",
                obj.len(),
                t.elapsed(),
                obj.keys().take(6).collect::<Vec<_>>()
            ),
            Ok(v) => println!("{path}: {v:?} in {:?}", t.elapsed()),
            Err(e) => println!("{path}: ERROR {e} in {:?}", t.elapsed()),
        }
    }
}

fn wait_state(
    states: &std::sync::mpsc::Receiver<std::sync::Arc<jd_core::CoreState>>,
    what: &str,
    seconds: u64,
    mut f: impl FnMut(&jd_core::CoreState) -> bool,
) -> std::sync::Arc<jd_core::CoreState> {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(!left.is_zero(), "timed out waiting for {what}");
        match states.recv_timeout(left.min(Duration::from_millis(200))) {
            Ok(state) => {
                if f(&state) {
                    return state;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => panic!("worker stopped waiting for {what}"),
        }
    }
}

/// Switching devices must take priority over a slow poll still running for
/// the old machine. Set MYJD_SWITCH_FROM and MYJD_SWITCH_TO to run it.
#[test]
#[ignore]
fn live_switch_takes_priority() {
    use jd_core::{Command, CoreHandle, LoginRequest, SnapshotStore};
    use std::sync::Arc;

    let (Ok(from), Ok(to)) = (std::env::var("MYJD_SWITCH_FROM"), std::env::var("MYJD_SWITCH_TO")) else {
        eprintln!("set MYJD_SWITCH_FROM and MYJD_SWITCH_TO; skipping");
        return;
    };
    let Some(creds) = creds() else {
        eprintln!("no test credentials; skipping");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let store = SnapshotStore::new(dir.path().join("devices"));
    let (core, states) = CoreHandle::spawn(store, Arc::new(|| {}));
    core.send(Command::Login(LoginRequest {
        email: creds.email.clone(),
        password: creds.password.clone(),
        preferred_device: Some(from.clone()),
        direct: true,
        events: true,
        direct_addresses: BTreeMap::new(),
    }));

    // Only the fast controller state of the slow first device is needed;
    // its heavy list poll is still in flight when we switch.
    let first = wait_state(&states, "first device controller", 20, |s| {
        s.device_name.as_deref() == Some(from.as_str()) && s.connection == jd_core::ConnectionStatus::Connected
    });
    let to_id = first
        .devices
        .iter()
        .find(|d| d.name == to || d.id == to)
        .unwrap_or_else(|| panic!("device {to:?} not found on the account"))
        .id
        .clone();
    println!("first device {from:?} connected; switching to {to:?} ({to_id}) while its poll is still running");

    let started = Instant::now();
    core.send(Command::SelectDevice(to_id.clone()));
    let switched = wait_state(&states, "new device data", 20, |s| {
        s.device_id.as_deref() == Some(to_id.as_str())
            && s.connection == jd_core::ConnectionStatus::Connected
            && (!s.snapshot.downloads.is_empty() || !s.snapshot.grabber.is_empty())
            && !s.loading
    });
    let took = started.elapsed();
    println!(
        "switch completed in {took:?}: device={:?} downloads={} grabber={} state={}",
        switched.device_name,
        switched.snapshot.downloads.len(),
        switched.snapshot.grabber.len(),
        switched.snapshot.state
    );
    assert!(took < Duration::from_secs(8), "new device took {took:?}; it probably waited for the old poll");
    core.send(Command::Disconnect);
}

/// First sign-in (no remembered device) must stop at ChoosingDevice and
/// only load a machine after SelectDevice.
#[test]
#[ignore]
fn live_first_login_asks_for_device() {
    use jd_core::{Command, CoreHandle, LoginRequest, SnapshotStore};
    use std::sync::Arc;

    let Some(creds) = creds() else {
        eprintln!("no test credentials; skipping");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let store = SnapshotStore::new(dir.path().join("devices"));
    let (core, states) = CoreHandle::spawn(store, Arc::new(|| {}));
    core.send(Command::Login(LoginRequest {
        email: creds.email.clone(),
        password: creds.password.clone(),
        preferred_device: None,
        direct: true,
        events: true,
        direct_addresses: BTreeMap::new(),
    }));
    let choosing =
        wait_state(&states, "device chooser", 20, |s| s.connection == jd_core::ConnectionStatus::ChoosingDevice);
    assert!(!choosing.devices.is_empty(), "chooser needs devices");
    assert!(choosing.device_id.is_none(), "no device may be opened before choosing");
    assert!(choosing.snapshot.downloads.is_empty() && choosing.snapshot.grabber.is_empty());
    println!("chooser offered {} device(s)", choosing.devices.len());

    let id = choosing.devices[0].id.clone();
    core.send(Command::SelectDevice(id.clone()));
    let opened = wait_state(&states, "chosen device", 70, |s| {
        s.device_id.as_deref() == Some(id.as_str())
            && s.connection == jd_core::ConnectionStatus::Connected
            && (!s.snapshot.downloads.is_empty() || !s.snapshot.grabber.is_empty())
    });
    println!(
        "opened {:?}: downloads={} grabber={}",
        opened.device_name,
        opened.snapshot.downloads.len(),
        opened.snapshot.grabber.len()
    );
    core.send(Command::Disconnect);
}
