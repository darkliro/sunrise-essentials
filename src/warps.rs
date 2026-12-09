use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{EssentialsError, Location, MoneyCents, PlayerId, Result};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WarpEntry {
    pub name: String,
    pub location: Location,
    pub last_owner: Option<PlayerId>,
    pub created_at: u64,
    pub updated_at: u64,
    pub cost: MoneyCents,
}

impl WarpEntry {
    pub fn permission_node(&self) -> String {
        format!("essentials.warps.{}", self.name)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WarpStore {
    warps: BTreeMap<String, WarpEntry>,
}

impl WarpStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn normalize_name(name: &str) -> Result<String> {
        let trimmed = name.trim();
        if trimmed.is_empty()
            || !trimmed
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(EssentialsError::InvalidArgument(format!(
                "invalid warp name: {name}"
            )));
        }
        Ok(trimmed.to_ascii_lowercase())
    }

    pub fn set_warp(
        &mut self,
        name: &str,
        location: Location,
        owner: Option<PlayerId>,
        now_secs: u64,
    ) -> Result<WarpEntry> {
        let key = Self::normalize_name(name)?;
        let created_at = self.warps.get(&key).map_or(now_secs, |w| w.created_at);
        let cost = self.warps.get(&key).map_or(0, |w| w.cost);
        let entry = WarpEntry {
            name: key.clone(),
            location,
            last_owner: owner,
            created_at,
            updated_at: now_secs,
            cost,
        };
        self.warps.insert(key, entry.clone());
        Ok(entry)
    }

    pub fn set_warp_cost(&mut self, name: &str, cost: MoneyCents) -> Result<()> {
        if cost < 0 {
            return Err(EssentialsError::InvalidArgument(
                "warp cost cannot be negative".into(),
            ));
        }
        let key = Self::normalize_name(name)?;
        let entry = self
            .warps
            .get_mut(&key)
            .ok_or_else(|| EssentialsError::InvalidArgument(format!("warp not found: {key}")))?;
        entry.cost = cost;
        Ok(())
    }

    pub fn del_warp(&mut self, name: &str) -> Result<WarpEntry> {
        let key = Self::normalize_name(name)?;
        self.warps
            .remove(&key)
            .ok_or_else(|| EssentialsError::InvalidArgument(format!("warp not found: {key}")))
    }

    pub fn get_warp(&self, name: &str) -> Result<&WarpEntry> {
        let key = Self::normalize_name(name)?;
        self.warps
            .get(&key)
            .ok_or_else(|| EssentialsError::InvalidArgument(format!("warp not found: {key}")))
    }

    pub fn warp_info(&self, name: &str) -> Result<WarpEntry> {
        self.get_warp(name).cloned()
    }

    pub fn list_warps(&self) -> Vec<String> {
        self.warps.keys().cloned().collect()
    }

    pub fn list_accessible_warps<F>(&self, mut has_permission: F) -> Vec<String>
    where
        F: FnMut(&str) -> bool,
    {
        self.warps
            .values()
            .filter(|w| has_permission(&w.permission_node()))
            .map(|w| w.name.clone())
            .collect()
    }

    pub fn len(&self) -> usize {
        self.warps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.warps.is_empty()
    }
}
