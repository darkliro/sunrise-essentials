use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::{EssentialsError, Location, PlayerId, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimedPunishment {
    pub reason: String,
    pub issued_by: Option<PlayerId>,
    pub issued_at_secs: u64,
    pub expires_at_secs: Option<u64>,
}

impl TimedPunishment {
    pub fn is_active(&self, now_secs: u64) -> bool {
        match self.expires_at_secs {
            Some(exp) => now_secs < exp,
            None => true,
        }
    }

    pub fn remaining_secs(&self, now_secs: u64) -> Option<u64> {
        self.expires_at_secs.map(|exp| exp.saturating_sub(now_secs))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JailSentence {
    pub jail_name: String,
    pub punishment: TimedPunishment,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KickRecord {
    pub target: PlayerId,
    pub issued_by: Option<PlayerId>,
    pub reason: String,
    pub issued_at_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerVitals {
    pub health: f32,
    pub max_health: f32,
    pub food_level: u8,
    pub saturation: f32,
    pub fire_ticks: u32,
}

impl Default for PlayerVitals {
    fn default() -> Self {
        Self {
            health: 20.0,
            max_health: 20.0,
            food_level: 20,
            saturation: 5.0,
            fire_ticks: 0,
        }
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct ModerationService {
    mutes: HashMap<PlayerId, TimedPunishment>,
    bans: HashMap<PlayerId, TimedPunishment>,
    jails: HashMap<String, Location>,
    jailed: HashMap<PlayerId, JailSentence>,
    kicks: Vec<KickRecord>,
    vanished: HashSet<PlayerId>,
    god_mode: HashSet<PlayerId>,
    flying: HashSet<PlayerId>,
    vitals: HashMap<PlayerId, PlayerVitals>,
}

impl ModerationService {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn mute(
        &mut self,
        target: PlayerId,
        issued_by: Option<PlayerId>,
        duration_secs: Option<u64>,
        reason: impl Into<String>,
        now_secs: u64,
    ) -> Result<TimedPunishment> {
        if let Some(0) = duration_secs {
            return Err(EssentialsError::InvalidArgument(
                "mute duration must be greater than zero".into(),
            ));
        }
        let reason = normalize_reason(reason.into(), "Muted by an operator.");
        let entry = TimedPunishment {
            reason,
            issued_by,
            issued_at_secs: now_secs,
            expires_at_secs: duration_secs.map(|d| now_secs.saturating_add(d)),
        };
        self.mutes.insert(target, entry.clone());
        Ok(entry)
    }

    pub fn unmute(&mut self, target: PlayerId) -> bool {
        self.mutes.remove(&target).is_some()
    }

    pub fn active_mute(&mut self, target: PlayerId, now_secs: u64) -> Option<&TimedPunishment> {
        let expired = self
            .mutes
            .get(&target)
            .is_some_and(|m| !m.is_active(now_secs));
        if expired {
            self.mutes.remove(&target);
            return None;
        }
        self.mutes.get(&target)
    }

    pub fn is_muted(&mut self, target: PlayerId, now_secs: u64) -> bool {
        self.active_mute(target, now_secs).is_some()
    }

    pub fn set_jail(&mut self, name: impl Into<String>, location: Location) -> Result<()> {
        let key = normalize_name(&name.into())?;
        self.jails.insert(key, location);
        Ok(())
    }

    pub fn del_jail(&mut self, name: &str) -> bool {
        self.jails
            .remove(&name.trim().to_ascii_lowercase())
            .is_some()
    }

    pub fn jail_location(&self, name: &str) -> Option<&Location> {
        self.jails.get(&name.trim().to_ascii_lowercase())
    }

    pub fn jail(
        &mut self,
        target: PlayerId,
        jail_name: &str,
        issued_by: Option<PlayerId>,
        duration_secs: Option<u64>,
        reason: impl Into<String>,
        now_secs: u64,
    ) -> Result<(&Location, JailSentence)> {
        if let Some(0) = duration_secs {
            return Err(EssentialsError::InvalidArgument(
                "jail duration must be greater than zero".into(),
            ));
        }
        let key = normalize_name(jail_name)?;
        if !self.jails.contains_key(&key) {
            return Err(EssentialsError::InvalidArgument(format!(
                "unknown jail: {jail_name}"
            )));
        }
        let sentence = JailSentence {
            jail_name: key.clone(),
            punishment: TimedPunishment {
                reason: normalize_reason(reason.into(), "Jailed by an operator."),
                issued_by,
                issued_at_secs: now_secs,
                expires_at_secs: duration_secs.map(|d| now_secs.saturating_add(d)),
            },
        };
        self.jailed.insert(target, sentence.clone());
        let loc = self.jails.get(&key).ok_or_else(|| {
            EssentialsError::InvalidArgument(format!("unknown jail: {jail_name}"))
        })?;
        Ok((loc, sentence))
    }

    pub fn unjail(&mut self, target: PlayerId) -> bool {
        self.jailed.remove(&target).is_some()
    }

    pub fn active_jail(&mut self, target: PlayerId, now_secs: u64) -> Option<&JailSentence> {
        let expired = self
            .jailed
            .get(&target)
            .is_some_and(|j| !j.punishment.is_active(now_secs));
        if expired {
            self.jailed.remove(&target);
            return None;
        }
        self.jailed.get(&target)
    }

    pub fn is_jailed(&mut self, target: PlayerId, now_secs: u64) -> bool {
        self.active_jail(target, now_secs).is_some()
    }

    pub fn tempban(
        &mut self,
        target: PlayerId,
        issued_by: Option<PlayerId>,
        duration_secs: u64,
        reason: impl Into<String>,
        now_secs: u64,
    ) -> Result<TimedPunishment> {
        if duration_secs == 0 {
            return Err(EssentialsError::InvalidArgument(
                "tempban duration must be greater than zero".into(),
            ));
        }
        let entry = TimedPunishment {
            reason: normalize_reason(reason.into(), "Temporarily banned."),
            issued_by,
            issued_at_secs: now_secs,
            expires_at_secs: Some(now_secs.saturating_add(duration_secs)),
        };
        self.bans.insert(target, entry.clone());
        Ok(entry)
    }

    pub fn unban(&mut self, target: PlayerId) -> bool {
        self.bans.remove(&target).is_some()
    }

    pub fn active_ban(&mut self, target: PlayerId, now_secs: u64) -> Option<&TimedPunishment> {
        let expired = self
            .bans
            .get(&target)
            .is_some_and(|b| !b.is_active(now_secs));
        if expired {
            self.bans.remove(&target);
            return None;
        }
        self.bans.get(&target)
    }

    pub fn is_banned(&mut self, target: PlayerId, now_secs: u64) -> bool {
        self.active_ban(target, now_secs).is_some()
    }

    pub fn kick(
        &mut self,
        target: PlayerId,
        issued_by: Option<PlayerId>,
        reason: impl Into<String>,
        now_secs: u64,
    ) -> KickRecord {
        let record = KickRecord {
            target,
            issued_by,
            reason: normalize_reason(reason.into(), "Kicked from the server."),
            issued_at_secs: now_secs,
        };
        self.kicks.push(record.clone());
        record
    }

    pub fn kick_history(&self) -> &[KickRecord] {
        &self.kicks
    }

    pub fn set_vanish(&mut self, player: PlayerId, enabled: bool) -> bool {
        if enabled {
            self.vanished.insert(player);
        } else {
            self.vanished.remove(&player);
        }
        enabled
    }

    pub fn toggle_vanish(&mut self, player: PlayerId) -> bool {
        let next = !self.vanished.contains(&player);
        self.set_vanish(player, next)
    }

    pub fn is_vanished(&self, player: PlayerId) -> bool {
        self.vanished.contains(&player)
    }

    pub fn can_see(
        &self,
        viewer: PlayerId,
        target: PlayerId,
        viewer_can_see_vanished: bool,
    ) -> bool {
        viewer == target || !self.is_vanished(target) || viewer_can_see_vanished
    }

    pub fn set_god(&mut self, player: PlayerId, enabled: bool) -> bool {
        if enabled {
            self.god_mode.insert(player);
        } else {
            self.god_mode.remove(&player);
        }
        enabled
    }

    pub fn toggle_god(&mut self, player: PlayerId) -> bool {
        let next = !self.god_mode.contains(&player);
        self.set_god(player, next)
    }

    pub fn is_god(&self, player: PlayerId) -> bool {
        self.god_mode.contains(&player)
    }

    pub fn set_fly(&mut self, player: PlayerId, enabled: bool) -> bool {
        if enabled {
            self.flying.insert(player);
        } else {
            self.flying.remove(&player);
        }
        enabled
    }

    pub fn toggle_fly(&mut self, player: PlayerId) -> bool {
        let next = !self.flying.contains(&player);
        self.set_fly(player, next)
    }

    pub fn is_flying(&self, player: PlayerId) -> bool {
        self.flying.contains(&player)
    }

    pub fn set_vitals(&mut self, player: PlayerId, vitals: PlayerVitals) {
        self.vitals.insert(player, vitals);
    }

    pub fn vitals(&self, player: PlayerId) -> PlayerVitals {
        self.vitals.get(&player).cloned().unwrap_or_default()
    }

    pub fn heal(&mut self, player: PlayerId) -> PlayerVitals {
        let entry = self.vitals.entry(player).or_default();
        entry.health = entry.max_health;
        entry.food_level = 20;
        entry.saturation = 10.0;
        entry.fire_ticks = 0;
        entry.clone()
    }

    pub fn feed(&mut self, player: PlayerId) -> PlayerVitals {
        let entry = self.vitals.entry(player).or_default();
        entry.food_level = 20;
        entry.saturation = 10.0;
        entry.clone()
    }
}

fn normalize_reason(reason: String, default: &str) -> String {
    let trimmed = reason.trim();
    if trimmed.is_empty() {
        default.to_string()
    } else {
        trimmed.to_string()
    }
}

fn normalize_name(name: &str) -> Result<String> {
    let trimmed = name.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return Err(EssentialsError::InvalidArgument(
            "name cannot be empty".into(),
        ));
    }
    Ok(trimmed)
}
