//! Virtualised tree table for the Downloads and LinkGrabber tabs, plus
//! selection/context-menu handling. Rows are flattened once per snapshot
//! and only the visible ones are drawn by egui_extras.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use eframe::egui::{self, Align, Layout, RichText, Sense, Ui};
use egui_extras::{Column, TableBuilder};
use egui_phosphor::regular as icon;
use jd_core::api::{ArchiveToggle, CleanupAction, Link, Package};
use jd_core::model::{
    Extraction, Reorder, Row, RowKey, RowKind, RowState, Sort, SortKey, Tab, build_rows, collect_ids, extraction_of,
    link_state, package_state, plan_reorder, priorities,
};
use jd_core::{ConnectionStatus, CoreState};

use crate::app::{App, Dialog, MenuAction, UiEvent, row_enabled_effective, tab_index, tab_packages};
use crate::format::{
    human_eta, human_size, human_speed, human_time, link_eta, package_added, package_eta, package_host, package_speed,
    progress_fraction,
};
use crate::i18n::{Lang, priority_label, tr};
use crate::theme::{self, ROW_GAP};

impl App {
    pub(crate) fn filter_for(&self, tab: Tab) -> &str {
        match tab {
            Tab::Downloads => &self.filter_downloads,
            Tab::Grabber => &self.filter_grabber,
        }
    }

    pub(crate) fn sort_for(&self, tab: Tab) -> Sort {
        match tab {
            Tab::Downloads => self.sort_downloads,
            Tab::Grabber => self.sort_grabber,
        }
    }

    pub(crate) fn ensure_rows(&mut self, tab: Tab) {
        let idx = tab_index(tab);
        let revision = self.state.revision;
        if self.rows_view_gen[idx] == self.view_gen && self.rows_rev[idx] == Some(revision) {
            return;
        }
        let state = Arc::clone(&self.state);
        let packages = tab_packages(&state, tab);
        let rows =
            build_rows(packages, &self.expanded[idx], self.filter_for(tab), self.sort_for(tab), &state.overlay.hidden);
        self.rows_cache[idx] = rows;
        self.rows_rev[idx] = Some(revision);
        self.rows_view_gen[idx] = self.view_gen;

        if !self.selection.is_empty() || self.anchor.is_some() {
            let visible: HashSet<RowKey> = self.rows_cache[idx].iter().map(|r| r.key(packages)).collect();
            self.selection.retain(|k| visible.contains(k));
            if self.anchor.is_some_and(|k| !visible.contains(&k)) {
                self.anchor = None;
            }
        }
    }

    pub(crate) fn selected_rows(&self, tab: Tab) -> Vec<Row> {
        let idx = tab_index(tab);
        let state = Arc::clone(&self.state);
        let packages = tab_packages(&state, tab);
        self.rows_cache[idx].iter().copied().filter(|r| self.selection.contains(&r.key(packages))).collect()
    }

    fn toggle_expand(&mut self, tab: Tab, uuid: i64) {
        let set = &mut self.expanded[tab_index(tab)];
        if !set.remove(&uuid) {
            set.insert(uuid);
        }
        self.view_gen = self.view_gen.wrapping_add(1);
        self.sync_expanded();
    }

    pub(crate) fn apply_ui_event(&mut self, tab: Tab, event: UiEvent) {
        let idx = tab_index(tab);
        match event {
            UiEvent::Sort(key) => {
                let sort = match tab {
                    Tab::Downloads => &mut self.sort_downloads,
                    Tab::Grabber => &mut self.sort_grabber,
                };
                if sort.key == key && sort.descending {
                    sort.clear();
                } else {
                    sort.toggle(key);
                }
                self.view_gen = self.view_gen.wrapping_add(1);
            }
            UiEvent::Click { row, toggle, range } => {
                let state = Arc::clone(&self.state);
                let packages = tab_packages(&state, tab);
                let key = row.key(packages);
                if range {
                    if let Some(anchor) = self.anchor {
                        let rows = &self.rows_cache[idx];
                        let anchor_pos = rows.iter().position(|r| r.key(packages) == anchor);
                        let click_pos = rows.iter().position(|r| r.key(packages) == key);
                        if let (Some(a), Some(b)) = (anchor_pos, click_pos) {
                            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                            self.selection.clear();
                            for r in &rows[lo..=hi] {
                                self.selection.insert(r.key(packages));
                            }
                            return;
                        }
                    }
                    self.selection.clear();
                    self.selection.insert(key);
                    self.anchor = Some(key);
                } else if toggle {
                    if !self.selection.remove(&key) {
                        self.selection.insert(key);
                    }
                    self.anchor = Some(key);
                } else {
                    self.selection.clear();
                    self.selection.insert(key);
                    self.anchor = Some(key);
                }
            }
            UiEvent::RightClick { row } => {
                let state = Arc::clone(&self.state);
                let packages = tab_packages(&state, tab);
                let key = row.key(packages);
                if !self.selection.contains(&key) {
                    self.selection.clear();
                    self.selection.insert(key);
                    self.anchor = Some(key);
                }
            }
            UiEvent::DoubleClick { row } => {
                if row.is_package() {
                    let uuid = tab_packages(&self.state, tab)[row.package].uuid;
                    self.toggle_expand(tab, uuid);
                }
            }
            UiEvent::ToggleExpand(uuid) => self.toggle_expand(tab, uuid),
            UiEvent::Menu(action) => self.apply_menu_action(tab, action),
        }
    }

