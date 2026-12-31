//! The Settings tab: JDownloader preferences mirroring the MyJDownloader
//! web interface (General, Accounts, Basic Auth, Plugins, Extensions,
//! extension configuration and Advanced Settings).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Color32, Layout, RichText, Stroke, Ui};
use egui_phosphor::regular as icon;
use jd_core::api::{About, Account, BasicAuth, ConfigEntry, Extension, Plugin};
use jd_core::{Command, CoreHandle, QueryResult};
use serde_json::{Value, json};

use crate::app::App;
use crate::format::{human_size, human_time};
use crate::i18n::{Lang, tr};
use crate::theme;

const GENERAL_PATTERN: &str = ".*(GeneralSettings|ReconnectConfig).*";
const EVENT_SCRIPTER_INTERFACE: &str = "org.jdownloader.extensions.eventscripter.EventScripterConfig";
const EXTRACTION_INTERFACE: &str = "org.jdownloader.extensions.extraction.ExtractionConfig";
const DEFAULT_ADVANCED_FILTER: &str = "GeneralSettings";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SettingsSection {
    #[default]
    General,
    Accounts,
    BasicAuth,
    Plugins,
    ExtensionManager,
    EventScripter,
    Extractor,
    Scheduler,
    Advanced,
}

#[derive(Debug)]
struct AccountForm {
    hoster: String,
    username: String,
    password: String,
    error: Option<String>,
}

#[derive(Debug)]
struct BasicAuthForm {
    kind: String,
    hostmask: String,
    username: String,
    password: String,
    error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SystemAction {
    Restart,
    Close,
    Shutdown,
    Hibernate,
    Standby,
    UpdateRestart,
}

impl SystemAction {
    fn command(self) -> Command {
        match self {
            SystemAction::Restart => Command::RestartJd,
            SystemAction::Close => Command::ExitJd,
            SystemAction::Shutdown => Command::ShutdownOs,
            SystemAction::Hibernate => Command::HibernateOs,
            SystemAction::Standby => Command::StandbyOs,
            SystemAction::UpdateRestart => Command::UpdateAndRestart,
        }
    }

    fn message_key(self) -> &'static str {
        match self {
            SystemAction::Restart => "settings.confirm.restart",
            SystemAction::Close => "settings.confirm.close",
            SystemAction::Shutdown => "settings.confirm.shutdown",
            SystemAction::Hibernate => "settings.confirm.hibernate",
            SystemAction::Standby => "settings.confirm.standby",
            SystemAction::UpdateRestart => "settings.confirm.update_restart",
        }
    }
}

#[derive(Default)]
pub(crate) struct SettingsState {
    pub(crate) section: SettingsSection,
    configs: HashMap<String, Vec<ConfigEntry>>,
    buffers: HashMap<String, String>,
    pending: HashMap<String, Instant>,
    plugins: Option<Vec<Plugin>>,
    extensions: Option<Vec<Extension>>,
    accounts: Option<Vec<Account>>,
    basic_auth: Option<Vec<BasicAuth>>,
    about: Option<About>,
    plugin_filter: String,
    selected_plugin: Option<String>,
    advanced_filter: String,
    archive_password: String,
    log_status: Option<String>,
    account_form: Option<AccountForm>,
    basic_auth_form: Option<BasicAuthForm>,
    system_confirm: Option<SystemAction>,
    last_rev: u64,
    rev_initialized: bool,
}

impl SettingsState {
    pub(crate) fn default_filters() -> Self {
        Self { advanced_filter: DEFAULT_ADVANCED_FILTER.to_string(), ..Default::default() }
    }

    pub(crate) fn handle_query(&mut self, query: QueryResult) {
        match query {
            QueryResult::ConfigEntries { tag, entries } => {
                self.pending.remove(&tag);
                self.buffers.clear();
                self.configs.insert(tag, entries);
            }
            QueryResult::Plugins { plugins } => {
                self.pending.remove("plugins");
                self.plugins = Some(plugins);
            }
            QueryResult::Extensions { extensions } => {
                self.pending.remove("extensions");
                self.extensions = Some(extensions);
            }
            QueryResult::Accounts { accounts } => {
                self.pending.remove("accounts");
                self.accounts = Some(accounts);
            }
            QueryResult::BasicAuth { entries } => {
                self.pending.remove("basic_auth");
                self.basic_auth = Some(entries);
            }
            QueryResult::About { about } => {
                self.pending.remove("about");
                self.about = Some(*about);
            }
            QueryResult::LogCreated { id } => {
                self.pending.remove("create_log");
                self.log_status = Some(match id {
                    Some(id) => format!("{}: {id}", tr(Lang::En, "settings.log_created")),
                    None => tr(Lang::En, "settings.log_created").to_string(),
                });
            }
            _ => {}
        }
    }

    fn should_request(&mut self, key: &str) -> bool {
        if self.pending.get(key).is_some_and(|at| at.elapsed() < Duration::from_secs(10)) {
            return false;
        }
        self.pending.insert(key.to_string(), Instant::now());
        true
    }

    fn sync_rev(&mut self, rev: u64) {
        if !self.rev_initialized {
            self.rev_initialized = true;
            self.last_rev = rev;
            return;
        }
        if rev != self.last_rev {
            self.last_rev = rev;
            self.invalidate_current();
        }
    }

    fn remove_tag(&mut self, tag: &str) {
        self.configs.remove(tag);
        self.pending.remove(tag);
    }

