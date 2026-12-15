use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{EssentialsError, MoneyCents, PlayerId, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KitItem {
    pub material: String,
    pub amount: u32,
    pub display_name: Option<String>,
    pub lore: Vec<String>,
    pub enchantments: BTreeMap<String, u16>,
}

impl KitItem {
    pub fn new(material: impl Into<String>, amount: u32) -> Self {
        Self {
            material: material.into(),
            amount,
            display_name: None,
            lore: Vec::new(),
            enchantments: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KitDelay {
    NoCooldown,
    CooldownSecs(u64),
    OneTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KitDefinition {
    pub name: String,
    pub delay: KitDelay,
    pub items: Vec<KitItem>,
    pub cost: MoneyCents,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct KitsService {
    kits: BTreeMap<String, KitDefinition>,
    #[serde(with = "claims_serde")]
    claims: BTreeMap<(PlayerId, String), u64>,
}

mod claims_serde {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Deserializer, Serializer, ser::SerializeSeq};

    use crate::PlayerId;

    pub fn serialize<S>(
        claims: &BTreeMap<(PlayerId, String), u64>,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut seq = serializer.serialize_seq(Some(claims.len()))?;
        for ((player, name), claimed_at) in claims {
            seq.serialize_element(&(player, name, claimed_at))?;
        }
        seq.end()
    }

    pub fn deserialize<'de, D>(
        deserializer: D,
    ) -> Result<BTreeMap<(PlayerId, String), u64>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let entries = Vec::<(PlayerId, String, u64)>::deserialize(deserializer)?;
        Ok(entries
            .into_iter()
            .map(|(player, name, claimed_at)| ((player, name), claimed_at))
            .collect())
    }
}

impl KitsService {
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
                "invalid kit name: {name}"
            )));
        }
        Ok(trimmed.to_ascii_lowercase())
    }

    pub fn create_kit(
        &mut self,
        name: &str,
        delay: KitDelay,
        items: Vec<KitItem>,
    ) -> Result<KitDefinition> {
        let key = Self::normalize_name(name)?;
        if items.is_empty() {
            return Err(EssentialsError::InvalidArgument(
                "kit must contain at least one item".to_string(),
            ));
        }
        if items
            .iter()
            .any(|item| item.amount == 0 || item.material.trim().is_empty())
        {
            return Err(EssentialsError::InvalidArgument(
                "kit items must have a non-empty material and positive amount".to_string(),
            ));
        }
        let def = KitDefinition {
            name: key.clone(),
            delay,
            items,
            cost: 0,
        };
        self.kits.insert(key, def.clone());
        Ok(def)
    }

    pub fn delete_kit(&mut self, name: &str) -> Result<KitDefinition> {
        let key = Self::normalize_name(name)?;
        self.kits
            .remove(&key)
            .ok_or_else(|| EssentialsError::InvalidArgument(format!("kit not found: {key}")))
    }

    pub fn get_kit(&self, name: &str) -> Result<&KitDefinition> {
        let key = Self::normalize_name(name)?;
        self.kits
            .get(&key)
            .ok_or_else(|| EssentialsError::InvalidArgument(format!("kit not found: {key}")))
    }

    pub fn list_kits(&self) -> Vec<String> {
        self.kits.keys().cloned().collect()
    }

    pub fn remaining_cooldown(
        &self,
        player: PlayerId,
        name: &str,
        now_secs: u64,
    ) -> Result<Option<u64>> {
        let kit = self.get_kit(name)?;
        let Some(&last_claim) = self.claims.get(&(player, kit.name.clone())) else {
            return Ok(None);
        };
        match kit.delay {
            KitDelay::NoCooldown => Ok(None),
            KitDelay::OneTime => Ok(Some(u64::MAX)),
            KitDelay::CooldownSecs(delay) => {
                let ready_at = last_claim.saturating_add(delay);
                if now_secs < ready_at {
                    Ok(Some(ready_at - now_secs))
                } else {
                    Ok(None)
                }
            }
        }
    }

    pub fn claim_kit(
        &mut self,
        player: PlayerId,
        name: &str,
        now_secs: u64,
        bypass_cooldown: bool,
    ) -> Result<Vec<KitItem>> {
        let kit = self.get_kit(name)?.clone();
        if !bypass_cooldown && let Some(&last_claim) = self.claims.get(&(player, kit.name.clone()))
        {
            match kit.delay {
                KitDelay::NoCooldown => {}
                KitDelay::OneTime => {
                    return Err(EssentialsError::PermissionDenied(format!(
                        "one-time kit {} already claimed",
                        kit.name
                    )));
                }
                KitDelay::CooldownSecs(delay) => {
                    let ready_at = last_claim.saturating_add(delay);
                    if now_secs < ready_at {
                        return Err(EssentialsError::CooldownActive {
                            remaining_secs: ready_at - now_secs,
                        });
                    }
                }
            }
        }
        self.claims.insert((player, kit.name), now_secs);
        Ok(kit.items)
    }

    pub fn reset_cooldown(&mut self, player: PlayerId, name: &str) -> Result<bool> {
        let key = Self::normalize_name(name)?;
        Ok(self.claims.remove(&(player, key)).is_some())
    }

    pub fn reset_all_cooldowns(&mut self, player: PlayerId) {
        self.claims.retain(|(p, _), _| *p != player);
    }
}
