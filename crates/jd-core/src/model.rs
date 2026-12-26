//! GUI-independent view model: which rows a tab shows, how they are sorted,
//! and how JDownloader's flags become a state the interface can colour.
//!
//! The state derivation follows jdtui (MIT, Copyright (c) 2026 RyLoS): the
//! strings JDownloader sends are sentences in whatever language it runs in,
//! so the state is derived from flags, the download controller and the
//! extraction queue instead.

use std::cmp::Ordering;
use std::collections::HashSet;

use crate::api::{ArchiveStatus, Link, Package};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tab {
    Downloads,
    Grabber,
}

impl Tab {
    pub fn other(self) -> Tab {
        match self {
            Tab::Downloads => Tab::Grabber,
            Tab::Grabber => Tab::Downloads,
        }
    }

    pub fn is_grabber(self) -> bool {
        self == Tab::Grabber
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RowKind {
    Package,
    Link,
}

/// Identity of a row across refreshes. Uuids repeat across kinds.
pub type RowKey = (RowKind, i64);

/// A visible row: a package, or a link of an expanded package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    pub kind: RowKind,
    pub package: usize,
    pub link: Option<usize>,
}

impl Row {
    pub fn is_package(&self) -> bool {
        self.kind == RowKind::Package
    }

    pub fn uuid(&self, packages: &[Package]) -> i64 {
        match self.link {
            None => packages[self.package].uuid,
            Some(l) => packages[self.package].links[l].uuid,
        }
    }

    pub fn key(&self, packages: &[Package]) -> RowKey {
        (self.kind, self.uuid(packages))
    }
}

/// A state the interface can colour without parsing a localised sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowState {
    Disabled,
    Offline,
    Finished,
    Extracting,
    Extracted,
    ExtractionFailed,
    ExtractQueued,
    Downloading,
    Skipped,
    Waiting,
    Queued,
}

impl RowState {
    /// i18n key; the UI translates it.
    pub fn key(self) -> &'static str {
        match self {
            RowState::Disabled => "state.disabled",
            RowState::Offline => "state.offline",
            RowState::Finished => "state.finished",
            RowState::Extracting => "state.extracting",
            RowState::Extracted => "state.extracted",
            RowState::ExtractionFailed => "state.extraction_failed",
            RowState::ExtractQueued => "state.extract_queued",
            RowState::Downloading => "state.downloading",
            RowState::Skipped => "state.skipped",
            RowState::Waiting => "state.waiting",
            RowState::Queued => "state.queued",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extraction {
    Queued,
    Running,
    Done,
    Failed,
}

const PRIORITIES: &[&str] = &["HIGHEST", "HIGH", "DEFAULT", "LOW", "LOWEST"];

pub fn priorities() -> &'static [&'static str] {
    PRIORITIES
}

fn archive_of<'a>(queue: &'a [ArchiveStatus], names: &[&str]) -> Option<&'a ArchiveStatus> {
    queue.iter().find(|archive| names.iter().any(|name| archive.states.contains_key(*name)))
}

/// The extraction state of a row, or `None` when no archive is involved.
/// Mirrors jdtui's derivation.
pub fn extraction_of(packages: &[Package], row: &Row, queue: &[ArchiveStatus]) -> Option<Extraction> {
    let package = &packages[row.package];
    let names: Vec<&str> = match row.link {
        Some(l) => vec![package.links[l].name.as_str()],
        None => package.links.iter().map(|l| l.name.as_str()).collect(),
    };
    if let Some(archive) = archive_of(queue, &names) {
        return Some(match archive.controller_status.as_deref() {
            Some("RUNNING") => Extraction::Running,
            _ => Extraction::Queued,
        });
    }
    let reported: Vec<&str> = match row.link {
        Some(l) => package.links[l].extraction_status.as_deref().into_iter().collect(),
        None => package.links.iter().filter_map(|l| l.extraction_status.as_deref()).collect(),
    };
    if reported.iter().any(|s| s.starts_with("ERROR")) {
        return Some(Extraction::Failed);
    }
    // One extracted archive says nothing about a package still coming down:
    // the rest of it may hold archives nobody has opened yet.
    let settled = row.link.is_some() || package.is_finished();
    (settled && reported.contains(&"SUCCESSFUL")).then_some(Extraction::Done)
}