    fn invalidate_current(&mut self) {
        match self.section {
            SettingsSection::General => {
                self.remove_tag("general");
                self.pending.remove("about");
                self.about = None;
            }
            SettingsSection::Accounts => {
                self.pending.remove("accounts");
                self.accounts = None;
            }
            SettingsSection::BasicAuth => {
                self.pending.remove("basic_auth");
                self.basic_auth = None;
            }
            SettingsSection::Plugins => {
                self.pending.remove("plugins");
                self.plugins = None;
                if let Some(class) = self.selected_plugin.clone() {
                    self.remove_tag(&format!("plugin:{class}"));
                }
            }
            SettingsSection::ExtensionManager => {
                self.pending.remove("extensions");
                self.extensions = None;
            }
            SettingsSection::EventScripter | SettingsSection::Extractor | SettingsSection::Scheduler => {
                self.pending.remove("extensions");
                self.extensions = None;
                let tags: Vec<String> = self.configs.keys().filter(|t| t.starts_with("ext:")).cloned().collect();
                for tag in tags {
                    self.remove_tag(&tag);
                }
                self.buffers.clear();
            }
            SettingsSection::Advanced => {
                self.remove_tag("advanced");
            }
        }
    }

    fn ensure_loaded(&mut self, core: &CoreHandle, connected: bool) {
        if !connected {
            return;
        }
        match self.section {
            SettingsSection::General => {
                if !self.configs.contains_key("general") && self.should_request("general") {
                    core.send(Command::LoadConfig { tag: "general".into(), pattern: GENERAL_PATTERN.into() });
                }
                if self.about.is_none() && self.should_request("about") {
                    core.send(Command::LoadAbout);
                }
            }
            SettingsSection::Accounts => {
                if self.accounts.is_none() && self.should_request("accounts") {
                    core.send(Command::LoadAccounts);
                }
            }
            SettingsSection::BasicAuth => {
                if self.basic_auth.is_none() && self.should_request("basic_auth") {
                    core.send(Command::LoadBasicAuth);
                }
            }
            SettingsSection::Plugins => {
                if self.plugins.is_none() && self.should_request("plugins") {
                    core.send(Command::LoadPlugins);
                }
                if let Some(class) = self.selected_plugin.clone() {
                    let tag = format!("plugin:{class}");
                    if !self.configs.contains_key(&tag) && self.should_request(&tag) {
                        core.send(Command::LoadPluginConfig { class_name: class });
                    }
                }
            }
            SettingsSection::ExtensionManager => {
                if self.extensions.is_none() && self.should_request("extensions") {
                    core.send(Command::LoadExtensions);
                }
            }
            SettingsSection::EventScripter | SettingsSection::Extractor | SettingsSection::Scheduler => {
                if self.extensions.is_none() && self.should_request("extensions") {
                    core.send(Command::LoadExtensions);
                }
                if let Some(interface) = self.extension_interface(self.section) {
                    let tag = format!("ext:{interface}");
                    if !self.configs.contains_key(&tag) && self.should_request(&tag) {
                        let pattern = format!(".*{}.*", escape_regex(&interface));
                        core.send(Command::LoadConfig { tag, pattern });
                    }
                }
            }
            SettingsSection::Advanced => {
                if !self.configs.contains_key("advanced") && self.should_request("advanced") {
                    let filter = if self.advanced_filter.trim().is_empty() {
                        DEFAULT_ADVANCED_FILTER
                    } else {
                        self.advanced_filter.trim()
                    };
                    let pattern = format!("(?i).*{}.*", escape_regex(filter));
                    core.send(Command::LoadConfig { tag: "advanced".into(), pattern });
                }
            }
        }
    }

    fn extension_for(&self, section: SettingsSection) -> Option<Extension> {
        let list = self.extensions.as_ref()?;
        list.iter()
            .find(|ext| {
                let id = ext.id.to_lowercase();
                let name = ext.name.as_deref().unwrap_or("").to_lowercase();
                match section {
                    SettingsSection::EventScripter => id.contains("eventscripter") || name.contains("event scripter"),
                    SettingsSection::Extractor => id.contains("extraction") || name.contains("extractor"),
                    SettingsSection::Scheduler => {
                        id == "scheduler"
                            || id.contains("scheduler")
                            || name.contains("planificador")
                            || name.contains("scheduler")
                    }
                    _ => false,
                }
            })
            .cloned()
    }

    fn extension_interface(&self, section: SettingsSection) -> Option<String> {
        match section {
            SettingsSection::EventScripter => Some(
                self.extension_for(section)
                    .and_then(|ext| ext.config_interface)
                    .unwrap_or_else(|| EVENT_SCRIPTER_INTERFACE.to_string()),
            ),
            SettingsSection::Extractor => Some(
                self.extension_for(section)
                    .and_then(|ext| ext.config_interface)
                    .unwrap_or_else(|| EXTRACTION_INTERFACE.to_string()),
            ),
            SettingsSection::Scheduler => self
                .extension_for(section)
                .filter(|ext| ext.installed.unwrap_or(false))
                .and_then(|ext| ext.config_interface),
            _ => None,
        }
    }
}

