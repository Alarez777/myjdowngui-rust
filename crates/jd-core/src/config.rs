//! Local configuration (non-secret settings plus the e-mail) and password
//! storage. Passwords go to the OS keyring when it is available; only if
//! that fails are they kept in the 0600 config file as a fallback.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const KEYRING_SERVICE: &str = "myjdowngui-rust";

fn default_zoom() -> u16 {
    100
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("config I/O: {0}")]
    Io(#[from] io::Error),
    #[error("config encoding: {0}")]
    Encode(#[from] toml::ser::Error),
    #[error("config decoding: {0}")]
    Decode(#[from] toml::de::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub email: Option<String>,
    /// Only written when the OS keyring is unavailable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    /// Last device id (or name); matched against the account's devices.
    pub device: Option<String>,
    /// "es", "en", or None to follow the system locale.
    pub language: Option<String>,
    pub direct: bool,
    pub events: bool,
    pub remember_credentials: bool,
    /// Interface scale in percent; 100 is the default size.
    #[serde(default = "default_zoom")]
    pub zoom_percent: u16,
    /// Ask for confirmation before removing items from the list.
    pub confirm_delete: bool,
    /// Listen locally for browser Click'N'Load requests.
    pub cnl_enabled: bool,
    /// Local loopback port for the Click'N'Load server (default 9666).
    pub cnl_port: u16,
    /// Device id/name that receives Click'N'Load packages without asking.
    pub cnl_default_device: Option<String>,
    /// Monitor the clipboard and add captured links to the current device.
    pub clipboard_capture: bool,
    /// Extra direct addresses keyed by device id or name.
    pub direct_addresses: BTreeMap<String, Vec<String>>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            email: None,
            password: None,
            device: None,
            language: None,
            direct: true,
            events: true,
            remember_credentials: true,
            zoom_percent: default_zoom(),
            confirm_delete: true,
            cnl_enabled: true,
            cnl_port: 9666,
            cnl_default_device: None,
            clipboard_capture: false,
            direct_addresses: BTreeMap::new(),
        }
    }
}

impl Config {
    pub fn config_dir() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| std::env::temp_dir().join("myjdowngui-rust-config"))
            .join("myjdowngui-rust")
    }

    pub fn default_path() -> PathBuf {
        Self::config_dir().join("config.toml")
    }

    /// Load the user's config; a missing or broken file gives defaults.
    pub fn load() -> Self {
        let path = Self::default_path();
        match Self::load_from(&path) {
            Ok(config) => config,
            Err(e) => {
                eprintln!("myjdowngui-rust: using default config ({e})");
                Config::default()
            }
        }
    }

    pub fn load_from(path: &Path) -> Result<Self, ConfigError> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Config::default()),
            Err(e) => return Err(e.into()),
        };
        Ok(toml::from_str(&text)?)
    }

    pub fn save(&self) -> Result<(), ConfigError> {
        self.save_to(&Self::default_path())
    }

    pub fn save_to(&self, path: &Path) -> Result<(), ConfigError> {
        let text = toml::to_string_pretty(self)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
            restrict_dir(parent);
        }
        let tmp = path.with_extension(format!("toml.{}.tmp", std::process::id()));
        write_private(&tmp, text.as_bytes())?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Password from the OS keyring, falling back to the config file.
    pub fn stored_password(&self) -> Option<String> {
        self.email.as_deref().and_then(|email| self.stored_password_for(email))
    }

    /// Password for a given account e-mail: keyring first, then the
    /// 0600-file fallback. Kept separate from `self.email` so callers can
    /// migrate an old spelling of the address.
    pub fn stored_password_for(&self, email: &str) -> Option<String> {
        if let Some(password) = keyring_password(email) {
            return Some(password);
        }
        self.password.clone()
    }

    /// Remember the credentials: keyring first, 0600 file fallback.
    pub fn remember_password(&mut self, email: &str, password: &str) {
        self.email = Some(email.to_string());
        if keyring_set_password(email, password) {
            self.password = None;
        } else {
            self.password = Some(password.to_string());
        }
    }

    pub fn forget_password(&mut self) {
        if let Some(email) = self.email.take() {
            keyring_delete_password(&email);
        }
        self.password = None;
    }
}

/// Read the password for `email` from the OS keyring, if reachable.
pub fn keyring_password(email: &str) -> Option<String> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, email).ok()?;
    entry.get_password().ok()
}

fn keyring_set_password(email: &str, password: &str) -> bool {
    let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, email) else { return false };
    entry.set_password(password).is_ok()
}

fn keyring_delete_password(email: &str) {
    if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, email) {
        let _ = entry.delete_credential();
    }
}

fn restrict_dir(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    let _ = dir;
}

fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn missing_file_gives_defaults() {
        let dir = tempdir().unwrap();
        let cfg = Config::load_from(&dir.path().join("nope.toml")).unwrap();
        assert!(cfg.direct);
        assert!(cfg.events);
        assert!(cfg.email.is_none());
        assert_eq!(cfg.zoom_percent, 100);
        assert!(cfg.confirm_delete);
        assert!(cfg.cnl_enabled);
        assert_eq!(cfg.cnl_port, 9666);
        assert!(cfg.cnl_default_device.is_none());
        assert!(!cfg.clipboard_capture);
    }

    #[test]
    fn roundtrip_keeps_all_settings() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("cfg/config.toml");
        let mut cfg = Config {
            email: Some("a@b.c".into()),
            device: Some("dev1".into()),
            language: Some("es".into()),
            direct: false,
            events: false,
            remember_credentials: false,
            zoom_percent: 150,
            confirm_delete: false,
            ..Default::default()
        };
        cfg.direct_addresses.insert("jd2@docker".into(), vec!["http://192.168.1.30:3129".into()]);
        cfg.save_to(&path).unwrap();
        let back = Config::load_from(&path).unwrap();
        assert_eq!(back.email.as_deref(), Some("a@b.c"));
        assert_eq!(back.device.as_deref(), Some("dev1"));
        assert_eq!(back.language.as_deref(), Some("es"));
        assert!(!back.direct && !back.events && !back.remember_credentials);
        assert_eq!(back.zoom_percent, 150);
        assert!(!back.confirm_delete);
        assert_eq!(back.direct_addresses["jd2@docker"], vec!["http://192.168.1.30:3129"]);
    }

    #[test]
    fn password_fallback_is_serialised_only_when_present() {
        // No keyring in the test environment: this only checks the shape of
        // the fallback path, not the OS keyring itself.
        let mut cfg = Config { email: Some("x@y.z".into()), password: Some("secret".into()), ..Default::default() };
        let text = toml::to_string(&cfg).unwrap();
        assert!(text.contains("password = \"secret\""));
        cfg.password = None;
        let text = toml::to_string(&cfg).unwrap();
        assert!(!text.contains("password"));
    }
}