pub fn package_state(package: &Package, downloading: bool, extraction: Option<Extraction>, enabled: bool) -> RowState {
    if !enabled {
        return RowState::Disabled;
    }
    if let Some(extraction) = extraction {
        return match extraction {
            Extraction::Queued => RowState::ExtractQueued,
            Extraction::Running => RowState::Extracting,
            Extraction::Done => RowState::Extracted,
            Extraction::Failed => RowState::ExtractionFailed,
        };
    }
    if package.is_finished() {
        RowState::Finished
    } else if package.is_running() {
        RowState::Downloading
    } else if downloading {
        RowState::Waiting
    } else {
        RowState::Queued
    }
}

pub fn link_state(
    link: &Link,
    package: &Package,
    downloading: bool,
    extraction: Option<Extraction>,
    enabled: bool,
) -> RowState {
    if link.is_offline() {
        // Checked before enabled: JDownloader disables a link whose file is
        // gone, and "Disabled" would hide the reason.
        return RowState::Offline;
    }
    if !enabled {
        return RowState::Disabled;
    }
    if let Some(extraction) = extraction {
        return match extraction {
            Extraction::Queued => RowState::ExtractQueued,
            Extraction::Running => RowState::Extracting,
            Extraction::Done => RowState::Extracted,
            Extraction::Failed => RowState::ExtractionFailed,
        };
    }
    if link.is_finished() {
        RowState::Finished
    } else if link.running.unwrap_or(false) {
        RowState::Downloading
    } else if link.skipped.unwrap_or(false) {
        RowState::Skipped
    } else if package.is_running() || downloading {
        RowState::Waiting
    } else {
        RowState::Queued
    }
}