fn escape_regex(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if "\\.^$|?*+()[]{}".contains(ch) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn humanize_key(key: &str) -> String {
    let mut out = String::new();
    for (index, ch) in key.chars().enumerate() {
        if index > 0 && ch.is_ascii_uppercase() && !out.ends_with(' ') {
            out.push(' ');
        }
        out.push(ch);
    }
    out
}

fn short_interface(interface: &str) -> &str {
    interface.rsplit('.').next().unwrap_or(interface)
}

fn config_change(commands: &mut Vec<Command>, plugin: bool, entry: &ConfigEntry, value: Value) {
    if plugin {
        commands.push(Command::SetPluginConfig {
            interface: entry.interface_name.clone(),
            display_name: entry.storage.clone().unwrap_or_default(),
            key: entry.key.clone(),
            value,
        });
    } else {
        commands.push(Command::SetConfig {
            interface: entry.interface_name.clone(),
            storage: entry.storage_arg().to_string(),
            key: entry.key.clone(),
            value,
        });
    }
}

fn scalar_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

fn config_editor(
    ui: &mut Ui,
    lang: Lang,
    entries: &mut [ConfigEntry],
    buffers: &mut HashMap<String, String>,
    plugin: bool,
    commands: &mut Vec<Command>,
) {
    if entries.is_empty() {
        ui.add_space(20.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(tr(lang, "settings.nothing_to_configure")).color(theme::MUTED));
        });
        return;
    }
    for (index, entry) in entries.iter_mut().enumerate() {
        let background = if index % 2 == 0 { theme::PANEL } else { Color32::from_rgb(20, 23, 29) };
        egui::Frame::new()
            .fill(background)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                let row_width = ui.available_width();
                ui.set_min_width(row_width);
                let label_width = (row_width * 0.56).clamp(200.0, 700.0);
                let value_width = (row_width - label_width - 8.0).max(140.0);
                let edit_width = (value_width - 36.0).clamp(80.0, 300.0);
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(egui::vec2(label_width, 0.0), Layout::top_down(Align::LEFT), |ui| {
                        ui.set_min_width(label_width);
                        let title = format!("{}: {}", short_interface(&entry.interface_name), humanize_key(&entry.key));
                        ui.add(egui::Label::new(RichText::new(title).strong()).wrap());
                        if let Some(docs) = entry.docs.as_deref().filter(|d| !d.trim().is_empty()) {
                            ui.add(egui::Label::new(RichText::new(docs).color(theme::MUTED).small()).wrap());
                        }
                    });
                    ui.allocate_ui_with_layout(egui::vec2(value_width, 0.0), Layout::top_down(Align::LEFT), |ui| {
                        ui.set_min_width(value_width);
                        ui.horizontal(|ui| {
                            let buf_key = format!(
                                "{}|{}|{}|{}",
                                plugin,
                                entry.interface_name,
                                entry.storage.as_deref().unwrap_or(""),
                                entry.key
                            );
                            let kind = entry.abstract_type.as_deref().unwrap_or("").to_ascii_uppercase();
                            let mut changed: Option<Value> = None;
                            match kind.as_str() {
                                "BOOLEAN" => {
                                    let mut checked = entry.value.as_ref().and_then(Value::as_bool).unwrap_or(false);
                                    if ui.checkbox(&mut checked, "").changed() {
                                        changed = Some(json!(checked));
                                    }
                                }
                                "INT" | "LONG" => {
                                    let current = scalar_text(entry.value.as_ref());
                                    let mut text = buffers.get(&buf_key).cloned().unwrap_or(current);
                                    let response = ui.add(
                                        egui::TextEdit::singleline(&mut text).desired_width(edit_width).hint_text("-"),
                                    );
                                    if response.changed() {
                                        buffers.insert(buf_key.clone(), text.clone());
                                    }
                                    if response.lost_focus()
                                        || (response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                                    {
                                        if let Ok(number) = text.trim().parse::<i64>()
                                            && entry.value.as_ref() != Some(&json!(number))
                                        {
                                            changed = Some(json!(number));
                                        }
                                        buffers.remove(&buf_key);
                                    }
                                }
                                "STRING" => {
                                    let current = scalar_text(entry.value.as_ref());
                                    let mut text = buffers.get(&buf_key).cloned().unwrap_or(current);
                                    let response = ui.add(
                                        egui::TextEdit::singleline(&mut text).desired_width(edit_width).hint_text("-"),
                                    );
                                    if response.changed() {
                                        buffers.insert(buf_key.clone(), text.clone());
                                    }
                                    if response.lost_focus()
                                        || (response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                                    {
                                        let value = Value::String(text.trim().to_string());
                                        if entry.value.as_ref() != Some(&value) {
                                            changed = Some(value);
                                        }
                                        buffers.remove(&buf_key);
                                    }
                                }
                                "ENUM" => {
                                    let options: Vec<(String, String)> = entry
                                        .enum_options
                                        .iter()
                                        .filter_map(|pair| {
                                            let name = pair.first()?.clone()?;
                                            let label = pair
                                                .get(1)
                                                .and_then(|value| value.clone())
                                                .unwrap_or_else(|| name.clone());
                                            Some((name, label))
                                        })
                                        .collect();
                                    let current =
                                        entry.value.as_ref().and_then(Value::as_str).unwrap_or("").to_string();
                                    let selected = entry
                                        .enum_label
                                        .clone()
                                        .or_else(|| {
                                            options
                                                .iter()
                                                .find(|(name, _)| name == &current)
                                                .map(|(_, label)| label.clone())
                                        })
                                        .unwrap_or_else(|| current.clone());
                                    egui::ComboBox::from_id_salt(format!("cfg_enum_{index}_{buf_key}"))
                                        .selected_text(selected)
                                        .width(edit_width)
                                        .show_ui(ui, |ui| {
                                            for (name, label) in &options {
                                                if ui.selectable_label(&current == name, label).clicked() {
                                                    changed = Some(Value::String(name.clone()));
                                                    ui.close();
                                                }
                                            }
                                        });
                                }
                                _ => {
                                    let preview = entry.value.as_ref().map(|v| v.to_string()).unwrap_or_default();
                                    let short: String = preview.chars().take(80).collect();
                                    ui.label(RichText::new(short).color(theme::MUTED).monospace())
                                        .on_hover_text(preview);
                                }
                            }
                            if let Some(value) = changed {
                                config_change(commands, plugin, entry, value.clone());
                                entry.value = Some(value);
                                entry.enum_label = None;
                            }
                            if let Some(default) = entry.default_value.clone()
                                && entry.value.as_ref() != Some(&default)
                                && ui
                                    .small_button(icon::ARROW_COUNTER_CLOCKWISE)
                                    .on_hover_text(tr(lang, "settings.reset_default"))
                                    .clicked()
                            {
                                config_change(commands, plugin, entry, default.clone());
                                entry.value = Some(default);
                                entry.enum_label = None;
                            }
                        });
                    });
                });
            });
    }
}

fn sidebar_button(ui: &mut Ui, selected: bool, glyph: &str, label: &str) -> bool {
    ui.add_sized([ui.available_width(), 30.0], egui::Button::selectable(selected, format!("{glyph}  {label}")))
        .clicked()
}

