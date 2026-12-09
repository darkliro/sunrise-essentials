//! Per-player persistent data: homes, money, mute, jail, mail, ignores, nick, timestamps.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{EssentialsError, Location, MoneyCents, PlayerId, Result};

pub const USERDATA_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JailState {
    pub jail: String,
    pub until_secs: Option<u64>,
}

impl JailState {
    pub fn is_active(&self, now_secs: u64) -> bool {
        self.until_secs.is_none_or(|until| now_secs < until)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailMessage {
    pub from: PlayerId,
    pub from_name: String,
    pub sent_at_secs: u64,
    pub body: String,
    pub read: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserData {
    pub uuid: PlayerId,
    pub username: String,
    pub homes: BTreeMap<String, Location>,
    pub money: MoneyCents,
    pub muted: bool,
    pub mute_reason: Option<String>,
    pub jail: Option<JailState>,
    pub mail: Vec<MailMessage>,
    pub ignored: BTreeSet<PlayerId>,
    pub nick: Option<String>,
    pub first_joined_at: u64,
    pub last_seen_at: u64,
}

impl UserData {
    pub fn new(uuid: PlayerId, username: impl Into<String>, now_secs: u64) -> Self {
        Self {
            uuid,
            username: username.into(),
            homes: BTreeMap::new(),
            money: 0,
            muted: false,
            mute_reason: None,
            jail: None,
            mail: Vec::new(),
            ignored: BTreeSet::new(),
            nick: None,
            first_joined_at: now_secs,
            last_seen_at: now_secs,
        }
    }

    pub fn set_home(&mut self, name: &str, location: Location) -> Option<Location> {
        self.homes.insert(name.to_string(), location)
    }

    pub fn remove_home(&mut self, name: &str) -> Option<Location> {
        self.homes.remove(name)
    }

    pub fn home(&self, name: &str) -> Option<&Location> {
        self.homes.get(name)
    }

    pub fn set_muted(&mut self, muted: bool, reason: Option<&str>) {
        self.muted = muted;
        self.mute_reason = if muted {
            reason.map(str::to_string)
        } else {
            None
        };
    }

    pub fn jail(&mut self, jail: &str, until_secs: Option<u64>) {
        self.jail = Some(JailState {
            jail: jail.to_string(),
            until_secs,
        });
    }

    pub fn unjail(&mut self) -> Option<JailState> {
        self.jail.take()
    }

    pub fn send_mail(
        &mut self,
        from: PlayerId,
        from_name: &str,
        body: &str,
        now_secs: u64,
    ) -> &MailMessage {
        self.mail.push(MailMessage {
            from,
            from_name: from_name.to_string(),
            sent_at_secs: now_secs,
            body: body.to_string(),
            read: false,
        });
        let last = self.mail.len() - 1;
        &self.mail[last]
    }

    pub fn unread_mail(&self) -> impl Iterator<Item = &MailMessage> {
        self.mail.iter().filter(|mail| !mail.read)
    }

    pub fn mark_mail_read(&mut self, index: usize) -> bool {
        match self.mail.get_mut(index) {
            Some(mail) => {
                mail.read = true;
                true
            }
            None => false,
        }
    }

    pub fn set_ignored(&mut self, target: PlayerId, ignored: bool) {
        if ignored {
            self.ignored.insert(target);
        } else {
            self.ignored.remove(&target);
        }
    }

    pub fn is_ignoring(&self, target: PlayerId) -> bool {
        self.ignored.contains(&target)
    }

    pub fn set_nick(&mut self, nick: Option<&str>) {
        self.nick = nick
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
    }
}

#[derive(Debug, Clone, Default)]
pub struct UserStore {
    users: BTreeMap<PlayerId, UserData>,
    names: BTreeMap<String, PlayerId>,
}

impl UserStore {
    pub fn len(&self) -> usize {
        self.users.len()
    }

    pub fn is_empty(&self) -> bool {
        self.users.is_empty()
    }

    pub fn get(&self, uuid: PlayerId) -> Option<&UserData> {
        self.users.get(&uuid)
    }

    pub fn get_mut(&mut self, uuid: PlayerId) -> Option<&mut UserData> {
        self.users.get_mut(&uuid)
    }

    pub fn iter(&self) -> impl Iterator<Item = &UserData> {
        self.users.values()
    }

    /// Updates the name index and marks the player seen without duplicating entries.
    pub fn load_or_create(
        &mut self,
        uuid: PlayerId,
        username: &str,
        now_secs: u64,
    ) -> Result<&mut UserData> {
        let username = username.trim();
        if username.is_empty() {
            return Err(EssentialsError::InvalidArgument(
                "username must not be empty".to_string(),
            ));
        }
        let key = username.to_ascii_lowercase();
        let user = self
            .users
            .entry(uuid)
            .or_insert_with(|| UserData::new(uuid, username, now_secs));
        let previous = user.username.to_ascii_lowercase();
        if previous != key && self.names.get(&previous) == Some(&uuid) {
            self.names.remove(&previous);
        }
        user.username = username.to_string();
        user.last_seen_at = user.last_seen_at.max(now_secs);
        self.names.insert(key, uuid);
        Ok(user)
    }

    pub fn resolve_name(&self, username: &str) -> Option<PlayerId> {
        let key = username.trim().to_ascii_lowercase();
        if key.is_empty() {
            return None;
        }
        self.names.get(&key).copied()
    }

    pub fn find_by_name(&self, username: &str) -> Option<&UserData> {
        self.resolve_name(username)
            .and_then(|uuid| self.users.get(&uuid))
    }

    pub fn remove(&mut self, uuid: PlayerId) -> Option<UserData> {
        let removed = self.users.remove(&uuid)?;
        let key = removed.username.to_ascii_lowercase();
        if self.names.get(&key) == Some(&uuid) {
            self.names.remove(&key);
        }
        Some(removed)
    }

    pub fn save_to_path(&self, path: &Path) -> Result<()> {
        let stored = StoredUsers {
            version: USERDATA_SCHEMA_VERSION,
            users: self.users.values().map(StoredUser::from_user).collect(),
        };
        let text = toml::to_string_pretty(&stored).map_err(|error| {
            EssentialsError::Storage(format!("unable to serialize userdata: {error}"))
        })?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|error| {
                EssentialsError::Storage(format!(
                    "unable to create userdata directory {}: {error}",
                    parent.display()
                ))
            })?;
        }
        std::fs::write(path, text).map_err(|error| {
            EssentialsError::Storage(format!(
                "unable to write userdata {}: {error}",
                path.display()
            ))
        })
    }

    pub fn load_from_path(path: &Path) -> Result<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => {
                return Err(EssentialsError::Storage(format!(
                    "unable to read userdata {}: {error}",
                    path.display()
                )));
            }
        };
        let stored: StoredUsers = toml::from_str(&text).map_err(|error| {
            EssentialsError::Storage(format!("invalid userdata {}: {error}", path.display()))
        })?;
        if stored.version > USERDATA_SCHEMA_VERSION {
            return Err(EssentialsError::Storage(format!(
                "userdata schema version {} is newer than supported version {}",
                stored.version, USERDATA_SCHEMA_VERSION
            )));
        }
        let mut store = Self::default();
        for record in stored.users {
            let user = record.into_user()?;
            let uuid = user.uuid;
            let key = user.username.to_ascii_lowercase();
            if store.users.insert(uuid, user).is_some() {
                return Err(EssentialsError::Storage(
                    "duplicate player id in userdata".to_string(),
                ));
            }
            store.names.insert(key, uuid);
        }
        Ok(store)
    }
}