    pub(crate) fn apply_menu_action(&mut self, tab: Tab, action: MenuAction) {
        self.ensure_rows(tab);
        let targets = self.selected_rows(tab);
        if targets.is_empty() {
            return;
        }
        let state = Arc::clone(&self.state);
        let packages = tab_packages(&state, tab);
        let (link_ids, package_ids) = collect_ids(packages, &targets);
        match action {
            MenuAction::SetEnabled(enabled) => {
                self.core.send(jd_core::Command::SetEnabled { tab, link_ids, package_ids, enabled })
            }
            MenuAction::Force => self.core.send(jd_core::Command::ForceDownload { link_ids, package_ids }),
            MenuAction::Reset => self.core.send(jd_core::Command::Reset { link_ids, package_ids }),
            MenuAction::Priority(priority) => {
                self.core.send(jd_core::Command::SetPriority { tab, link_ids, package_ids, priority })
            }
            MenuAction::Remove => self.request_remove(tab, link_ids, package_ids, targets.len()),
            MenuAction::MoveToDownloads => self.core.send(jd_core::Command::MoveToDownloads { link_ids, package_ids }),
            MenuAction::Rename => {
                if targets.len() != 1 {
                    return;
                }
                let row = targets[0];
                let pkg = &packages[row.package];
                let (key, current) = match row.link {
                    Some(i) => {
                        let link = &pkg.links[i];
                        ((RowKind::Link, link.uuid), state.overlay.name(link.uuid, &link.name).to_string())
                    }
                    None => ((RowKind::Package, pkg.uuid), state.overlay.name(pkg.uuid, &pkg.name).to_string()),
                };
                self.dialog = Some(Dialog::Rename { tab, target: key, name: current, error: None });
            }
            MenuAction::CheckOnlineStatus => {
                self.core.send(jd_core::Command::CheckOnlineStatus { tab, link_ids, package_ids })
            }
            MenuAction::ShowDownloadUrls => {
                self.core.send(jd_core::Command::ShowDownloadUrls { tab, link_ids, package_ids })
            }
            MenuAction::SetDownloadPath => {
                // The API only changes folders per package; a link-only
                // selection therefore applies to the packages containing it.
                let mut package_ids = package_ids;
                if package_ids.is_empty() {
                    package_ids = targets.iter().map(|r| packages[r.package].uuid).collect();
                    package_ids.sort_unstable();
                    package_ids.dedup();
                }
                self.dialog = Some(Dialog::DownloadPath { tab, package_ids, path: String::new(), error: None });
            }
            MenuAction::SetDownloadPassword => {
                self.dialog = Some(Dialog::DownloadPassword { tab, link_ids, package_ids, password: String::new() });
            }
            MenuAction::SetStopMark(link_id) => self.core.send(jd_core::Command::SetStopMark { link_id }),
            MenuAction::RemoveStopMark => self.core.send(jd_core::Command::RemoveStopMark),
            MenuAction::Resume => self.core.send(jd_core::Command::Resume { link_ids, package_ids }),
            MenuAction::MoveToNewPackage => {
                let directory = default_move_directory(packages, &targets);
                self.dialog = Some(Dialog::MoveToNewPackage {
                    tab,
                    link_ids,
                    package_ids,
                    name: String::new(),
                    directory,
                    error: None,
                });
            }
            MenuAction::SplitByHoster => self.core.send(jd_core::Command::SplitByHoster { tab, link_ids, package_ids }),
            MenuAction::ExtractNow => self.core.send(jd_core::Command::ExtractNow { link_ids, package_ids }),
            MenuAction::AddArchivePassword => {
                self.dialog = Some(Dialog::ArchivePassword { password: String::new(), error: None });
            }
            MenuAction::SetExtractionFolder => {
                self.dialog =
                    Some(Dialog::ExtractionFolder { link_ids, package_ids, path: String::new(), error: None });
            }
            MenuAction::ToggleArchiveSetting(toggle) => {
                self.core.send(jd_core::Command::ToggleArchiveSetting { link_ids, package_ids, toggle })
            }
            MenuAction::Cleanup(cleanup) => {
                self.core.send(jd_core::Command::Cleanup { link_ids, package_ids, action: cleanup })
            }
            MenuAction::MoveUp | MenuAction::MoveDown => {
                let up = matches!(action, MenuAction::MoveUp);
                if let Some(plan) = plan_reorder(packages, &link_ids, &package_ids, up) {
                    match plan {
                        Reorder::Packages { packages, after } => {
                            self.core.send(jd_core::Command::MovePackages { tab, package_ids: packages, after })
                        }
                        Reorder::Links { links, after, package } => self.core.send(jd_core::Command::MoveLinks {
                            tab,
                            link_ids: links,
                            after,
                            package_id: package,
                        }),
                    }
                }
            }
        }
    }

