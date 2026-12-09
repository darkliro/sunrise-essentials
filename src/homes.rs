use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{EssentialsError, Location, PlayerId, Result};

pub const DEFAULT_HOME_NAME: &str = "home";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HomeEntry {
    pub name: String,
    pub location: Location,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HomeStore {
    homes: BTreeMap<PlayerId, BTreeMap<String, HomeEntry>>,
    bed_homes: BTreeMap<PlayerId, Location>,
}

impl HomeStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn normalize_name(name: Option<&str>) -> Result<String> {
        let raw = name.unwrap_or(DEFAULT_HOME_NAME).trim();
        let effective = if raw.is_empty() {
            DEFAULT_HOME_NAME
        } else {
            raw
        };
        if !effective
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(EssentialsError::InvalidArgument(format!(
                "invalid home name: {effective}"
            )));
        }
        Ok(effective.to_ascii_lowercase())
    }

    pub fn set_home(
        &mut self,
        player: PlayerId,
        name: Option<&str>,
        location: Location,
        max_homes: Option<usize>,
        now_secs: u64,
    ) -> Result<HomeEntry> {
        let key = Self::normalize_name(name)?;
        let player_homes = self.homes.entry(player).or_default();
        let is_new = !player_homes.contains_key(&key);
        if is_new
            && let Some(limit) = max_homes
            && player_homes.len() >= limit
        {
            return Err(EssentialsError::PermissionDenied(format!(
                "home limit reached ({limit})"
            )));
        }
        let entry = HomeEntry {
            name: key.clone(),
            location,
            updated_at: now_secs,
        };
        player_homes.insert(key, entry.clone());
        Ok(entry)
    }

    pub fn get_home(&self, player: PlayerId, name: Option<&str>) -> Result<Location> {
        let key = Self::normalize_name(name)?;
        if key == "bed"
            && let Some(bed) = self.bed_homes.get(&player)
        {
            return Ok(bed.clone());
        }
        if let Some(player_homes) = self.homes.get(&player) {
            if let Some(entry) = player_homes.get(&key) {
                return Ok(entry.location.clone());
            }
            if name.is_none()
                && player_homes.len() == 1
                && let Some(only) = player_homes.values().next()
            {
                return Ok(only.location.clone());
            }
        }
        if name.is_none()
            && let Some(bed) = self.bed_homes.get(&player)
        {
            return Ok(bed.clone());
        }
        Err(EssentialsError::InvalidArgument(format!(
            "home not found: {key}"
        )))
    }

    pub fn del_home(&mut self, player: PlayerId, name: Option<&str>) -> Result<HomeEntry> {
        let key = Self::normalize_name(name)?;
        let Some(player_homes) = self.homes.get_mut(&player) else {
            return Err(EssentialsError::InvalidArgument(format!(
                "home not found: {key}"
            )));
        };
        player_homes
            .remove(&key)
            .ok_or_else(|| EssentialsError::InvalidArgument(format!("home not found: {key}")))
    }

    pub fn list_homes(&self, player: PlayerId) -> Vec<String> {
        self.homes
            .get(&player)
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default()
    }

    pub fn home_count(&self, player: PlayerId) -> usize {
        self.homes.get(&player).map_or(0, BTreeMap::len)
    }

    pub fn set_bed_home(&mut self, player: PlayerId, location: Location) {
        self.bed_homes.insert(player, location);
    }

    pub fn clear_bed_home(&mut self, player: PlayerId) -> Option<Location> {
        self.bed_homes.remove(&player)
    }
}