fn settings_sidebar(ui: &mut Ui, lang: Lang, current: SettingsSection, clicked: &mut Option<SettingsSection>) {
    ui.add_space(6.0);
    for (section, glyph, key) in [
        (SettingsSection::General, icon::GEAR, "settings.general"),
        (SettingsSection::Accounts, icon::USER_CIRCLE, "settings.accounts"),
        (SettingsSection::BasicAuth, icon::KEY, "settings.basic_auth"),
        (SettingsSection::Plugins, icon::PUZZLE_PIECE, "settings.plugins"),
        (SettingsSection::ExtensionManager, icon::PUZZLE_PIECE, "settings.extensions_manager"),
    ] {
        if sidebar_button(ui, current == section, glyph, tr(lang, key)) {
            *clicked = Some(section);
        }
    }
    ui.add_space(12.0);
    ui.label(RichText::new(tr(lang, "settings.extensions_group")).strong().color(theme::MUTED).small());
    ui.separator();
    for (section, glyph, key) in [
        (SettingsSection::EventScripter, icon::CLOCK, "settings.eventscripter"),
        (SettingsSection::Extractor, icon::ARCHIVE, "settings.extractor"),
        (SettingsSection::Scheduler, icon::CALENDAR, "settings.scheduler"),
    ] {
        if sidebar_button(ui, current == section, glyph, tr(lang, key)) {
            *clicked = Some(section);
        }
    }
    ui.add_space(12.0);
    ui.label(RichText::new(tr(lang, "settings.misc_group")).strong().color(theme::MUTED).small());
    ui.separator();
    if sidebar_button(ui, current == SettingsSection::Advanced, icon::WARNING, tr(lang, "settings.advanced")) {
        *clicked = Some(SettingsSection::Advanced);
    }
}

fn page_title(ui: &mut Ui, glyph: &str, title: &str, buttons: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(glyph).size(18.0).color(theme::ACCENT));
        ui.label(RichText::new(title).size(18.0).strong());
        ui.with_layout(Layout::right_to_left(Align::Center), buttons);
    });
    ui.add_space(6.0);
}

fn general_page(ui: &mut Ui, lang: Lang, state: &mut SettingsState, commands: &mut Vec<Command>) {
    let update_available = state.about.as_ref().is_some_and(|about| about.update_available);
    page_title(ui, icon::GEAR, tr(lang, "settings.general"), |ui| {
        if update_available {
            if ui.button(format!("{} {}", icon::DOWNLOAD_SIMPLE, tr(lang, "settings.update_restart"))).clicked() {
                state.system_confirm = Some(SystemAction::UpdateRestart);
            }
        } else if ui.button(format!("{} {}", icon::MAGNIFYING_GLASS, tr(lang, "settings.find_update"))).clicked() {
            commands.push(Command::RunUpdateCheck);
        }
        if ui.button(format!("{} {}", icon::ARROW_CLOCKWISE, tr(lang, "settings.restart_jd"))).clicked() {
            state.system_confirm = Some(SystemAction::Restart);
        }
    });

    let Some(entries) = state.configs.get_mut("general") else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(tr(lang, "settings.loading"));
        });
        return;
    };
    let order: [(&str, &str); 7] = [
        ("GeneralSettings", "DefaultDownloadFolder"),
        ("ReconnectConfig", "AutoReconnectEnabled"),
        ("GeneralSettings", "MaxSimultaneDownloads"),
        ("GeneralSettings", "MaxDownloadsPerHostEnabled"),
        ("GeneralSettings", "MaxSimultaneDownloadsPerHost"),
        ("GeneralSettings", "DownloadSpeedLimitEnabled"),
        ("GeneralSettings", "DownloadSpeedLimit"),
    ];
    entries.sort_by_key(|entry| {
        order
            .iter()
            .position(|(iface, key)| entry.interface_name.ends_with(iface) && entry.key == *key)
            .unwrap_or(usize::MAX)
    });
    entries.retain(|entry| order.iter().any(|(iface, key)| entry.interface_name.ends_with(iface) && entry.key == *key));
    config_editor(ui, lang, entries, &mut state.buffers, false, commands);

    ui.add_space(10.0);
    ui.separator();
    ui.label(RichText::new(tr(lang, "settings.archive_password")).strong());
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut state.archive_password)
                .desired_width(280.0)
                .hint_text(tr(lang, "settings.new_password")),
        );
        if ui.button(tr(lang, "settings.save")).clicked() && !state.archive_password.trim().is_empty() {
            commands.push(Command::AddArchivePassword { password: state.archive_password.trim().to_string() });
            state.archive_password.clear();
        }
    });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui.button(format!("{} {}", icon::FILE_TEXT, tr(lang, "settings.create_log"))).clicked() {
            state.pending.insert("create_log".into(), Instant::now());
            commands.push(Command::CreateLog);
        }
        if let Some(status) = &state.log_status {
            ui.label(RichText::new(status).color(theme::MUTED));
        }
    });
    ui.add_space(8.0);
    ui.label(RichText::new(tr(lang, "settings.power")).strong());
    ui.horizontal_wrapped(|ui| {
        if ui.button(tr(lang, "settings.close_jd")).clicked() {
            state.system_confirm = Some(SystemAction::Close);
        }
        if ui.button(tr(lang, "settings.shutdown")).clicked() {
            state.system_confirm = Some(SystemAction::Shutdown);
        }
        if ui.button(tr(lang, "settings.hibernate")).clicked() {
            state.system_confirm = Some(SystemAction::Hibernate);
        }
        if ui.button(tr(lang, "settings.standby")).clicked() {
            state.system_confirm = Some(SystemAction::Standby);
        }
    });
    ui.add_space(10.0);
    ui.separator();
    ui.label(RichText::new(tr(lang, "settings.about_jd")).strong());
    if let Some(about) = &state.about {
        ui.label(format!(
            "{}: #{}{}{}",
            tr(lang, "settings.revision"),
            about.core_revision,
            if about.update_available { " · " } else { "" },
            if about.update_available { tr(lang, "settings.update_available") } else { "" }
        ));
        ui.add_space(8.0);
        ui.label(RichText::new(tr(lang, "settings.system_info")).strong());
        let system = &about.system;
        ui.label(format!(
            "{}: {}",
            tr(lang, "settings.os"),
            system.operating_system.clone().or_else(|| system.os_string.clone()).unwrap_or_else(|| "—".into())
        ));
        ui.label(format!(
            "{}: {} {}",
            tr(lang, "settings.java"),
            system.java_version_string.clone().unwrap_or_default(),
            system.java_vendor.clone().unwrap_or_default()
        ));
        ui.label(format!(
            "{}: {} / {}",
            tr(lang, "settings.heap"),
            human_size(system.heap_used.unwrap_or(0)),
            human_size(system.heap_max.unwrap_or(0))
        ));
        ui.label(format!("{}: {}", tr(lang, "settings.uptime"), human_uptime(about.uptime)));
        if !about.storage.is_empty() {
            ui.add_space(4.0);
            egui::Grid::new("settings_storage").striped(true).num_columns(3).show(ui, |ui| {
                ui.label(RichText::new(tr(lang, "settings.path")).strong());
                ui.label(RichText::new(tr(lang, "settings.status")).strong());
                ui.label(RichText::new(tr(lang, "settings.free_total")).strong());
                ui.end_row();
                for storage in &about.storage {
                    ui.label(storage.path.clone().unwrap_or_else(|| "—".into()));
                    ui.label("OK");
                    ui.label(format!(
                        "{} / {}",
                        human_size(storage.free.unwrap_or(0)),
                        human_size(storage.size.unwrap_or(0))
                    ));
                    ui.end_row();
                }
            });
        }
    } else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(tr(lang, "settings.loading"));
        });
    }
}

