//! Formatting helpers for the table and header.

use std::time::Instant;

use jd_core::api::{Link, Package};
use jd_core::model::{Extraction, Row};
use jd_core::{ConnectionStatus, CoreState};

pub fn human_size(bytes: i64) -> String {
    if bytes <= 0 {
        return "0 B".into();
    }
    let mut v = bytes as f64;
    for unit in ["B", "KiB", "MiB", "GiB"] {
        if v < 1024.0 {
            return if unit == "B" { format!("{v:.0} {unit}") } else { format!("{v:.2} {unit}") };
        }
        v /= 1024.0;
    }
    format!("{v:.2} TiB")
}

pub fn human_speed(bytes_per_second: i64) -> String {
    if bytes_per_second <= 0 { "—".into() } else { format!("{}/s", human_size(bytes_per_second)) }
}

pub fn human_eta(seconds: i64) -> String {
    if seconds <= 0 {
        return "—".into();
    }
    let (h, m, s) = (seconds / 3600, (seconds % 3600) / 60, seconds % 60);
    if h > 0 {
        format!("{h}h {m:02}m")
    } else if m > 0 {
        format!("{m}m {s:02}s")
    } else {
        format!("{s}s")
    }
}

/// Epoch milliseconds as a UTC timestamp, without a timezone database.
pub fn human_time(epoch_ms: i64) -> String {
    if epoch_ms <= 0 {
        return "—".into();
    }
    let total_secs = epoch_ms / 1000;
    let days = total_secs.div_euclid(86_400);
    let rem = total_secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", rem / 3600, (rem % 3600) / 60)
}

/// JDownloader counts ETA in seconds while downloading, but in milliseconds
/// while an archive is being unpacked (see jdtui's notes). Hide the figure
/// when the row is not actually moving.
pub fn eta_seconds(raw: i64, extracting: bool, running: bool) -> i64 {
    if extracting {
        return raw / 1000;
    }
    if running { raw } else { 0 }
}

pub fn package_eta(pkg: &Package, extraction: Option<Extraction>) -> i64 {
    if extraction == Some(Extraction::Running) {
        let longest = pkg.links.iter().filter_map(|l| l.eta).max().unwrap_or(0);
        return eta_seconds(longest, true, false);
    }
    eta_seconds(pkg.eta.unwrap_or(0), false, pkg.is_running())
}

pub fn link_eta(link: &Link, extraction: Option<Extraction>) -> i64 {
    if extraction == Some(Extraction::Running) {
        return eta_seconds(link.eta.unwrap_or(0), true, false);
    }
    eta_seconds(link.eta.unwrap_or(0), false, link.running.unwrap_or(false))
}

pub fn package_speed(pkg: &Package) -> i64 {
    pkg.speed.filter(|s| *s > 0).unwrap_or_else(|| pkg.links.iter().filter_map(|l| l.speed).sum())
}

pub fn package_added(pkg: &Package) -> Option<i64> {
    pkg.links.iter().filter_map(|l| l.added_date).min()
}

pub fn package_host(pkg: &Package) -> String {
    if let Some(hosts) = &pkg.hosts
        && !hosts.is_empty()
    {
        return join_hosts(hosts.iter().map(String::as_str));
    }
    let mut hosts: Vec<&str> = Vec::new();
    for link in &pkg.links {
        if let Some(host) = link.host.as_deref() {
            if !host.is_empty() && !hosts.contains(&host) {
                hosts.push(host);
            }
            if hosts.len() >= 3 {
                break;
            }
        }
    }
    join_hosts(hosts.into_iter())
}

fn join_hosts<'a>(hosts: impl Iterator<Item = &'a str>) -> String {
    let hosts: Vec<&str> = hosts.filter(|h| !h.is_empty()).collect();
    match hosts.len() {
        0 => "—".into(),
        1 => hosts[0].to_string(),
        2 => format!("{}, {}", hosts[0], hosts[1]),
        _ => format!("{}, {} +{}", hosts[0], hosts[1], hosts.len() - 2),
    }
}

/// Progress fraction including local interpolation between snapshots.
pub fn progress_fraction(row: &Row, packages: &[Package], state: &CoreState, now: Instant) -> Option<f64> {
    let pkg = &packages[row.package];
    let (loaded, total, speed, finished, running) = match row.link {
        Some(i) => {
            let l = &pkg.links[i];
            (l.bytes_loaded, l.bytes_total, l.speed.unwrap_or(0), l.is_finished(), l.running.unwrap_or(false))
        }
        None => (pkg.bytes_loaded, pkg.bytes_total, package_speed(pkg), pkg.is_finished(), pkg.is_running()),
    };
    if finished {
        return Some(1.0);
    }
    let total = total?;
    if total <= 0 {
        return None;
    }
    let mut loaded = loaded.unwrap_or(0) as f64;
    let live = running
        && !state.is_paused()
        && state.connection == ConnectionStatus::Connected
        && !state.from_cache
        && state.overlay.controller.as_ref().is_none_or(|c| matches!(c.as_str(), "RUNNING" | "PAUSE"));
    if live
        && speed > 0
        && let Some(taken) = state.snapshot.taken.or(state.last_sync)
    {
        let elapsed = now.saturating_duration_since(taken).as_secs_f64();
        loaded = (loaded + speed as f64 * elapsed).min(total as f64);
    }
    Some((loaded / total as f64).clamp(0.0, 1.0))
}

/// Whole-download progress for the header: sum of loaded/total.
pub fn overall_progress(state: &CoreState, now: Instant) -> Option<f64> {
    let packages = &state.snapshot.downloads;
    let mut loaded = 0f64;
    let mut total = 0i64;
    for (i, pkg) in packages.iter().enumerate() {
        // Only unfinished, enabled downloads define the overall bar: a
        // finished or disabled package should not drag it down.
        if pkg.is_finished() || !state.overlay.enabled(pkg.uuid, pkg.is_enabled()) {
            continue;
        }
        let Some(bytes_total) = pkg.bytes_total else { continue };
        if bytes_total <= 0 {
            continue;
        }
        total += bytes_total;
        let row = Row { kind: jd_core::model::RowKind::Package, package: i, link: None };
        loaded += progress_fraction(&row, packages, state, now).unwrap_or(0.0) * bytes_total as f64;
    }
    if total > 0 { Some((loaded / total as f64).clamp(0.0, 1.0)) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_eta_read_naturally() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(1536), "1.50 KiB");
        assert_eq!(human_size(1024 * 1024 * 1024), "1.00 GiB");
        assert_eq!(human_speed(0), "—");
        assert_eq!(human_speed(1536), "1.50 KiB/s");
        assert_eq!(human_eta(0), "—");
        assert_eq!(human_eta(75), "1m 15s");
        assert_eq!(human_eta(3 * 3600 + 5 * 60), "3h 05m");
    }

    #[test]
    fn timestamp_is_1970_epoch() {
        assert_eq!(human_time(0), "—");
        assert_eq!(human_time(1_700_000_000_000), "2023-11-14 22:13");
    }
}
