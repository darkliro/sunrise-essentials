use serde::{Deserialize, Serialize};

use crate::{EssentialsError, MoneyCents, PlayerId, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SignKind {
    Buy,
    Sell,
    Free,
    Disposal,
    Heal,
    Balance,
    Warp,
    Kit,
    Time,
    Weather,
    Repair,
    Mail,
    Info,
}

impl SignKind {
    pub fn permission_suffix(self) -> &'static str {
        match self {
            Self::Buy => "buy",
            Self::Sell => "sell",
            Self::Free => "free",
            Self::Disposal => "disposal",
            Self::Heal => "heal",
            Self::Balance => "balance",
            Self::Warp => "warp",
            Self::Kit => "kit",
            Self::Time => "time",
            Self::Weather => "weather",
            Self::Repair => "repair",
            Self::Mail => "mail",
            Self::Info => "info",
        }
    }

    pub fn create_permission(self) -> String {
        format!("essentials.signs.create.{}", self.permission_suffix())
    }

    pub fn use_permission(self) -> String {
        format!("essentials.signs.use.{}", self.permission_suffix())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ParsedSign {
    Buy {
        quantity: u32,
        item: String,
        price: MoneyCents,
    },
    Sell {
        quantity: u32,
        item: String,
        price: MoneyCents,
    },
    Free {
        item: String,
    },
    Disposal,
    Heal {
        cost: MoneyCents,
    },
    Balance,
    Warp {
        name: String,
        cost: MoneyCents,
    },
    Kit {
        name: String,
        cost: MoneyCents,
    },
    Time {
        value: String,
        cost: MoneyCents,
    },
    Weather {
        value: String,
        cost: MoneyCents,
    },
    Repair {
        target: String,
        cost: MoneyCents,
    },
    Mail,
    Info {
        chapter: String,
        cost: MoneyCents,
    },
}

impl ParsedSign {
    pub fn kind(&self) -> SignKind {
        match self {
            Self::Buy { .. } => SignKind::Buy,
            Self::Sell { .. } => SignKind::Sell,
            Self::Free { .. } => SignKind::Free,
            Self::Disposal => SignKind::Disposal,
            Self::Heal { .. } => SignKind::Heal,
            Self::Balance => SignKind::Balance,
            Self::Warp { .. } => SignKind::Warp,
            Self::Kit { .. } => SignKind::Kit,
            Self::Time { .. } => SignKind::Time,
            Self::Weather { .. } => SignKind::Weather,
            Self::Repair { .. } => SignKind::Repair,
            Self::Mail => SignKind::Mail,
            Self::Info { .. } => SignKind::Info,
        }
    }

    pub fn cost(&self) -> MoneyCents {
        match self {
            Self::Buy { price, .. } => *price,
            Self::Heal { cost }
            | Self::Warp { cost, .. }
            | Self::Kit { cost, .. }
            | Self::Time { cost, .. }
            | Self::Weather { cost, .. }
            | Self::Repair { cost, .. }
            | Self::Info { cost, .. } => *cost,
            Self::Sell { .. } | Self::Free { .. } | Self::Disposal | Self::Balance | Self::Mail => {
                0
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignDispatch {
    pub player: PlayerId,
    pub sign: ParsedSign,
    pub charged: MoneyCents,
}

pub fn parse_sign(lines: &[&str; 4]) -> Result<ParsedSign> {
    let header = clean_line(lines[0]);
    if !header.starts_with('[') || !header.ends_with(']') {
        return Err(EssentialsError::InvalidArgument(
            "sign header must be enclosed in brackets".into(),
        ));
    }
    let tag = header[1..header.len() - 1].trim().to_ascii_lowercase();
    let l1 = clean_line(lines[1]);
    let l2 = clean_line(lines[2]);
    let l3 = clean_line(lines[3]);

    match tag.as_str() {
        "buy" => {
            let quantity = parse_positive_u32(&l1, "quantity")?;
            let item = require_non_empty(&l2, "item")?;
            let price = parse_price(&l3)?;
            Ok(ParsedSign::Buy {
                quantity,
                item,
                price,
            })
        }
        "sell" => {
            let quantity = parse_positive_u32(&l1, "quantity")?;
            let item = require_non_empty(&l2, "item")?;
            let price = parse_price(&l3)?;
            Ok(ParsedSign::Sell {
                quantity,
                item,
                price,
            })
        }
        "free" => Ok(ParsedSign::Free {
            item: require_non_empty(&l1, "item")?,
        }),
        "disposal" => Ok(ParsedSign::Disposal),
        "heal" => Ok(ParsedSign::Heal {
            cost: parse_optional_price(&l1)?,
        }),
        "balance" => Ok(ParsedSign::Balance),
        "warp" => Ok(ParsedSign::Warp {
            name: require_non_empty(&l1, "warp name")?,
            cost: parse_optional_price(&l3)?,
        }),
        "kit" => Ok(ParsedSign::Kit {
            name: require_non_empty(&l1, "kit name")?,
            cost: parse_optional_price(&l3)?,
        }),
        "time" => Ok(ParsedSign::Time {
            value: require_non_empty(&l1, "time value")?,
            cost: parse_optional_price(&l2)?,
        }),
        "weather" => Ok(ParsedSign::Weather {
            value: require_non_empty(&l1, "weather value")?,
            cost: parse_optional_price(&l2)?,
        }),
        "repair" => {
            let target = if l1.is_empty() {
                "hand".to_string()
            } else {
                l1.to_ascii_lowercase()
            };
            if target != "hand" && target != "all" {
                return Err(EssentialsError::InvalidArgument(format!(
                    "invalid repair target: {target}"
                )));
            }
            Ok(ParsedSign::Repair {
                target,
                cost: parse_optional_price(&l2)?,
            })
        }
        "mail" => Ok(ParsedSign::Mail),
        "info" => Ok(ParsedSign::Info {
            chapter: require_non_empty(&l1, "info chapter")?,
            cost: parse_optional_price(&l2)?,
        }),
        _ => Err(EssentialsError::InvalidArgument(format!(
            "unsupported sign type: [{tag}]"
        ))),
    }
}

pub fn validate_sign_creation(
    lines: &[&str; 4],
    has_permission: impl Fn(&str) -> bool,
) -> Result<ParsedSign> {
    let parsed = parse_sign(lines)?;
    let perm = parsed.kind().create_permission();
    if !has_permission(&perm) {
        return Err(EssentialsError::PermissionDenied(perm));
    }
    Ok(parsed)
}

pub fn dispatch_sign(
    lines: &[&str; 4],
    player: PlayerId,
    balance: MoneyCents,
    has_permission: impl Fn(&str) -> bool,
) -> Result<SignDispatch> {
    let sign = parse_sign(lines)?;
    let perm = sign.kind().use_permission();
    if !has_permission(&perm) {
        return Err(EssentialsError::PermissionDenied(perm));
    }
    let cost = sign.cost();
    if cost > 0 && balance < cost {
        return Err(EssentialsError::InsufficientFunds {
            required: cost,
            available: balance,
        });
    }
    Ok(SignDispatch {
        player,
        sign,
        charged: cost,
    })
}

pub fn parse_price(raw: &str) -> Result<MoneyCents> {
    let trimmed = raw.trim().trim_start_matches('$').trim();
    if trimmed.is_empty() {
        return Err(EssentialsError::InvalidArgument("missing price".into()));
    }
    if trimmed.starts_with('-') {
        return Err(EssentialsError::InvalidArgument(
            "price cannot be negative".into(),
        ));
    }
    let mut parts = trimmed.split('.');
    let whole_str = parts.next().unwrap_or("");
    let frac_str = parts.next();
    if parts.next().is_some() {
        return Err(EssentialsError::InvalidArgument(format!(
            "invalid price: {raw}"
        )));
    }
    let whole: i128 = whole_str
        .parse()
        .map_err(|_| EssentialsError::InvalidArgument(format!("invalid price: {raw}")))?;
    let cents: i128 = match frac_str {
        None => 0,
        Some(f) if f.len() == 1 => {
            let d: i128 = f
                .parse()
                .map_err(|_| EssentialsError::InvalidArgument(format!("invalid price: {raw}")))?;
            d * 10
        }
        Some(f) if f.len() == 2 => f
            .parse()
            .map_err(|_| EssentialsError::InvalidArgument(format!("invalid price: {raw}")))?,
        Some(_) => {
            return Err(EssentialsError::InvalidArgument(format!(
                "price supports at most 2 decimal places: {raw}"
            )));
        }
    };
    whole
        .checked_mul(100)
        .and_then(|v| v.checked_add(cents))
        .ok_or_else(|| EssentialsError::InvalidArgument(format!("price overflow: {raw}")))
}

fn parse_optional_price(raw: &str) -> Result<MoneyCents> {
    if raw.trim().is_empty() {
        Ok(0)
    } else {
        parse_price(raw)
    }
}

fn parse_positive_u32(raw: &str, field: &str) -> Result<u32> {
    let value: u32 = raw
        .trim()
        .parse()
        .map_err(|_| EssentialsError::InvalidArgument(format!("invalid {field}: {raw}")))?;
    if value == 0 {
        return Err(EssentialsError::InvalidArgument(format!(
            "{field} must be greater than zero"
        )));
    }
    Ok(value)
}

fn require_non_empty(raw: &str, field: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(EssentialsError::InvalidArgument(format!("missing {field}")));
    }
    Ok(trimmed.to_string())
}

fn clean_line(line: &str) -> String {
    crate::chat::strip_color_codes(line).trim().to_string()
}