/// Name order that reads numbers as numbers, so episode 2 comes before
/// episode 10, and ignores case.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    fn chunks(s: &str) -> Vec<(bool, String)> {
        let mut out: Vec<(bool, String)> = Vec::new();
        for c in s.chars() {
            let digit = c.is_ascii_digit();
            match out.last_mut() {
                Some((d, text)) if *d == digit => text.extend(c.to_lowercase()),
                _ => out.push((digit, c.to_lowercase().collect())),
            }
        }
        out
    }
    let (x, y) = (chunks(a), chunks(b));
    for (p, q) in x.iter().zip(y.iter()) {
        let order = if p.0 && q.0 {
            let (m, n) = (p.1.trim_start_matches('0'), q.1.trim_start_matches('0'));
            m.len().cmp(&n.len()).then_with(|| m.cmp(n))
        } else {
            p.1.cmp(&q.1)
        };
        if order.is_ne() {
            return order;
        }
    }
    x.len().cmp(&y.len())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortKey {
    #[default]
    Server,
    Name,
    Size,
    Progress,
    Speed,
    Eta,
    Added,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sort {
    pub key: SortKey,
    pub descending: bool,
}

impl Sort {
    pub fn toggle(&mut self, key: SortKey) {
        if self.key == key {
            self.descending = !self.descending;
        } else {
            *self = Sort { key, descending: false };
        }
    }

    pub fn clear(&mut self) {
        *self = Sort::default();
    }
}

fn matches(needle: &str, value: Option<&str>) -> bool {
    needle.is_empty() || value.is_some_and(|s| s.to_lowercase().contains(needle))
}

fn link_matches(link: &Link, needle: &str) -> bool {
    matches(needle, Some(&link.name))
        || matches(needle, link.host.as_deref())
        || matches(needle, link.status.as_deref())
}

fn package_matches(pkg: &Package, needle: &str) -> bool {
    matches(needle, Some(&pkg.name))
        || matches(needle, pkg.status.as_deref())
        || matches(needle, pkg.save_to.as_deref())
        || pkg.hosts.iter().flatten().any(|h| matches(needle, Some(h)))
}

fn added_date_of_package(pkg: &Package) -> i64 {
    pkg.links.iter().filter_map(|l| l.added_date).min().unwrap_or(0)
}

fn compare_package(a: &Package, b: &Package, key: SortKey) -> Ordering {
    match key {
        SortKey::Server => Ordering::Equal,
        SortKey::Name => natural_cmp(&a.name, &b.name),
        SortKey::Size => a.bytes_total.unwrap_or(0).cmp(&b.bytes_total.unwrap_or(0)),
        SortKey::Progress => a.progress().partial_cmp(&b.progress()).unwrap_or(Ordering::Equal),
        SortKey::Speed => a.speed.unwrap_or(0).cmp(&b.speed.unwrap_or(0)),
        SortKey::Eta => a.eta.unwrap_or(i64::MAX).cmp(&b.eta.unwrap_or(i64::MAX)),
        SortKey::Added => added_date_of_package(a).cmp(&added_date_of_package(b)),
    }
}

fn compare_link(a: &Link, b: &Link, key: SortKey) -> Ordering {
    match key {
        SortKey::Server => Ordering::Equal,
        SortKey::Name => natural_cmp(&a.name, &b.name),
        SortKey::Size => a.bytes_total.unwrap_or(0).cmp(&b.bytes_total.unwrap_or(0)),
        SortKey::Progress => a.progress().partial_cmp(&b.progress()).unwrap_or(Ordering::Equal),
        SortKey::Speed => a.speed.unwrap_or(0).cmp(&b.speed.unwrap_or(0)),
        SortKey::Eta => a.eta.unwrap_or(i64::MAX).cmp(&b.eta.unwrap_or(i64::MAX)),
        SortKey::Added => a.added_date.unwrap_or(0).cmp(&b.added_date.unwrap_or(0)),
    }
}

/// Build the flat list of visible rows. Only expanded packages contribute
/// link rows; collapsed packages are one row. `hidden` contains optimistic
/// removals (uuids of packages or links).
pub fn build_rows(
    packages: &[Package],
    expanded: &HashSet<i64>,
    filter: &str,
    sort: Sort,
    hidden: &HashSet<i64>,
) -> Vec<Row> {
    let needle = filter.trim().to_lowercase();
    let mut order: Vec<usize> = (0..packages.len())
        .filter(|&i| {
            !hidden.contains(&packages[i].uuid)
                && (needle.is_empty()
                    || package_matches(&packages[i], &needle)
                    || packages[i].links.iter().any(|l| !hidden.contains(&l.uuid) && link_matches(l, &needle)))
        })
        .collect();
    if sort.key != SortKey::Server {
        order.sort_by(|&a, &b| compare_package(&packages[a], &packages[b], sort.key));
        if sort.descending {
            order.reverse();
        }
    }

    let mut rows = Vec::new();
    for p in order {
        let pkg = &packages[p];
        let pkg_matches = needle.is_empty() || package_matches(pkg, &needle);
        let mut links: Vec<usize> = (0..pkg.links.len())
            .filter(|&l| !hidden.contains(&pkg.links[l].uuid) && (pkg_matches || link_matches(&pkg.links[l], &needle)))
            .collect();
        if !pkg_matches && links.is_empty() {
            continue;
        }
        rows.push(Row { kind: RowKind::Package, package: p, link: None });
        if expanded.contains(&pkg.uuid) {
            if sort.key != SortKey::Server {
                links.sort_by(|&a, &b| compare_link(&pkg.links[a], &pkg.links[b], sort.key));
                if sort.descending {
                    links.reverse();
                }
            }
            rows.extend(links.into_iter().map(|l| Row { kind: RowKind::Link, package: p, link: Some(l) }));
        }
    }
    rows
}

/// (link ids, package ids) for a set of rows, as the API takes them.
pub fn collect_ids(packages: &[Package], rows: &[Row]) -> (Vec<i64>, Vec<i64>) {
    let mut links = Vec::new();
    let mut pkgs = Vec::new();
    for row in rows {
        match row.link {
            None => pkgs.push(packages[row.package].uuid),
            Some(l) => links.push(packages[row.package].links[l].uuid),
        }
    }
    (links, pkgs)
}

/// What to ask JDownloader to move for a reorder action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reorder {
    Packages { packages: Vec<i64>, after: i64 },
    Links { links: Vec<i64>, after: i64, package: i64 },
}