    pub(crate) fn table_ui(&mut self, ui: &mut Ui, tab: Tab) {
        self.ensure_rows(tab);
        let idx = tab_index(tab);
        let rows = std::mem::take(&mut self.rows_cache[idx]);
        let state = Arc::clone(&self.state);
        let lang = self.lang;
        let packages = tab_packages(&state, tab);
        let selection = self.selection.clone();
        let expanded = self.expanded[idx].clone();
        let sort = self.sort_for(tab);
        let available = state.connection == ConnectionStatus::Connected;
        let ctx = ui.ctx().clone();
        let now = Instant::now();
        let mut events: Vec<UiEvent> = Vec::new();

        let pending_reveal = self.pending_reveal.take();
        if rows.is_empty() {
            self.rows_cache[idx] = rows;
            self.empty_table_message(ui, tab);
            return;
        }

        // The package properties panel shrinks the table when it opens. If a
        // package near the bottom is now hidden behind it, scroll just enough
        // to keep the selected row (plus one row of margin when possible) in
        // view. Only done on the frame the panel appears, so later manual
        // scrolling is left alone.
        let reveal_row = pending_reveal.and_then(|(pending_tab, key)| {
            if pending_tab != tab {
                return None;
            }
            let index = rows.iter().position(|row| row.key(packages) == key)?;
            Some((index + 1).min(rows.len().saturating_sub(1)))
        });

        let available_width = ui.available_width();
        // Key the table state on the scale actually used by this pass:
        // set_zoom_factor takes effect at the end of the pass, so using the
        // configured percentage here would store widths under the new zoom
        // while the layout still has the old size.
        let zoom = (ui.ctx().pixels_per_point() * 100.0).round() as u32;
        let min_width = if tab == Tab::Downloads { 1100.0 } else { 880.0 };
        let mut draw_table = |ui: &mut Ui| {
            // Rows are click/double-click targets; draggable label selection
            // would swallow those gestures.
            ui.style_mut().interaction.selectable_labels = false;
            if tab == Tab::Downloads {
                let builder = TableBuilder::new(ui)
                    .id_salt(format!("downloads_table_{zoom}"))
                    .striped(true)
                    .resizable(true)
                    .cell_layout(Layout::left_to_right(Align::Center))
                    .sense(Sense::click())
                    .column(Column::remainder().at_least(240.0).clip(true))
                    .column(Column::initial(95.0).at_least(60.0).clip(true))
                    .column(Column::initial(105.0).at_least(80.0).clip(true))
                    .column(Column::initial(85.0).at_least(60.0).clip(true))
                    .column(Column::initial(130.0).at_least(90.0))
                    .column(Column::initial(92.0).at_least(70.0))
                    .column(Column::initial(78.0).at_least(60.0))
                    .column(Column::initial(118.0).at_least(85.0).clip(true))
                    .column(Column::initial(122.0).at_least(90.0).clip(true));
                let builder = if let Some(row) = reveal_row { builder.scroll_to_row(row, None) } else { builder };
                builder
                    .header(28.0, |mut header| {
                        header.col(|ui| header_cell(ui, tr(lang, "col.name"), Some(SortKey::Name), sort, &mut events));
                        header.col(|ui| header_cell(ui, tr(lang, "col.host"), None, sort, &mut events));
                        header.col(|ui| header_cell(ui, tr(lang, "col.availability"), None, sort, &mut events));
                        header.col(|ui| header_cell(ui, tr(lang, "col.size"), Some(SortKey::Size), sort, &mut events));
                        header.col(|ui| {
                            header_cell(ui, tr(lang, "col.progress"), Some(SortKey::Progress), sort, &mut events)
                        });
                        header
                            .col(|ui| header_cell(ui, tr(lang, "col.speed"), Some(SortKey::Speed), sort, &mut events));
                        header.col(|ui| header_cell(ui, tr(lang, "col.eta"), Some(SortKey::Eta), sort, &mut events));
                        header.col(|ui| header_cell(ui, tr(lang, "col.status"), None, sort, &mut events));
                        header
                            .col(|ui| header_cell(ui, tr(lang, "col.added"), Some(SortKey::Added), sort, &mut events));
                    })
                    .body(|body| {
                        body.rows(ROW_GAP, rows.len(), |row| {
                            draw_table_row(
                                row,
                                tab,
                                lang,
                                &state,
                                packages,
                                &rows,
                                &selection,
                                &expanded,
                                available,
                                &ctx,
                                now,
                                &mut events,
                            );
                        });
                    });
            } else {
                let builder = TableBuilder::new(ui)
                    .id_salt(format!("grabber_table_{zoom}"))
                    .striped(true)
                    .resizable(true)
                    .cell_layout(Layout::left_to_right(Align::Center))
                    .sense(Sense::click())
                    .column(Column::remainder().at_least(260.0).clip(true))
                    .column(Column::initial(120.0).at_least(80.0).clip(true))
                    .column(Column::initial(105.0).at_least(80.0).clip(true))
                    .column(Column::initial(90.0).at_least(60.0).clip(true))
                    .column(Column::initial(130.0).at_least(90.0).clip(true))
                    .column(Column::initial(130.0).at_least(90.0).clip(true));
                let builder = if let Some(row) = reveal_row { builder.scroll_to_row(row, None) } else { builder };
                builder
                    .header(28.0, |mut header| {
                        header.col(|ui| header_cell(ui, tr(lang, "col.name"), Some(SortKey::Name), sort, &mut events));
                        header.col(|ui| header_cell(ui, tr(lang, "col.host"), None, sort, &mut events));
                        header.col(|ui| header_cell(ui, tr(lang, "col.availability"), None, sort, &mut events));
                        header.col(|ui| header_cell(ui, tr(lang, "col.size"), Some(SortKey::Size), sort, &mut events));
                        header.col(|ui| header_cell(ui, tr(lang, "col.status"), None, sort, &mut events));
                        header
                            .col(|ui| header_cell(ui, tr(lang, "col.added"), Some(SortKey::Added), sort, &mut events));
                    })
                    .body(|body| {
                        body.rows(ROW_GAP, rows.len(), |row| {
                            draw_table_row(
                                row,
                                tab,
                                lang,
                                &state,
                                packages,
                                &rows,
                                &selection,
                                &expanded,
                                available,
                                &ctx,
                                now,
                                &mut events,
                            );
                        });
                    });
            }
        };
        if available_width >= min_width {
            draw_table(ui);
        } else {
            egui::ScrollArea::horizontal()
                .id_salt(format!(
                    "{}_hscroll_{zoom}",
                    match tab {
                        Tab::Downloads => "downloads",
                        Tab::Grabber => "grabber",
                    }
                ))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_min_width(min_width);
                    ui.set_max_width(min_width);
                    draw_table(ui);
                });
        }

        self.rows_cache[idx] = rows;
        for event in events {
            self.apply_ui_event(tab, event);
        }
    }

    fn empty_table_message(&self, ui: &mut Ui, tab: Tab) {
        let lang = self.lang;
        let packages = tab_packages(&self.state, tab);
        let has_filter = !self.filter_for(tab).trim().is_empty();
        let loading = self.state.loading && self.state.connection != ConnectionStatus::Offline;
        let text = if loading && packages.is_empty() {
            tr(lang, "no.loading")
        } else if has_filter && !packages.is_empty() {
            tr(lang, "no.results")
        } else {
            match tab {
                Tab::Downloads => tr(lang, "no.downloads"),
                Tab::Grabber => tr(lang, "no.grabber"),
            }
        };
        ui.add_space(60.0);
        ui.vertical_centered(|ui| {
            if loading && packages.is_empty() {
                ui.spinner();
            } else {
                ui.label(RichText::new(icon::TRAY).size(36.0).color(theme::MUTED));
            }
            ui.add_space(8.0);
            ui.label(RichText::new(text).color(theme::MUTED));
        });
    }
}

