use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{EssentialsError, Location, Result};

pub const DEFAULT_SPAWN_GROUP: &str = "default";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SpawnStore {
    spawns: BTreeMap<String, Location>,
}

impl SpawnStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn normalize_group(group: Option<&str>) -> Result<String> {
        let raw = group.unwrap_or(DEFAULT_SPAWN_GROUP).trim();
        let effective = if raw.is_empty() {
            DEFAULT_SPAWN_GROUP
        } else {
            raw
        };
        if !effective
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(EssentialsError::InvalidArgument(format!(
                "invalid spawn group: {effective}"
            )));
        }
        Ok(effective.to_ascii_lowercase())
    }

    pub fn set_spawn(&mut self, group: Option<&str>, location: Location) -> Result<String> {
        let key = Self::normalize_group(group)?;
        self.spawns.insert(key.clone(), location);
        Ok(key)
    }

    pub fn get_spawn(&self, group: Option<&str>) -> Result<Location> {
        let key = Self::normalize_group(group)?;
        if let Some(loc) = self.spawns.get(&key) {
            return Ok(loc.clone());
        }
        if key != DEFAULT_SPAWN_GROUP
            && let Some(default_loc) = self.spawns.get(DEFAULT_SPAWN_GROUP)
        {
            return Ok(default_loc.clone());
        }
        Err(EssentialsError::InvalidArgument(format!(
            "spawn not set for group: {key}"
        )))
    }

    pub fn del_spawn(&mut self, group: Option<&str>) -> Result<Location> {
        let key = Self::normalize_group(group)?;
        self.spawns
            .remove(&key)
            .ok_or_else(|| EssentialsError::InvalidArgument(format!("spawn not set: {key}")))
    }

    pub fn list_groups(&self) -> Vec<String> {
        self.spawns.keys().cloned().collect()
    }
}