/// Plan moving the selection one slot up or down in server order.
///
/// Only homogeneous selections are supported: packages (contiguous in the
/// package list) or links from one package (contiguous inside it). Anything
/// else returns `None`, which disables the move buttons.
pub fn plan_reorder(packages: &[Package], link_ids: &[i64], package_ids: &[i64], up: bool) -> Option<Reorder> {
    if (link_ids.is_empty() && package_ids.is_empty()) || (!link_ids.is_empty() && !package_ids.is_empty()) {
        return None;
    }

    if !package_ids.is_empty() {
        let mut positions: Vec<usize> =
            package_ids.iter().map(|id| packages.iter().position(|pkg| pkg.uuid == *id)).collect::<Option<Vec<_>>>()?;
        positions.sort_unstable();
        if positions.windows(2).any(|w| w[1] != w[0] + 1) {
            return None;
        }
        let first = *positions.first()?;
        let last = *positions.last()?;
        if (up && first == 0) || (!up && last + 1 >= packages.len()) {
            return None;
        }
        let after = if up { if first >= 2 { packages[first - 2].uuid } else { -1 } } else { packages[last + 1].uuid };
        let selected = positions.iter().map(|&i| packages[i].uuid).collect();
        return Some(Reorder::Packages { packages: selected, after });
    }

    // Links: find each one and require they all belong to the same package.
    let mut package_pos: Option<usize> = None;
    let mut positions: Vec<usize> = Vec::with_capacity(link_ids.len());
    for id in link_ids {
        let mut found = None;
        for (pi, pkg) in packages.iter().enumerate() {
            if let Some(li) = pkg.links.iter().position(|link| link.uuid == *id) {
                found = Some((pi, li));
                break;
            }
        }
        let (pi, li) = found?;
        if package_pos.is_some_and(|current| current != pi) {
            return None;
        }
        package_pos = Some(pi);
        positions.push(li);
    }
    positions.sort_unstable();
    if positions.windows(2).any(|w| w[1] != w[0] + 1) {
        return None;
    }
    let pi = package_pos?;
    let pkg = &packages[pi];
    let first = *positions.first()?;
    let last = *positions.last()?;
    if (up && first == 0) || (!up && last + 1 >= pkg.links.len()) {
        return None;
    }
    let after = if up { if first >= 2 { pkg.links[first - 2].uuid } else { -1 } } else { pkg.links[last + 1].uuid };
    let links = positions.iter().map(|&i| pkg.links[i].uuid).collect();
    Some(Reorder::Links { links, after, package: pkg.uuid })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkg(uuid: i64, name: &str, size: i64, links: &[(&str, i64)]) -> Package {
        Package {
            uuid,
            name: name.into(),
            bytes_total: Some(size),
            child_count: Some(links.len() as i64),
            enabled: Some(true),
            links: links
                .iter()
                .map(|(n, u)| Link {
                    uuid: *u,
                    name: (*n).into(),
                    package_uuid: uuid,
                    enabled: Some(true),
                    bytes_total: Some(10),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn natural_order_reads_numbers() {
        let mut v = vec!["Ep 10", "Ep 2", "ep 1", "Specials"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["ep 1", "Ep 2", "Ep 10", "Specials"]);
    }

    #[test]
    fn collapsed_packages_are_one_row_and_expanded_show_links() {
        let pkgs = vec![pkg(1, "A", 20, &[("a1", 11), ("a2", 12)]), pkg(2, "B", 10, &[("b1", 21)])];
        let expanded = HashSet::from([1]);
        let rows = build_rows(&pkgs, &expanded, "", Sort::default(), &HashSet::new());
        assert_eq!(rows.len(), 4);
        assert!(rows[0].is_package());
        assert_eq!(rows[1].link, Some(0));
        assert_eq!(rows[2].link, Some(1));
        assert_eq!(rows[3].package, 1);
    }

    #[test]
    fn filter_keeps_package_and_only_matching_links() {
        let pkgs = vec![pkg(1, "Show", 20, &[("alpha", 11), ("beta", 12)])];
        let expanded = HashSet::from([1]);
        let rows = build_rows(&pkgs, &expanded, "beta", Sort::default(), &HashSet::new());
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].link, Some(1));
    }

    #[test]
    fn sorting_by_size_moves_links_inside_package() {
        let mut pkgs = vec![pkg(1, "A", 20, &[("small", 11), ("big", 12)])];
        pkgs[0].links[0].bytes_total = Some(1);
        pkgs[0].links[1].bytes_total = Some(100);
        let expanded = HashSet::from([1]);
        let rows = build_rows(&pkgs, &expanded, "", Sort { key: SortKey::Size, descending: true }, &HashSet::new());
        assert_eq!(rows[1].link, Some(1));
        assert_eq!(rows[2].link, Some(0));
    }

    #[test]
    fn fifty_thousand_links_stay_flat_until_a_package_is_expanded() {
        let mut pkgs = Vec::new();
        let mut next_link = 1_000_000i64;
        for p in 0..500 {
            let links: Vec<Link> = (0..100)
                .map(|l| {
                    next_link += 1;
                    Link {
                        uuid: next_link,
                        name: format!("file-{p}-{l}.bin"),
                        package_uuid: p as i64 + 1,
                        enabled: Some(true),
                        bytes_total: Some(1_000_000),
                        ..Default::default()
                    }
                })
                .collect();
            pkgs.push(Package {
                uuid: p as i64 + 1,
                name: format!("Package {p}"),
                bytes_total: Some(100_000_000),
                child_count: Some(100),
                enabled: Some(true),
                links,
                ..Default::default()
            });
        }
        let started = std::time::Instant::now();
        let rows = build_rows(&pkgs, &HashSet::new(), "", Sort::default(), &HashSet::new());
        assert_eq!(rows.len(), 500, "collapsed packages must be one row each");
        let filtered = build_rows(&pkgs, &HashSet::new(), "Package 499", Sort::default(), &HashSet::new());
        assert_eq!(filtered.len(), 1);
        let expanded = HashSet::from([1]);
        let rows = build_rows(&pkgs, &expanded, "", Sort::default(), &HashSet::new());
        assert_eq!(rows.len(), 600, "only the expanded package contributes links");
        assert!(
            started.elapsed().as_secs_f64() < 5.0,
            "row building must not be pathological: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn hidden_package_and_link_disappear() {
        let pkgs = vec![pkg(1, "A", 20, &[("a1", 11), ("a2", 12)]), pkg(2, "B", 10, &[("b1", 21)])];
        let expanded = HashSet::from([1]);
        let hidden = HashSet::from([11, 2]);
        let rows = build_rows(&pkgs, &expanded, "", Sort::default(), &hidden);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].uuid(&pkgs), 1);
        assert_eq!(rows[1].uuid(&pkgs), 12);
    }

    #[test]
    fn reorder_packages_moves_groups_one_slot() {
        let pkgs = vec![pkg(1, "A", 10, &[]), pkg(2, "B", 10, &[]), pkg(3, "C", 10, &[])];
        assert_eq!(plan_reorder(&pkgs, &[], &[3], true), Some(Reorder::Packages { packages: vec![3], after: 1 }));
        assert_eq!(plan_reorder(&pkgs, &[], &[1], false), Some(Reorder::Packages { packages: vec![1], after: 2 }));
        assert_eq!(
            plan_reorder(&pkgs, &[], &[2, 3], true),
            Some(Reorder::Packages { packages: vec![2, 3], after: -1 })
        );
        assert_eq!(plan_reorder(&pkgs, &[], &[1], true), None);
        assert_eq!(plan_reorder(&pkgs, &[], &[3], false), None);
        assert_eq!(plan_reorder(&pkgs, &[], &[1, 3], true), None);
    }

    #[test]
    fn reorder_links_stays_inside_one_package() {
        let pkgs = vec![pkg(1, "A", 20, &[("a1", 11), ("a2", 12), ("a3", 13)]), pkg(2, "B", 10, &[("b1", 21)])];
        assert_eq!(
            plan_reorder(&pkgs, &[13], &[], true),
            Some(Reorder::Links { links: vec![13], after: 11, package: 1 })
        );
        assert_eq!(
            plan_reorder(&pkgs, &[11], &[], false),
            Some(Reorder::Links { links: vec![11], after: 12, package: 1 })
        );
        assert_eq!(plan_reorder(&pkgs, &[11], &[], true), None);
        assert_eq!(plan_reorder(&pkgs, &[13], &[], false), None);
        assert_eq!(plan_reorder(&pkgs, &[11, 12], &[], true), None);
        assert_eq!(plan_reorder(&pkgs, &[11, 21], &[], true), None);
        assert_eq!(plan_reorder(&pkgs, &[11], &[1], true), None);
    }
}
