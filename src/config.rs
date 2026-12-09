//! EssentialsX-style `config.yml` schema, defaults, validation, and hot reload.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

use crate::{EssentialsError, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MessageSettings {
    pub prefix: String,
    pub color_codes: bool,
}

impl Default for MessageSettings {
    fn default() -> Self {
        Self {
            prefix: "&7[&bEssentials&7] ".to_string(),
            color_codes: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UserDataSettings {
    pub max_mail: usize,
    pub default_homes: u32,
}

impl Default for UserDataSettings {
    fn default() -> Self {
        Self {
            max_mail: 100,
            default_homes: 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PermissionSettings {
    pub default_group: String,
    pub allow_wildcards: bool,
}

impl Default for PermissionSettings {
    fn default() -> Self {
        Self {
            default_group: "default".to_string(),
            allow_wildcards: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EssentialsConfig {
    pub locale: String,
    pub data_folder: PathBuf,
    pub save_interval_secs: u64,
    pub debug: bool,
    pub messages: MessageSettings,
    pub userdata: UserDataSettings,
    pub permissions: PermissionSettings,
}

impl Default for EssentialsConfig {
    fn default() -> Self {
        Self {
            locale: "en".to_string(),
            data_folder: PathBuf::from("plugins/SunriseEssentials"),
            save_interval_secs: 300,
            debug: false,
            messages: MessageSettings::default(),
            userdata: UserDataSettings::default(),
            permissions: PermissionSettings::default(),
        }
    }
}

impl EssentialsConfig {
    pub fn validate(&self) -> Result<()> {
        if self.locale.trim().is_empty() {
            return Err(EssentialsError::InvalidArgument(
                "locale must not be empty".to_string(),
            ));
        }
        if self.locale.contains('/') || self.locale.contains('\\') {
            return Err(EssentialsError::InvalidArgument(
                "locale must not contain path separators".to_string(),
            ));
        }
        if self.data_folder.as_os_str().is_empty() {
            return Err(EssentialsError::InvalidArgument(
                "data_folder must not be empty".to_string(),
            ));
        }
        if self.save_interval_secs == 0 {
            return Err(EssentialsError::InvalidArgument(
                "save_interval_secs must be greater than zero".to_string(),
            ));
        }
        if self.userdata.max_mail == 0 {
            return Err(EssentialsError::InvalidArgument(
                "userdata.max_mail must be greater than zero".to_string(),
            ));
        }
        if self.permissions.default_group.trim().is_empty() {
            return Err(EssentialsError::InvalidArgument(
                "permissions.default_group must not be empty".to_string(),
            ));
        }
        Ok(())
    }

    pub fn from_toml(text: &str) -> Result<Self> {
        let config: Self = toml::from_str(text).map_err(|error| {
            EssentialsError::InvalidArgument(format!("invalid configuration: {error}"))
        })?;
        config.validate()?;
        Ok(config)
    }

    pub fn to_toml(&self) -> Result<String> {
        toml::to_string_pretty(self).map_err(|error| {
            EssentialsError::Storage(format!("unable to serialize configuration: {error}"))
        })
    }

    pub fn load_from_path(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).map_err(|error| {
            EssentialsError::Storage(format!(
                "unable to read configuration {}: {error}",
                path.display()
            ))
        })?;
        Self::from_toml(&text)
    }
}

/// Shared configuration handle that swaps in a validated snapshot on reload.
#[derive(Debug, Clone)]
pub struct ConfigStore {
    inner: Arc<RwLock<EssentialsConfig>>,
}

impl ConfigStore {
    pub fn new(config: EssentialsConfig) -> Result<Self> {
        config.validate()?;
        Ok(Self {
            inner: Arc::new(RwLock::new(config)),
        })
    }

    pub fn snapshot(&self) -> EssentialsConfig {
        match self.inner.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Parses and validates first so a failed reload leaves the active config untouched.
    pub fn reload_from_str(&self, text: &str) -> Result<()> {
        let next = EssentialsConfig::from_toml(text)?;
        match self.inner.write() {
            Ok(mut guard) => *guard = next,
            Err(poisoned) => *poisoned.into_inner() = next,
        }
        Ok(())
    }

    pub fn reload_from_path(&self, path: &Path) -> Result<()> {
        let text = std::fs::read_to_string(path).map_err(|error| {
            EssentialsError::Storage(format!(
                "unable to read configuration {}: {error}",
                path.display()
            ))
        })?;
        self.reload_from_str(&text)
    }
}