fn human_uptime(ms: i64) -> String {
    let seconds = (ms / 1000).max(0);
    let d = seconds / 86400;
    let h = (seconds % 86400) / 3600;
    let m = (seconds % 3600) / 60;
    let s = seconds % 60;
    format!("{d:02}d {h:02}h {m:02}m {s:02}s")
}

fn accounts_page(ui: &mut Ui, lang: Lang, state: &mut SettingsState, commands: &mut Vec<Command>) {
    page_title(ui, icon::USER_CIRCLE, tr(lang, "settings.accounts"), |ui| {
        if ui.button(format!("{} {}", icon::ARROW_CLOCKWISE, tr(lang, "settings.refresh"))).clicked() {
            state.pending.remove("accounts");
            state.accounts = None;
            commands.push(Command::RefreshAccounts);
        }
        if ui.button(format!("{} {}", icon::PLUS, tr(lang, "settings.add_account"))).clicked() {
            state.account_form = Some(AccountForm {
                hoster: String::new(),
                username: String::new(),
                password: String::new(),
                error: None,
            });
        }
    });
    let Some(accounts) = &state.accounts else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(tr(lang, "settings.loading"));
        });
        return;
    };
    if accounts.is_empty() {
        ui.label(RichText::new(tr(lang, "settings.accounts.none")).color(theme::MUTED));
        return;
    }
    let mut remove: Option<i64> = None;
    egui::Grid::new("settings_accounts_grid").striped(true).num_columns(6).spacing([12.0, 6.0]).show(ui, |ui| {
        for key in [
            "settings.accounts.host",
            "settings.accounts.username",
            "settings.accounts.expire",
            "settings.accounts.traffic",
            "settings.accounts.status",
            "",
        ] {
            if key.is_empty() {
                ui.label("");
            } else {
                ui.label(RichText::new(tr(lang, key)).strong());
            }
        }
        ui.end_row();
        for account in accounts {
            let invalid =
                account.valid == Some(false) || account.error_string.as_deref().is_some_and(|s| !s.is_empty());
            let color = if invalid { theme::RED } else { theme::TEXT };
            ui.label(RichText::new(account.hostname.clone().unwrap_or_default()).color(color));
            ui.label(RichText::new(account.username.clone().unwrap_or_default()).color(color));
            ui.label(
                RichText::new(account.valid_until.filter(|v| *v > 0).map(human_time).unwrap_or_else(|| "—".into()))
                    .color(color),
            );
            let traffic = match (account.traffic_left, account.traffic_max) {
                (Some(left), Some(max)) if left < 0 || max < 0 => tr(lang, "settings.unlimited").to_string(),
                (Some(left), Some(max)) if max > 0 && left == 0 => "0 B".to_string(),
                (Some(left), Some(_)) if left >= 0 => human_size(left),
                _ => "—".to_string(),
            };
            ui.label(RichText::new(traffic).color(color));
            let status = account.error_string.clone().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| {
                if invalid {
                    tr(lang, "settings.accounts.invalid").into()
                } else {
                    tr(lang, "settings.accounts.ok").into()
                }
            });
            ui.label(RichText::new(status).color(if invalid { theme::RED } else { theme::GREEN }).small());
            if ui.small_button(icon::TRASH).on_hover_text(tr(lang, "settings.remove")).clicked() {
                remove = Some(account.uuid);
            }
            ui.end_row();
        }
    });
    if let Some(id) = remove {
        commands.push(Command::RemoveAccount { id });
    }
}

