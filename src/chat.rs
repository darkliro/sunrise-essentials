use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::{EssentialsError, PlayerId, Result};

pub const DEFAULT_MAX_NICK_LENGTH: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrivateMessage {
    pub from: PlayerId,
    pub to: PlayerId,
    pub body: String,
    pub sent_at_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfkStatus {
    pub since_secs: u64,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatService {
    max_nick_length: usize,
    nicknames: HashMap<PlayerId, String>,
    afk: HashMap<PlayerId, AfkStatus>,
    last_activity: HashMap<PlayerId, u64>,
    last_messaged_by: HashMap<PlayerId, PlayerId>,
    ignored: HashMap<PlayerId, HashSet<PlayerId>>,
    message_log: Vec<PrivateMessage>,
}

impl Default for ChatService {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_NICK_LENGTH)
    }
}

impl ChatService {
    pub fn new(max_nick_length: usize) -> Self {
        Self {
            max_nick_length: max_nick_length.max(1),
            nicknames: HashMap::new(),
            afk: HashMap::new(),
            last_activity: HashMap::new(),
            last_messaged_by: HashMap::new(),
            ignored: HashMap::new(),
            message_log: Vec::new(),
        }
    }

    pub fn set_nick(&mut self, player: PlayerId, nick: &str) -> Result<String> {
        let trimmed = nick.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("off") {
            self.nicknames.remove(&player);
            return Ok(String::new());
        }
        let plain = strip_color_codes(trimmed);
        if plain.is_empty() {
            return Err(EssentialsError::InvalidArgument(
                "nickname must contain visible characters".into(),
            ));
        }
        if plain.chars().count() > self.max_nick_length {
            return Err(EssentialsError::InvalidArgument(format!(
                "nickname exceeds max length of {}",
                self.max_nick_length
            )));
        }
        let formatted = translate_color_codes(trimmed);
        self.nicknames.insert(player, formatted.clone());
        Ok(formatted)
    }

    pub fn clear_nick(&mut self, player: PlayerId) -> bool {
        self.nicknames.remove(&player).is_some()
    }

    pub fn nick(&self, player: PlayerId) -> Option<&str> {
        self.nicknames.get(&player).map(String::as_str)
    }

    pub fn display_name<'a>(&'a self, player: PlayerId, fallback_username: &'a str) -> &'a str {
        self.nick(player).unwrap_or(fallback_username)
    }

    pub fn find_by_nick(&self, query: &str) -> Vec<PlayerId> {
        let needle = strip_color_codes(query).to_ascii_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
        self.nicknames
            .iter()
            .filter(|(_, nick)| {
                strip_color_codes(nick)
                    .to_ascii_lowercase()
                    .contains(&needle)
            })
            .map(|(id, _)| *id)
            .collect()
    }

    pub fn set_ignore(&mut self, player: PlayerId, target: PlayerId, ignore: bool) {
        let set = self.ignored.entry(player).or_default();
        if ignore {
            set.insert(target);
        } else {
            set.remove(&target);
        }
    }

    pub fn is_ignoring(&self, player: PlayerId, target: PlayerId) -> bool {
        self.ignored
            .get(&player)
            .is_some_and(|set| set.contains(&target))
    }

    pub fn send_msg(
        &mut self,
        from: PlayerId,
        to: PlayerId,
        body: &str,
        now_secs: u64,
    ) -> Result<PrivateMessage> {
        if from == to {
            return Err(EssentialsError::InvalidArgument(
                "cannot message yourself".into(),
            ));
        }
        let trimmed = body.trim();
        if trimmed.is_empty() {
            return Err(EssentialsError::InvalidArgument(
                "message cannot be empty".into(),
            ));
        }
        if self.is_ignoring(to, from) {
            return Err(EssentialsError::PermissionDenied(
                "recipient is ignoring you".into(),
            ));
        }
        let msg = PrivateMessage {
            from,
            to,
            body: trimmed.to_string(),
            sent_at_secs: now_secs,
        };
        self.last_messaged_by.insert(to, from);
        self.last_messaged_by.insert(from, to);
        self.record_activity(from, now_secs);
        self.message_log.push(msg.clone());
        Ok(msg)
    }