fn row_extraction(state: &CoreState, packages: &[Package], row: &Row) -> Option<Extraction> {
    extraction_of(packages, row, &state.snapshot.extracting)
}

fn row_effective_state(state: &CoreState, packages: &[Package], row: &Row) -> RowState {
    let pkg = &packages[row.package];
    let extraction = row_extraction(state, packages, row);
    let downloading = state.is_running();
    match row.link {
        Some(i) => {
            let link = &pkg.links[i];
            let enabled = state.overlay.enabled(link.uuid, link.is_enabled());
            link_state(link, pkg, downloading, extraction, enabled)
        }
        None => {
            let enabled = state.overlay.enabled(pkg.uuid, pkg.is_enabled());
            package_state(pkg, downloading, extraction, enabled)
        }
    }
}

fn display_name<'a>(state: &'a CoreState, packages: &'a [Package], row: &Row) -> &'a str {
    let pkg = &packages[row.package];
    match row.link {
        Some(i) => {
            let link = &pkg.links[i];
            state.overlay.name(link.uuid, &link.name)
        }
        None => state.overlay.name(pkg.uuid, &pkg.name),
    }
}

fn header_cell(ui: &mut Ui, label: &str, key: Option<SortKey>, sort: Sort, events: &mut Vec<UiEvent>) {
    match key {
        Some(key) => {
            let active = sort.key == key;
            let arrow = if active {
                if sort.descending { format!(" {}", icon::ARROW_DOWN) } else { format!(" {}", icon::ARROW_UP) }
            } else {
                String::new()
            };
            let text = RichText::new(format!("{label}{arrow}")).strong().color(if active {
                theme::ACCENT
            } else {
                theme::TEXT
            });
            if ui.add(egui::Button::new(text).frame(false)).clicked() {
                events.push(UiEvent::Sort(key));
            }
        }
        None => {
            ui.label(RichText::new(label).strong().color(theme::MUTED));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_table_row(
    mut row: egui_extras::TableRow<'_, '_>,
    tab: Tab,
    lang: Lang,
    state: &CoreState,
    packages: &[Package],
    rows: &[Row],
    selection: &HashSet<RowKey>,
    expanded: &HashSet<i64>,
    available: bool,
    ctx: &egui::Context,
    now: Instant,
    events: &mut Vec<UiEvent>,
) {
    let i = row.index();
    let r = rows[i];
    let key = r.key(packages);
    let selected = selection.contains(&key);
    row.set_selected(selected);
    let is_expanded = r.is_package() && expanded.contains(&packages[r.package].uuid);

    row.col(|ui| draw_name_cell(ui, lang, state, packages, &r, is_expanded, events));
    row.col(|ui| draw_host_cell(ui, packages, &r));
    row.col(|ui| draw_availability_cell(ui, lang, packages, &r));
    row.col(|ui| draw_size_cell(ui, packages, &r));
    if tab == Tab::Downloads {
        row.col(|ui| draw_progress_cell(ui, state, packages, &r, now));
        row.col(|ui| draw_speed_cell(ui, state, packages, &r));
        row.col(|ui| draw_eta_cell(ui, state, packages, &r));
    }
    row.col(|ui| draw_status_cell(ui, lang, state, packages, &r));
    row.col(|ui| draw_added_cell(ui, packages, &r));

    let response = row.response();
    let (toggle, range) = ctx.input(|inp| (inp.modifiers.command || inp.modifiers.ctrl, inp.modifiers.shift));
    if response.double_clicked() {
        events.push(UiEvent::DoubleClick { row: r });
    }
    if response.clicked() {
        events.push(UiEvent::Click { row: r, toggle, range });
    }
    if response.secondary_clicked() {
        events.push(UiEvent::RightClick { row: r });
    }
    response.context_menu(|ui| {
        context_menu(ui, lang, tab, state, packages, rows, selection, i, available, events);
    });
}

fn draw_name_cell(
    ui: &mut Ui,
    lang: Lang,
    state: &CoreState,
    packages: &[Package],
    row: &Row,
    expanded: bool,
    events: &mut Vec<UiEvent>,
) {
    let pkg = &packages[row.package];
    let st = row_effective_state(state, packages, row);
    let color = match st {
        RowState::Finished | RowState::Extracted | RowState::Disabled => theme::MUTED,
        RowState::Offline | RowState::ExtractionFailed => theme::RED,
        RowState::Downloading | RowState::Extracting => theme::TEXT,
        _ => theme::TEXT,
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        match row.link {
            None => {
                let caret = if expanded { icon::CARET_DOWN } else { icon::CARET_RIGHT };
                if ui
                    .add(egui::Button::new(RichText::new(caret).color(theme::MUTED)).frame(false))
                    .on_hover_text(tr(lang, if expanded { "action.collapse" } else { "action.expand" }))
                    .clicked()
                {
                    events.push(UiEvent::ToggleExpand(pkg.uuid));
                }
                let glyph = match st {
                    RowState::Finished | RowState::Extracted => icon::CHECK,
                    RowState::Downloading | RowState::Extracting => icon::DOWNLOAD_SIMPLE,
                    RowState::Offline | RowState::ExtractionFailed => icon::WARNING,
                    _ => icon::PACKAGE,
                };
                ui.label(RichText::new(glyph).color(theme::state_color(st)));
                let name = display_name(state, packages, row);
                ui.add(egui::Label::new(RichText::new(name).strong().color(color)).truncate()).on_hover_text(name);
                if expanded && !pkg.links_loaded {
                    ui.label(RichText::new(tr(lang, "table.loading_links")).color(theme::ACCENT).small());
                }
            }
            Some(i) => {
                let link = &pkg.links[i];
                ui.add_space(18.0);
                let glyph = match st {
                    RowState::Finished | RowState::Extracted => icon::CHECK,
                    RowState::Downloading | RowState::Extracting => icon::DOWNLOAD_SIMPLE,
                    RowState::Offline | RowState::ExtractionFailed => icon::WARNING,
                    RowState::Skipped => icon::ARROW_DOWN,
                    _ => icon::FILE,
                };
                ui.label(RichText::new(glyph).color(theme::state_color(st)).small());
                let name = state.overlay.name(link.uuid, &link.name);
                ui.add(egui::Label::new(RichText::new(name).color(color)).truncate()).on_hover_text(name);
            }
        }
    });
}

fn draw_host_cell(ui: &mut Ui, packages: &[Package], row: &Row) {
    let pkg = &packages[row.package];
    let host = match row.link {
        Some(i) => pkg.links[i].host.clone().filter(|h| !h.is_empty()).unwrap_or_else(|| "—".into()),
        None => package_host(pkg),
    };
    ui.add(egui::Label::new(RichText::new(&host).color(theme::MUTED).small()).truncate()).on_hover_text(&host);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Availability {
    Online,
    Offline,
    Temporary,
    Mixed { online: i64, total: i64 },
    Unknown,
}

fn link_availability(link: &Link) -> Availability {
    if link.is_offline() {
        return Availability::Offline;
    }
    match link.availability.as_deref().map(str::to_ascii_uppercase).as_deref() {
        Some("ONLINE") => Availability::Online,
        Some("OFFLINE") => Availability::Offline,
        Some("TEMP_UNAVAILABLE") | Some("TEMP") => Availability::Temporary,
        _ => Availability::Unknown,
    }
}

fn package_availability(pkg: &Package) -> Availability {
    if let (Some(online), Some(offline)) = (pkg.available_online_count, pkg.available_offline_count) {
        let online = online.max(0);
        let offline = offline.max(0);
        let total = online + offline;
        if total > 0 {
            return if offline == 0 {
                Availability::Online
            } else if online == 0 {
                Availability::Offline
            } else {
                Availability::Mixed { online, total }
            };
        }
    }
    let mut online = 0_i64;
    let mut offline = 0_i64;
    let mut temporary = false;
    for link in &pkg.links {
        match link_availability(link) {
            Availability::Online => online += 1,
            Availability::Offline => offline += 1,
            Availability::Temporary => temporary = true,
            _ => {}
        }
    }
    let total = online + offline;
    if total > 0 {
        if offline == 0 {
            Availability::Online
        } else if online == 0 {
            Availability::Offline
        } else {
            Availability::Mixed { online, total }
        }
    } else if temporary {
        Availability::Temporary
    } else {
        Availability::Unknown
    }
}

fn draw_availability_cell(ui: &mut Ui, lang: Lang, packages: &[Package], row: &Row) {
    let pkg = &packages[row.package];
    let availability = match row.link {
        Some(index) => link_availability(&pkg.links[index]),
        None => package_availability(pkg),
    };
    let (text, color) = match availability {
        Availability::Online => (tr(lang, "avail.online").to_string(), theme::GREEN),
        Availability::Offline => (tr(lang, "avail.offline").to_string(), theme::RED),
        Availability::Temporary => (tr(lang, "avail.unavailable").to_string(), theme::YELLOW),
        Availability::Mixed { online, total } => {
            (format!("{online}/{total} {}", tr(lang, "avail.short_online")), theme::YELLOW)
        }
        Availability::Unknown => ("—".to_string(), theme::MUTED),
    };
    ui.add(egui::Label::new(RichText::new(&text).color(color)).truncate()).on_hover_text(text);
}

fn draw_size_cell(ui: &mut Ui, packages: &[Package], row: &Row) {
    let pkg = &packages[row.package];
    let total = match row.link {
        Some(i) => pkg.links[i].bytes_total,
        None => pkg.bytes_total,
    };
    let size = match total {
        Some(bytes) if bytes > 0 => human_size(bytes),
        _ => "—".into(),
    };
    // JDownloader shows the number of links in brackets at the left of the
    // size column instead of next to the package name.
    let text = match row.link {
        None => {
            let count = pkg.child_count.unwrap_or(pkg.links.len() as i64);
            if count > 0 { format!("[{count}]  {size}") } else { size }
        }
        Some(_) => size,
    };
    ui.label(RichText::new(text).color(theme::MUTED));
}

fn draw_progress_cell(ui: &mut Ui, state: &CoreState, packages: &[Package], row: &Row, now: Instant) {
    let st = row_effective_state(state, packages, row);
    match progress_fraction(row, packages, state, now) {
        Some(frac) => {
            let fill = theme::state_color(st);
            theme::progress_bar(
                ui,
                frac as f32,
                egui::vec2(ui.available_width(), 16.0),
                fill,
                &format!("{:.0}%", frac * 100.0),
            );
        }
        None => {
            ui.label(RichText::new("—").color(theme::MUTED));
        }
    }
}

fn draw_speed_cell(ui: &mut Ui, state: &CoreState, packages: &[Package], row: &Row) {
    let pkg = &packages[row.package];
    let speed = match row.link {
        Some(i) => pkg.links[i].speed.unwrap_or(0),
        None => package_speed(pkg),
    };
    let _ = state;
    let text = human_speed(speed);
    let color = if speed > 0 { theme::CYAN } else { theme::MUTED };
    ui.label(RichText::new(text).color(color));
}

fn draw_eta_cell(ui: &mut Ui, state: &CoreState, packages: &[Package], row: &Row) {
    let pkg = &packages[row.package];
    let extraction = row_extraction(state, packages, row);
    let eta = match row.link {
        Some(i) => link_eta(&pkg.links[i], extraction),
        None => package_eta(pkg, extraction),
    };
    ui.label(RichText::new(human_eta(eta)).color(if eta > 0 { theme::TEXT } else { theme::MUTED }));
}

fn draw_status_cell(ui: &mut Ui, lang: Lang, state: &CoreState, packages: &[Package], row: &Row) {
    let pkg = &packages[row.package];
    let st = row_effective_state(state, packages, row);
    let raw = match row.link {
        Some(i) => pkg.links[i].status.clone(),
        None => pkg.status.clone(),
    }
    .filter(|s| !s.trim().is_empty());
    // JDownloader reports waiting reasons (Cloudflare block, retry, captcha…)
    // only in the free-form `status` sentence. For rows that are not actually
    // downloading/finished, show that sentence instead of a generic "Queued".
    let (text, color) = match informative_status(st, raw.as_deref()) {
        Some(raw) => (raw, status_message_color(raw)),
        None => (tr(lang, st.key()), theme::state_color(st)),
    };
    let label = egui::Label::new(RichText::new(text).color(color).strong()).truncate().sense(Sense::hover());
    if let Some(raw) = raw {
        ui.add(label).on_hover_text(raw);
    } else {
        ui.add(label);
    }
}

/// Prefill the destination path of "Move to new package": when every
/// selected package lives in its own `<package name>` subfolder, show the
/// JDownloader placeholder `/base/<jd:packagename>` instead of a concrete
/// package name.
fn default_move_directory(packages: &[Package], targets: &[Row]) -> String {
    let mut indices: Vec<usize> = targets.iter().map(|row| row.package).collect();
    indices.sort_unstable();
    indices.dedup();
    let mut raw_paths = Vec::new();
    let mut templates = Vec::new();
    for index in indices {
        let pkg = &packages[index];
        let Some(raw) = pkg.save_to.as_deref().map(str::trim).filter(|path| !path.is_empty()) else {
            return String::new();
        };
        raw_paths.push(raw.to_string());
        templates.push(crate::app::pretty_package_path(raw, &pkg.name, true));
    }
    if templates.is_empty() {
        return String::new();
    }
    if templates.iter().all(|template| template == &templates[0]) {
        templates.remove(0)
    } else if raw_paths.iter().all(|path| path == &raw_paths[0]) {
        raw_paths.remove(0)
    } else {
        String::new()
    }
}

fn informative_status(state: RowState, raw: Option<&str>) -> Option<&str> {
    matches!(state, RowState::Queued | RowState::Waiting | RowState::Disabled | RowState::Skipped | RowState::Offline)
        .then_some(raw)
        .flatten()
}

fn status_message_color(raw: &str) -> egui::Color32 {
    let lower = raw.to_lowercase();
    const ERROR_WORDS: &[&str] = &[
        "error",
        "blocked",
        "block",
        "cloudflare",
        "failed",
        "fail",
        "offline",
        "unavailable",
        "captcha",
        "bloque",
        "fallo",
        "no disponible",
        "desconectado",
    ];
    if ERROR_WORDS.iter().any(|word| lower.contains(word)) { theme::RED } else { theme::YELLOW }
}

fn draw_added_cell(ui: &mut Ui, packages: &[Package], row: &Row) {
    let pkg = &packages[row.package];
    let added = match row.link {
        Some(i) => pkg.links[i].added_date,
        None => package_added(pkg),
    };
    let text = added.map(human_time).unwrap_or_else(|| "—".into());
    ui.label(RichText::new(text).color(theme::MUTED).small());
}

#[allow(clippy::too_many_arguments)]
fn context_menu(
    ui: &mut Ui,
    lang: Lang,
    tab: Tab,
    state: &CoreState,
    packages: &[Package],
    rows: &[Row],
    selection: &HashSet<RowKey>,
    current: usize,
    available: bool,
    events: &mut Vec<UiEvent>,
) {
    let current_row = rows[current];
    let targets: Vec<Row> = if selection.contains(&current_row.key(packages)) {
        rows.iter().copied().filter(|r| selection.contains(&r.key(packages))).collect()
    } else {
        vec![current_row]
    };
    let all_enabled = targets.iter().all(|r| row_enabled_effective(state, packages, r));
    let stop_target = selection_first_link(packages, &targets);
    let stop_marked = selection_is_stop_mark(state, packages, &targets);

    ui.add_enabled_ui(available, |ui| {
        // LinkGrabber: JDownloader's first context action is adding the
        // selection to the download list and starting it.
        if tab == Tab::Grabber
            && ui.button(format!("{}  {}", icon::DOWNLOAD, tr(lang, "action.move_to_downloads"))).clicked()
        {
            events.push(UiEvent::Menu(MenuAction::MoveToDownloads));
            ui.close();
        }

        // Settings
        ui.menu_button(format!("{}  {}", icon::GEAR, tr(lang, "menu.settings")), |ui| {
            if ui.button(format!("{}  {}", icon::GLOBE, tr(lang, "action.check_online"))).clicked() {
                events.push(UiEvent::Menu(MenuAction::CheckOnlineStatus));
                ui.close();
            }
            if ui
                .add_enabled(
                    targets.len() == 1,
                    egui::Button::new(format!("{}  {}", icon::PENCIL_SIMPLE, tr(lang, "action.rename"))),
                )
                .clicked()
            {
                events.push(UiEvent::Menu(MenuAction::Rename));
                ui.close();
            }
            if ui.button(format!("{}  {}", icon::LINK, tr(lang, "action.show_urls"))).clicked() {
                events.push(UiEvent::Menu(MenuAction::ShowDownloadUrls));
                ui.close();
            }
            if ui.button(format!("{}  {}", icon::FOLDER, tr(lang, "action.set_download_path"))).clicked() {
                events.push(UiEvent::Menu(MenuAction::SetDownloadPath));
                ui.close();
            }
            if ui.button(format!("{}  {}", icon::KEY, tr(lang, "action.set_download_password"))).clicked() {
                events.push(UiEvent::Menu(MenuAction::SetDownloadPassword));
                ui.close();
            }
            ui.menu_button(format!("{}  {}", icon::LIGHTNING, tr(lang, "action.priority")), |ui| {
                for p in priorities() {
                    if ui.button(priority_label(lang, p)).clicked() {
                        events.push(UiEvent::Menu(MenuAction::Priority((*p).to_string())));
                        ui.close();
                    }
                }
            });
        });

        let enable_label = if all_enabled {
            format!("{}  {}", icon::X, tr(lang, "action.disable"))
        } else {
            format!("{}  {}", icon::CHECK, tr(lang, "action.enable"))
        };
        if ui.button(enable_label).clicked() {
            events.push(UiEvent::Menu(MenuAction::SetEnabled(!all_enabled)));
            ui.close();
        }

        if tab == Tab::Downloads {
            if ui.button(format!("{}  {}", icon::DOWNLOAD_SIMPLE, tr(lang, "action.force"))).clicked() {
                events.push(UiEvent::Menu(MenuAction::Force));
                ui.close();
            }

            if stop_marked {
                if ui.button(format!("{}  {}", icon::STOP, tr(lang, "action.remove_stop_mark"))).clicked() {
                    events.push(UiEvent::Menu(MenuAction::RemoveStopMark));
                    ui.close();
                }
            } else {
                let response = ui.add_enabled(
                    stop_target.is_some(),
                    egui::Button::new(format!("{}  {}", icon::STOP, tr(lang, "action.stop_mark"))),
                );
                let response = if stop_target.is_some() {
                    response
                } else {
                    response.on_disabled_hover_text(tr(lang, "action.stop_mark_tip"))
                };
                if let (true, Some(link_id)) = (response.clicked(), stop_target) {
                    events.push(UiEvent::Menu(MenuAction::SetStopMark(link_id)));
                    ui.close();
                }
            }

            ui.menu_button(format!("{}  {}", icon::ARCHIVE, tr(lang, "menu.archive_settings")), |ui| {
                if ui.button(format!("{}  {}", icon::FILE_ZIP, tr(lang, "action.extract_now"))).clicked() {
                    events.push(UiEvent::Menu(MenuAction::ExtractNow));
                    ui.close();
                }
                ui.add_enabled(
                    false,
                    egui::Button::new(format!("{}  {}", icon::CHECK_CIRCLE, tr(lang, "action.archive_validation"))),
                )
                .on_disabled_hover_text(tr(lang, "action.archive_validation_unavailable"));
                if ui.button(format!("{}  {}", icon::KEY, tr(lang, "action.add_archive_password"))).clicked() {
                    events.push(UiEvent::Menu(MenuAction::AddArchivePassword));
                    ui.close();
                }
                if ui.button(format!("{}  {}", icon::FOLDER, tr(lang, "action.set_extraction_folder"))).clicked() {
                    events.push(UiEvent::Menu(MenuAction::SetExtractionFolder));
                    ui.close();
                }
                ui.separator();
                if ui.button(format!("{}  {}", icon::CHECK, tr(lang, "action.extract_after_download"))).clicked() {
                    events.push(UiEvent::Menu(MenuAction::ToggleArchiveSetting(ArchiveToggle::AutoExtract)));
                    ui.close();
                }
                if ui
                    .button(format!("{}  {}", icon::TRASH, tr(lang, "action.remove_archives_after_extraction")))
                    .clicked()
                {
                    events.push(UiEvent::Menu(MenuAction::ToggleArchiveSetting(
                        ArchiveToggle::RemoveFilesAfterExtraction,
                    )));
                    ui.close();
                }
                if ui
                    .button(format!("{}  {}", icon::LINK_BREAK, tr(lang, "action.remove_links_after_extraction")))
                    .clicked()
                {
                    events.push(UiEvent::Menu(MenuAction::ToggleArchiveSetting(
                        ArchiveToggle::RemoveDownloadLinksAfterExtraction,
                    )));
                    ui.close();
                }
            });
        }

        ui.menu_button(format!("{}  {}", icon::DOTS_THREE, tr(lang, "menu.more")), |ui| {
            if tab == Tab::Downloads {
                if ui.button(format!("{}  {}", icon::PLAY, tr(lang, "action.resume"))).clicked() {
                    events.push(UiEvent::Menu(MenuAction::Resume));
                    ui.close();
                }
                if ui.button(format!("{}  {}", icon::ARROW_CLOCKWISE, tr(lang, "action.reset"))).clicked() {
                    events.push(UiEvent::Menu(MenuAction::Reset));
                    ui.close();
                }
            }
            if ui.button(format!("{}  {}", icon::PACKAGE, tr(lang, "action.move_to_new_package"))).clicked() {
                events.push(UiEvent::Menu(MenuAction::MoveToNewPackage));
                ui.close();
            }
            if ui.button(format!("{}  {}", icon::SCISSORS, tr(lang, "action.split_by_hoster"))).clicked() {
                events.push(UiEvent::Menu(MenuAction::SplitByHoster));
                ui.close();
            }
        });

        ui.separator();
        if ui
            .button(RichText::new(format!("{}  {}", icon::TRASH, tr(lang, "action.remove"))).color(theme::RED))
            .clicked()
        {
            events.push(UiEvent::Menu(MenuAction::Remove));
            ui.close();
        }

        if tab == Tab::Downloads {
            ui.menu_button(format!("{}  {}", icon::BROOM, tr(lang, "menu.cleanup")), |ui| {
                for (key, action) in [
                    ("cleanup.disabled", CleanupAction::Disabled),
                    ("cleanup.failed", CleanupAction::Failed),
                    ("cleanup.finished", CleanupAction::Finished),
                    ("cleanup.dupe", CleanupAction::Dupe),
                    ("cleanup.incomplete", CleanupAction::Offline),
                ] {
                    if ui.button(tr(lang, key)).clicked() {
                        events.push(UiEvent::Menu(MenuAction::Cleanup(action)));
                        ui.close();
                    }
                }
            });
        }

        ui.separator();
        let mut detail = |label: &str, value: String| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(label).color(theme::MUTED).small());
                ui.label(RichText::new(value).small());
            });
        };
        detail(tr(lang, "col.status"), row_status_raw(packages, &current_row));
    });
}