fn basic_auth_page(ui: &mut Ui, lang: Lang, state: &mut SettingsState, commands: &mut Vec<Command>) {
    page_title(ui, icon::KEY, tr(lang, "settings.basic_auth"), |ui| {
        if ui.button(format!("{} {}", icon::PLUS, tr(lang, "settings.add_account"))).clicked() {
            state.basic_auth_form = Some(BasicAuthForm {
                kind: "HTTP".into(),
                hostmask: String::new(),
                username: String::new(),
                password: String::new(),
                error: None,
            });
        }
    });
    ui.label(RichText::new(tr(lang, "settings.basic_auth.desc")).color(theme::MUTED));
    ui.add_space(8.0);
    let Some(entries) = &state.basic_auth else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(tr(lang, "settings.loading"));
        });
        return;
    };
    if entries.is_empty() {
        ui.label(tr(lang, "settings.basic_auth.none"));
        return;
    }
    let mut remove: Option<i64> = None;
    egui::Grid::new("settings_basic_auth_grid").striped(true).num_columns(5).spacing([12.0, 6.0]).show(ui, |ui| {
        for key in [
            "settings.basic_auth.type",
            "settings.basic_auth.hostmask",
            "settings.accounts.username",
            "settings.extension.enabled",
            "",
        ] {
            if key.is_empty() {
                ui.label("");
            } else {
                ui.label(RichText::new(tr(lang, key)).strong());
            }
        }
        ui.end_row();
        for entry in entries {
            ui.label(entry.kind.clone().unwrap_or_default());
            ui.label(entry.hostmask.clone().unwrap_or_default());
            ui.label(entry.username.clone().unwrap_or_default());
            ui.label(if entry.enabled.unwrap_or(false) {
                tr(lang, "settings.accounts.ok")
            } else {
                tr(lang, "settings.extension.disabled")
            });
            if ui.small_button(icon::TRASH).on_hover_text(tr(lang, "settings.remove")).clicked() {
                remove = Some(entry.id);
            }
            ui.end_row();
        }
    });
    if let Some(id) = remove {
        commands.push(Command::RemoveBasicAuth { id });
    }
}

fn plugins_page(ui: &mut Ui, lang: Lang, state: &mut SettingsState, commands: &mut Vec<Command>) {
    page_title(ui, icon::PUZZLE_PIECE, tr(lang, "settings.plugins"), |_ui| {});
    ui.label(RichText::new(tr(lang, "settings.plugins.desc")).color(theme::MUTED));
    ui.add_space(8.0);
    let Some(plugins) = state.plugins.clone() else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(tr(lang, "settings.loading"));
        });
        return;
    };
    ui.label(RichText::new(tr(lang, "settings.plugins.choose")).strong());
    ui.add(
        egui::TextEdit::singleline(&mut state.plugin_filter)
            .desired_width(380.0)
            .hint_text(tr(lang, "settings.plugins.filter")),
    );
    let filter = state.plugin_filter.trim().to_lowercase();
    let selected_name = state
        .selected_plugin
        .as_deref()
        .and_then(|class| plugins.iter().find(|p| p.class_name.as_deref() == Some(class)))
        .and_then(|p| p.display_name.clone())
        .unwrap_or_else(|| "—".to_string());
    let mut chosen: Option<String> = None;
    egui::ComboBox::from_id_salt("settings_plugin_select")
        .selected_text(selected_name)
        .width(420.0)
        .height(320.0)
        .show_ui(ui, |ui| {
            for plugin in &plugins {
                let class = plugin.class_name.clone().unwrap_or_default();
                let name = plugin.display_name.clone().unwrap_or_else(|| class.clone());
                if !filter.is_empty()
                    && !name.to_lowercase().contains(&filter)
                    && !class.to_lowercase().contains(&filter)
                {
                    continue;
                }
                if ui.selectable_label(state.selected_plugin.as_deref() == Some(class.as_str()), name).clicked() {
                    chosen = Some(class);
                    ui.close();
                }
            }
        });
    if let Some(class) = chosen
        && state.selected_plugin.as_deref() != Some(class.as_str())
    {
        state.selected_plugin = Some(class.clone());
        state.remove_tag(&format!("plugin:{class}"));
        state.buffers.clear();
    }
    ui.add_space(8.0);
    let Some(class) = state.selected_plugin.clone() else {
        return;
    };
    let tag = format!("plugin:{class}");
    let plugin_name = plugins
        .iter()
        .find(|p| p.class_name.as_deref() == Some(class.as_str()))
        .and_then(|p| p.display_name.clone())
        .unwrap_or(class);
    ui.separator();
    ui.label(RichText::new(plugin_name).strong().color(theme::ACCENT));
    if let Some(entries) = state.configs.get_mut(&tag) {
        config_editor(ui, lang, entries, &mut state.buffers, true, commands);
    } else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(tr(lang, "settings.loading"));
        });
    }
}

fn extensions_page(ui: &mut Ui, lang: Lang, state: &mut SettingsState, commands: &mut Vec<Command>) {
    page_title(ui, icon::PUZZLE_PIECE, tr(lang, "settings.extensions_manager"), |ui| {
        if ui.button(format!("{} {}", icon::ARROW_CLOCKWISE, tr(lang, "settings.refresh"))).clicked() {
            state.pending.remove("extensions");
            state.extensions = None;
        }
    });
    let Some(extensions) = &state.extensions else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(tr(lang, "settings.loading"));
        });
        return;
    };
    let mut action: Option<Command> = None;
    for (index, extension) in extensions.iter().enumerate() {
        let background = if index % 2 == 0 { theme::PANEL } else { Color32::from_rgb(20, 23, 29) };
        egui::Frame::new()
            .fill(background)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                let width = ui.available_width();
                ui.set_min_width(width);
                let installed = extension.installed.unwrap_or(false);
                let enabled = extension.enabled.unwrap_or(false);
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2((width * 0.24).max(140.0), 0.0),
                        Layout::top_down(Align::LEFT),
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(extension.name.clone().unwrap_or_else(|| extension.id.clone()))
                                        .strong(),
                                )
                                .wrap(),
                            );
                        },
                    );
                    ui.allocate_ui_with_layout(
                        egui::vec2((width * 0.52).max(220.0), 0.0),
                        Layout::top_down(Align::LEFT),
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(extension.description.clone().unwrap_or_default())
                                        .color(theme::MUTED),
                                )
                                .wrap(),
                            );
                        },
                    );
                    ui.allocate_ui_with_layout(
                        egui::vec2((width * 0.18).max(120.0), 0.0),
                        Layout::top_down(Align::LEFT),
                        |ui| {
                            if !installed {
                                if ui
                                    .button(format!(
                                        "{} {}",
                                        icon::DOWNLOAD_SIMPLE,
                                        tr(lang, "settings.extensions.install")
                                    ))
                                    .clicked()
                                {
                                    action = Some(Command::InstallExtension { id: extension.id.clone() });
                                }
                            } else if enabled {
                                if ui
                                    .button(format!("{} {}", icon::X, tr(lang, "settings.extensions.disable")))
                                    .clicked()
                                {
                                    action =
                                        Some(Command::SetExtensionEnabled { id: extension.id.clone(), enabled: false });
                                }
                            } else if ui
                                .button(format!("{} {}", icon::CHECK, tr(lang, "settings.extensions.enable")))
                                .clicked()
                            {
                                action = Some(Command::SetExtensionEnabled { id: extension.id.clone(), enabled: true });
                            }
                        },
                    );
                });
            });
    }
    if let Some(command) = action {
        commands.push(command);
    }
}

