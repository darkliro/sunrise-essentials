//! Localized message catalog with positional placeholders and color formatting.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::chat::{strip_color_codes, translate_color_codes};
use crate::{EssentialsError, Result};

pub const COLOR_ESCAPE: char = '\u{00a7}';

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MessageCatalog {
    pub color_codes: bool,
    messages: BTreeMap<String, String>,
}

impl Default for MessageCatalog {
    fn default() -> Self {
        Self::defaults()
    }
}

impl MessageCatalog {
    pub fn defaults() -> Self {
        let mut catalog = Self {
            color_codes: true,
            messages: BTreeMap::new(),
        };
        catalog.insert("no-permission", "&cYou do not have permission to do that.");
        catalog.insert("player-not-found", "&cPlayer &f{0}&c was not found.");
        catalog.insert("invalid-argument", "&cInvalid argument: &f{0}");
        catalog.insert("balance", "&6Balance: &f{0}");
        catalog.insert("pay-sent", "&aYou paid &f{0} &a{1}.");
        catalog.insert("pay-received", "&aYou received &f{0} &afrom &f{1}.");
        catalog.insert("home-set", "&aHome &f{0}&a set.");
        catalog.insert("home-missing", "&cHome &f{0}&c does not exist.");
        catalog.insert("warp-missing", "&cWarp &f{0}&c does not exist.");
        catalog.insert("reloaded", "&aConfiguration reloaded.");
        catalog
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.messages.get(key).map(String::as_str)
    }

    pub fn insert(&mut self, key: &str, template: &str) -> Option<String> {
        self.messages.insert(key.to_string(), template.to_string())
    }

    pub fn remove(&mut self, key: &str) -> Option<String> {
        self.messages.remove(key)
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.messages.keys().map(String::as_str)
    }

    pub fn render(&self, key: &str, args: &[&str]) -> Result<String> {
        let template = self.get(key).ok_or_else(|| {
            EssentialsError::InvalidArgument(format!("unknown message key: {key}"))
        })?;
        self.render_template(template, args)
    }

    pub fn render_plain(&self, key: &str, args: &[&str]) -> Result<String> {
        self.render(key, args).map(|text| strip_color_codes(&text))
    }

    pub fn render_template(&self, template: &str, args: &[&str]) -> Result<String> {
        let interpolated = interpolate(template, args)?;
        if self.color_codes {
            Ok(translate_color_codes(&interpolated))
        } else {
            Ok(interpolated)
        }
    }

    pub fn from_toml(text: &str) -> Result<Self> {
        toml::from_str(text).map_err(|error| {
            EssentialsError::InvalidArgument(format!("invalid message catalog: {error}"))
        })
    }

    pub fn to_toml(&self) -> Result<String> {
        toml::to_string_pretty(self).map_err(|error| {
            EssentialsError::Storage(format!("unable to serialize message catalog: {error}"))
        })
    }
}

/// Replaces `{0}`, `{1}`, ... positionally; `{{` and `}}` are literal braces.
pub fn interpolate(template: &str, args: &[&str]) -> Result<String> {
    let chars: Vec<char> = template.chars().collect();
    let mut out = String::with_capacity(template.len());
    let mut index = 0;
    while index < chars.len() {
        match chars[index] {
            '{' if chars.get(index + 1) == Some(&'{') => {
                out.push('{');
                index += 2;
            }
            '}' if chars.get(index + 1) == Some(&'}') => {
                out.push('}');
                index += 2;
            }
            '{' => {
                let closing = chars[index + 1..].iter().position(|&ch| ch == '}');
                let Some(offset) = closing else {
                    out.push('{');
                    index += 1;
                    continue;
                };
                let end = index + 1 + offset;
                let token: String = chars[index + 1..end].iter().collect();
                if token.is_empty() || !token.chars().all(|ch| ch.is_ascii_digit()) {
                    out.push('{');
                    index += 1;
                    continue;
                }
                let placeholder = token.parse::<usize>().map_err(|_| {
                    EssentialsError::InvalidArgument(format!(
                        "placeholder index out of range: {{{token}}}"
                    ))
                })?;
                let value = args.get(placeholder).ok_or_else(|| {
                    EssentialsError::InvalidArgument(format!(
                        "missing argument for placeholder {{{placeholder}}}"
                    ))
                })?;
                out.push_str(value);
                index = end + 1;
            }
            ch => {
                out.push(ch);
                index += 1;
            }
        }
    }
    Ok(out)
}