pub fn parse_player_id(raw: &str) -> Result<PlayerId> {
    let cleaned: String = raw.chars().filter(|ch| *ch != '-').collect();
    if cleaned.is_empty() || cleaned.len() > 32 || !cleaned.chars().all(|ch| ch.is_ascii_hexdigit())
    {
        return Err(EssentialsError::InvalidArgument(format!(
            "invalid player id: {raw}"
        )));
    }
    u128::from_str_radix(&cleaned, 16).map_err(|error| {
        EssentialsError::InvalidArgument(format!("invalid player id {raw}: {error}"))
    })
}

pub fn encode_player_id(uuid: PlayerId) -> String {
    format!("{uuid:032x}")
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredUsers {
    #[serde(default = "default_schema_version")]
    version: u32,
    #[serde(default)]
    users: Vec<StoredUser>,
}

fn default_schema_version() -> u32 {
    USERDATA_SCHEMA_VERSION
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredUser {
    uuid: String,
    username: String,
    #[serde(default)]
    homes: BTreeMap<String, Location>,
    #[serde(default)]
    money: String,
    #[serde(default)]
    muted: bool,
    #[serde(default)]
    mute_reason: Option<String>,
    #[serde(default)]
    jail: Option<StoredJail>,
    #[serde(default)]
    mail: Vec<StoredMail>,
    #[serde(default)]
    ignored: Vec<String>,
    #[serde(default)]
    nick: Option<String>,
    #[serde(default)]
    first_joined_at: u64,
    #[serde(default)]
    last_seen_at: u64,
}

impl StoredUser {
    fn from_user(user: &UserData) -> Self {
        Self {
            uuid: encode_player_id(user.uuid),
            username: user.username.clone(),
            homes: user.homes.clone(),
            money: user.money.to_string(),
            muted: user.muted,
            mute_reason: user.mute_reason.clone(),
            jail: user.jail.as_ref().map(|jail| StoredJail {
                jail: jail.jail.clone(),
                until_secs: jail.until_secs,
            }),
            mail: user
                .mail
                .iter()
                .map(|mail| StoredMail {
                    from: encode_player_id(mail.from),
                    from_name: mail.from_name.clone(),
                    sent_at_secs: mail.sent_at_secs,
                    body: mail.body.clone(),
                    read: mail.read,
                })
                .collect(),
            ignored: user
                .ignored
                .iter()
                .map(|id| encode_player_id(*id))
                .collect(),
            nick: user.nick.clone(),
            first_joined_at: user.first_joined_at,
            last_seen_at: user.last_seen_at,
        }
    }

    fn into_user(self) -> Result<UserData> {
        let username = self.username.trim();
        if username.is_empty() {
            return Err(EssentialsError::Storage(
                "userdata entry has empty username".to_string(),
            ));
        }
        let uuid = parse_player_id(&self.uuid)?;
        let money = if self.money.trim().is_empty() {
            0
        } else {
            self.money.trim().parse::<MoneyCents>().map_err(|error| {
                EssentialsError::Storage(format!(
                    "invalid money value for {}: {error}",
                    self.username
                ))
            })?
        };
        let ignored = self
            .ignored
            .iter()
            .map(|raw| parse_player_id(raw))
            .collect::<Result<BTreeSet<_>>>()?;
        let mail = self
            .mail
            .into_iter()
            .map(StoredMail::into_mail)
            .collect::<Result<Vec<_>>>()?;
        Ok(UserData {
            uuid,
            username: username.to_string(),
            homes: self.homes,
            money,
            muted: self.muted,
            mute_reason: self.mute_reason,
            jail: self.jail.map(|jail| JailState {
                jail: jail.jail,
                until_secs: jail.until_secs,
            }),
            mail,
            ignored,
            nick: self.nick,
            first_joined_at: self.first_joined_at,
            last_seen_at: self.last_seen_at,
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredJail {
    jail: String,
    #[serde(default)]
    until_secs: Option<u64>,
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredMail {
    from: String,
    #[serde(default)]
    from_name: String,
    #[serde(default)]
    sent_at_secs: u64,
    #[serde(default)]
    body: String,
    #[serde(default)]
    read: bool,
}

impl StoredMail {
    fn into_mail(self) -> Result<MailMessage> {
        Ok(MailMessage {
            from: parse_player_id(&self.from)?,
            from_name: self.from_name,
            sent_at_secs: self.sent_at_secs,
            body: self.body,
            read: self.read,
        })
    }
}