fn extension_config_page(
    ui: &mut Ui,
    lang: Lang,
    state: &mut SettingsState,
    section: SettingsSection,
    commands: &mut Vec<Command>,
) {
    let title_key = match section {
        SettingsSection::EventScripter => "settings.eventscripter",
        SettingsSection::Extractor => "settings.extractor",
        SettingsSection::Scheduler => "settings.scheduler",
        _ => "settings.extensions_manager",
    };
    let glyph = match section {
        SettingsSection::EventScripter => icon::CLOCK,
        SettingsSection::Extractor => icon::ARCHIVE,
        SettingsSection::Scheduler => icon::CALENDAR,
        _ => icon::PUZZLE_PIECE,
    };
    let extension = state.extension_for(section);
    let installed = extension.as_ref().and_then(|ext| ext.installed).unwrap_or(false);
    let enabled = extension.as_ref().and_then(|ext| ext.enabled).unwrap_or(false);
    let extension_id = extension.as_ref().map(|ext| ext.id.clone());
    page_title(ui, glyph, tr(lang, title_key), |ui| {
        if let Some(id) = extension_id.clone() {
            if !installed {
                if ui.button(format!("{} {}", icon::DOWNLOAD_SIMPLE, tr(lang, "settings.extensions.install"))).clicked()
                {
                    commands.push(Command::InstallExtension { id });
                }
            } else if enabled {
                if ui.button(format!("{} {}", icon::CHECK, tr(lang, "settings.extension.enabled"))).clicked() {
                    commands.push(Command::SetExtensionEnabled { id, enabled: false });
                }
            } else if ui.button(format!("{} {}", icon::X, tr(lang, "settings.extension.disabled"))).clicked() {
                commands.push(Command::SetExtensionEnabled { id, enabled: true });
            }
        } else if state.extensions.is_none() {
            ui.spinner();
        }
    });
    if state.extensions.is_some() && extension.is_none() {
        ui.label(RichText::new(tr(lang, "settings.extension.not_found")).color(theme::MUTED));
        return;
    }
    if extension.is_some() && !installed {
        ui.label(RichText::new(tr(lang, "settings.extension.not_installed")).color(theme::MUTED));
        return;
    }
    let Some(interface) = state.extension_interface(section) else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(tr(lang, "settings.loading"));
        });
        return;
    };
    let tag = format!("ext:{interface}");
    if let Some(entries) = state.configs.get_mut(&tag) {
        config_editor(ui, lang, entries, &mut state.buffers, false, commands);
    } else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(tr(lang, "settings.loading"));
        });
    }
}

fn advanced_page(ui: &mut Ui, lang: Lang, state: &mut SettingsState, commands: &mut Vec<Command>) {
    page_title(ui, icon::WARNING, tr(lang, "settings.advanced"), |_ui| {});
    let mut trigger_search = false;
    let mut reset_filter = false;
    ui.horizontal(|ui| {
        let edit = ui.add(
            egui::TextEdit::singleline(&mut state.advanced_filter)
                .desired_width(420.0)
                .hint_text(tr(lang, "settings.advanced.filter_hint")),
        );
        if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            trigger_search = true;
        }
        if ui.button(tr(lang, "settings.advanced.search")).clicked() {
            trigger_search = true;
        }
        if ui.button(tr(lang, "settings.advanced.reset")).clicked() {
            reset_filter = true;
        }
    });
    if reset_filter {
        state.advanced_filter = DEFAULT_ADVANCED_FILTER.to_string();
        trigger_search = true;
    }
    if trigger_search {
        state.remove_tag("advanced");
        state.buffers.clear();
    }
    ui.add_space(6.0);
    if let Some(entries) = state.configs.get_mut("advanced") {
        config_editor(ui, lang, entries, &mut state.buffers, false, commands);
    } else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(tr(lang, "settings.loading"));
        });
    }
}