    pub fn reply(&mut self, from: PlayerId, body: &str, now_secs: u64) -> Result<PrivateMessage> {
        let Some(&target) = self.last_messaged_by.get(&from) else {
            return Err(EssentialsError::PlayerNotFound(
                "no recent conversation to reply to".into(),
            ));
        };
        self.send_msg(from, target, body, now_secs)
    }

    pub fn message_log(&self) -> &[PrivateMessage] {
        &self.message_log
    }

    pub fn set_afk(&mut self, player: PlayerId, reason: Option<&str>, now_secs: u64) -> AfkStatus {
        let cleaned = reason
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let status = AfkStatus {
            since_secs: now_secs,
            reason: cleaned,
        };
        self.afk.insert(player, status.clone());
        status
    }

    pub fn clear_afk(&mut self, player: PlayerId) -> bool {
        self.afk.remove(&player).is_some()
    }

    pub fn toggle_afk(
        &mut self,
        player: PlayerId,
        reason: Option<&str>,
        now_secs: u64,
    ) -> Option<AfkStatus> {
        if self.afk.remove(&player).is_some() {
            None
        } else {
            Some(self.set_afk(player, reason, now_secs))
        }
    }

    pub fn afk_status(&self, player: PlayerId) -> Option<&AfkStatus> {
        self.afk.get(&player)
    }

    pub fn is_afk(&self, player: PlayerId) -> bool {
        self.afk.contains_key(&player)
    }

    pub fn record_activity(&mut self, player: PlayerId, now_secs: u64) -> bool {
        self.last_activity.insert(player, now_secs);
        self.afk.remove(&player).is_some()
    }

    pub fn check_auto_afk(&mut self, player: PlayerId, now_secs: u64, timeout_secs: u64) -> bool {
        if timeout_secs == 0 || self.is_afk(player) {
            return false;
        }
        let Some(&last) = self.last_activity.get(&player) else {
            return false;
        };
        if now_secs.saturating_sub(last) >= timeout_secs {
            self.set_afk(player, None, now_secs);
            return true;
        }
        false
    }
}

pub fn translate_color_codes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '&' && i + 1 < chars.len() {
            let next = chars[i + 1];
            if is_legacy_color_code(next) {
                out.push('§');
                out.push(next.to_ascii_lowercase());
                i += 2;
                continue;
            }
            if next == '#'
                && i + 7 < chars.len()
                && chars[i + 2..i + 8].iter().all(|c| c.is_ascii_hexdigit())
            {
                out.push('§');
                out.push('x');
                for &hex in &chars[i + 2..i + 8] {
                    out.push('§');
                    out.push(hex.to_ascii_lowercase());
                }
                i += 8;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

pub fn strip_color_codes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if (ch == '&' || ch == '§') && i + 1 < chars.len() {
            let next = chars[i + 1];
            if is_legacy_color_code(next) || next.eq_ignore_ascii_case(&'x') {
                i += 2;
                continue;
            }
            if ch == '&'
                && next == '#'
                && i + 7 < chars.len()
                && chars[i + 2..i + 8].iter().all(|c| c.is_ascii_hexdigit())
            {
                i += 8;
                continue;
            }
        }
        out.push(ch);
        i += 1;
    }
    out
}

pub fn format_chat_message(
    template: &str,
    prefix: &str,
    display_name: &str,
    suffix: &str,
    message: &str,
) -> String {
    let rendered = template
        .replace("{PREFIX}", prefix)
        .replace("{DISPLAYNAME}", display_name)
        .replace("{SUFFIX}", suffix)
        .replace("{MESSAGE}", message);
    translate_color_codes(&rendered)
}

fn is_legacy_color_code(c: char) -> bool {
    matches!(
        c.to_ascii_lowercase(),
        '0'..='9' | 'a'..='f' | 'k'..='o' | 'r'
    )
}