/// First link id in the selection, used for actions that only work on links.
fn selection_first_link(packages: &[Package], targets: &[Row]) -> Option<i64> {
    for row in targets {
        let pkg = &packages[row.package];
        match row.link {
            Some(i) => return pkg.links.get(i).map(|l| l.uuid),
            None => {
                if let Some(link) = pkg.links.first() {
                    return Some(link.uuid);
                }
            }
        }
    }
    None
}

/// Whether the selection already contains the current stop mark.
fn selection_is_stop_mark(state: &CoreState, packages: &[Package], targets: &[Row]) -> bool {
    let Some(mark) = state.snapshot.stop_mark else { return false };
    targets.iter().any(|row| {
        let pkg = &packages[row.package];
        match row.link {
            Some(i) => pkg.links.get(i).is_some_and(|l| l.uuid == mark),
            None => pkg.uuid == mark || pkg.links.iter().any(|l| l.uuid == mark),
        }
    })
}

fn row_status_raw(packages: &[Package], row: &Row) -> String {
    let pkg = &packages[row.package];
    match row.link {
        Some(i) => pkg.links[i].status.clone().unwrap_or_default(),
        None => pkg.status.clone().unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_rows_show_jdownloader_status_message() {
        let blocked = "Blocked by Cloudflare Site-Protection";
        assert_eq!(informative_status(RowState::Queued, Some(blocked)), Some(blocked));
        assert_eq!(informative_status(RowState::Waiting, Some(blocked)), Some(blocked));
        assert_eq!(informative_status(RowState::Finished, Some("Terminado")), None);
        assert_eq!(informative_status(RowState::Queued, None), None);
    }

    #[test]
    fn move_to_new_package_keeps_package_name_placeholder() {
        let pkg_a =
            Package { uuid: 1, name: "First".into(), save_to: Some("/output/First".into()), ..Default::default() };
        let pkg_b =
            Package { uuid: 2, name: "Second".into(), save_to: Some("/output/Second".into()), ..Default::default() };
        let packages = vec![pkg_a, pkg_b];
        let targets = vec![
            Row { kind: RowKind::Package, package: 0, link: None },
            Row { kind: RowKind::Package, package: 1, link: None },
        ];
        assert_eq!(default_move_directory(&packages, &targets), "/output/<jd:packagename>");
        let single = vec![Package {
            uuid: 1,
            name: "First".into(),
            save_to: Some("/output/First".into()),
            ..Default::default()
        }];
        assert_eq!(
            default_move_directory(&single, &[Row { kind: RowKind::Package, package: 0, link: None }]),
            "/output/<jd:packagename>"
        );
    }

    #[test]
    fn availability_uses_counts_and_link_states() {
        let mut pkg = Package {
            uuid: 1,
            available_online_count: Some(2),
            available_offline_count: Some(0),
            ..Default::default()
        };
        assert_eq!(package_availability(&pkg), Availability::Online);
        pkg.available_online_count = Some(1);
        pkg.available_offline_count = Some(1);
        assert_eq!(package_availability(&pkg), Availability::Mixed { online: 1, total: 2 });
        let pkg = Package {
            uuid: 1,
            links: vec![
                Link { availability: Some("OFFLINE".into()), ..Default::default() },
                Link { availability: Some("ONLINE".into()), ..Default::default() },
            ],
            ..Default::default()
        };
        assert_eq!(package_availability(&pkg), Availability::Mixed { online: 1, total: 2 });
        let offline = Link { availability: Some("OFFLINE".into()), ..Default::default() };
        assert_eq!(link_availability(&offline), Availability::Offline);
        let temp = Link { availability: Some("TEMP_UNAVAILABLE".into()), ..Default::default() };
        assert_eq!(link_availability(&temp), Availability::Temporary);
    }

    #[test]
    fn blocked_message_is_coloured_as_an_error() {
        assert_eq!(status_message_color("Blocked by Cloudflare Site-Protection"), theme::RED);
        assert_eq!(status_message_color("Esperando reintento"), theme::YELLOW);
    }
}