fn settings_dialogs(ctx: &egui::Context, lang: Lang, state: &mut SettingsState, commands: &mut Vec<Command>) {
    if let Some(form) = state.account_form.as_mut() {
        let mut close = false;
        let mut submit = false;
        egui::Window::new(tr(lang, "settings.add_account"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.label(tr(lang, "settings.accounts.host"));
                ui.add(
                    egui::TextEdit::singleline(&mut form.hoster).desired_width(f32::INFINITY).hint_text("1fichier.com"),
                );
                ui.add_space(4.0);
                ui.label(tr(lang, "settings.accounts.username"));
                ui.add(egui::TextEdit::singleline(&mut form.username).desired_width(f32::INFINITY));
                ui.add_space(4.0);
                ui.label(tr(lang, "login.password"));
                let edit =
                    ui.add(egui::TextEdit::singleline(&mut form.password).password(true).desired_width(f32::INFINITY));
                if let Some(error) = &form.error {
                    ui.colored_label(theme::RED, error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button(tr(lang, "settings.cancel")).clicked()
                        || ui.input(|i| i.key_pressed(egui::Key::Escape))
                    {
                        close = true;
                    }
                    if ui.button(tr(lang, "settings.add")).clicked()
                        || (edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                    {
                        submit = true;
                    }
                });
            });
        if submit {
            if form.hoster.trim().is_empty() || form.username.trim().is_empty() || form.password.is_empty() {
                form.error = Some(tr(lang, "settings.required").to_string());
            } else {
                commands.push(Command::AddAccount {
                    hoster: form.hoster.trim().to_string(),
                    username: form.username.trim().to_string(),
                    password: form.password.clone(),
                });
                close = true;
            }
        }
        if close {
            state.account_form = None;
        }
    }

    if let Some(form) = state.basic_auth_form.as_mut() {
        let mut close = false;
        let mut submit = false;
        egui::Window::new(tr(lang, "settings.add_account"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.label(tr(lang, "settings.basic_auth.type"));
                egui::ComboBox::from_id_salt("basic_auth_kind").selected_text(form.kind.clone()).show_ui(ui, |ui| {
                    for kind in ["HTTP", "FTP"] {
                        if ui.selectable_label(form.kind == kind, kind).clicked() {
                            form.kind = kind.to_string();
                            ui.close();
                        }
                    }
                });
                ui.add_space(4.0);
                ui.label(tr(lang, "settings.basic_auth.hostmask"));
                ui.add(egui::TextEdit::singleline(&mut form.hostmask).desired_width(f32::INFINITY));
                ui.add_space(4.0);
                ui.label(tr(lang, "settings.accounts.username"));
                ui.add(egui::TextEdit::singleline(&mut form.username).desired_width(f32::INFINITY));
                ui.add_space(4.0);
                ui.label(tr(lang, "login.password"));
                let edit =
                    ui.add(egui::TextEdit::singleline(&mut form.password).password(true).desired_width(f32::INFINITY));
                if let Some(error) = &form.error {
                    ui.colored_label(theme::RED, error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button(tr(lang, "settings.cancel")).clicked()
                        || ui.input(|i| i.key_pressed(egui::Key::Escape))
                    {
                        close = true;
                    }
                    if ui.button(tr(lang, "settings.add")).clicked()
                        || (edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                    {
                        submit = true;
                    }
                });
            });
        if submit {
            if form.hostmask.trim().is_empty() || form.username.trim().is_empty() || form.password.is_empty() {
                form.error = Some(tr(lang, "settings.required").to_string());
            } else {
                commands.push(Command::AddBasicAuth {
                    kind: form.kind.clone(),
                    hostmask: form.hostmask.trim().to_string(),
                    username: form.username.trim().to_string(),
                    password: form.password.clone(),
                });
                close = true;
            }
        }
        if close {
            state.basic_auth_form = None;
        }
    }

    if let Some(action) = state.system_confirm {
        let mut close = false;
        let mut confirm = false;
        let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
        let escape = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        egui::Window::new(tr(lang, "settings.confirm.title"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.label(tr(lang, action.message_key()));
                ui.separator();
                ui.horizontal(|ui| {
                    if escape || ui.button(tr(lang, "settings.cancel")).clicked() {
                        close = true;
                    }
                    if enter || ui.button(RichText::new(tr(lang, "settings.confirm.ok")).color(theme::RED)).clicked() {
                        confirm = true;
                    }
                });
            });
        if escape {
            confirm = false;
        }
        if confirm {
            commands.push(action.command());
            close = true;
        }
        if close {
            state.system_confirm = None;
        }
    }
}

impl App {
    pub(crate) fn settings_ui(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        let connected = self.state.connection == jd_core::ConnectionStatus::Connected;
        self.settings.sync_rev(self.state.settings_rev);
        self.settings.ensure_loaded(&self.core, connected);
        let mut commands: Vec<Command> = Vec::new();
        let mut clicked_section: Option<SettingsSection> = None;

        egui::Panel::left("settings_sidebar")
            .resizable(false)
            .default_size(208.0)
            .min_size(208.0)
            .max_size(208.0)
            .frame(egui::Frame::new().fill(theme::PANEL).inner_margin(egui::Margin::symmetric(8, 8)))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("settings_sidebar_scroll").show(ui, |ui| {
                    settings_sidebar(ui, lang, self.settings.section, &mut clicked_section);
                });
            });
        if let Some(section) = clicked_section {
            self.settings.section = section;
            self.settings.buffers.clear();
            self.settings.ensure_loaded(&self.core, connected);
        }

        let section = self.settings.section;
        let state = &mut self.settings;
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::BG).inner_margin(egui::Margin::symmetric(14, 10)))
            .show(ui, |ui| {
                if !connected {
                    ui.label(RichText::new(tr(lang, "error.not_connected")).color(theme::YELLOW));
                    return;
                }
                egui::ScrollArea::vertical().id_salt("settings_content_scroll").auto_shrink([false, false]).show(
                    ui,
                    |ui| match section {
                        SettingsSection::General => general_page(ui, lang, state, &mut commands),
                        SettingsSection::Accounts => accounts_page(ui, lang, state, &mut commands),
                        SettingsSection::BasicAuth => basic_auth_page(ui, lang, state, &mut commands),
                        SettingsSection::Plugins => plugins_page(ui, lang, state, &mut commands),
                        SettingsSection::ExtensionManager => extensions_page(ui, lang, state, &mut commands),
                        SettingsSection::EventScripter | SettingsSection::Extractor | SettingsSection::Scheduler => {
                            extension_config_page(ui, lang, state, section, &mut commands)
                        }
                        SettingsSection::Advanced => advanced_page(ui, lang, state, &mut commands),
                    },
                );
            });

        settings_dialogs(ui.ctx(), lang, &mut self.settings, &mut commands);
        self.settings.ensure_loaded(&self.core, connected);
        for command in commands {
            self.core.send(command);
        }
    }
}
