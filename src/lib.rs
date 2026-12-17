#![forbid(unsafe_code)]
//! `sunrise-essentials`: First-party, modular EssentialsX-compatible engine for Sunrise servers.
//!
//! Core shared types live here so Wave 1 slices can build cleanly against a frozen seam.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Unique player identifier (128-bit UUID).
pub type PlayerId = u128;

pub const fn to_sdk_player_id(id: PlayerId) -> sunrise_plugin_sdk::identity::PlayerId {
    sunrise_plugin_sdk::identity::PlayerId::new(id)
}

pub const fn from_sdk_player_id(id: sunrise_plugin_sdk::identity::PlayerId) -> PlayerId {
    id.as_u128()
}

/// Fixed-point currency amount in minor units (100 = 1.00).
pub type MoneyCents = i128;

/// World position with yaw/pitch orientation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Location {
    pub world: String,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
}

impl Location {
    pub fn new(world: impl Into<String>, x: f64, y: f64, z: f64) -> Self {
        Self {
            world: world.into(),
            x,
            y,
            z,
            yaw: 0.0,
            pitch: 0.0,
        }
    }
}

/// Core error type shared across `sunrise-essentials` subsystems.
#[derive(Debug, Error)]
pub enum EssentialsError {
    #[error("permission denied: {0}")]
    PermissionDenied(String),
    #[error("player not found: {0}")]
    PlayerNotFound(String),
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    #[error("insufficient funds: required {required}, available {available}")]
    InsufficientFunds {
        required: MoneyCents,
        available: MoneyCents,
    },
    #[error("cooldown active: {remaining_secs}s remaining")]
    CooldownActive { remaining_secs: u64 },
    #[error("storage error: {0}")]
    Storage(String),
}

pub type Result<T> = std::result::Result<T, EssentialsError>;

pub mod chat;
pub mod config;
pub mod economy;
pub mod homes;
pub mod kits;
pub mod messages;
pub mod moderation;
pub mod permissions;
pub mod sdk_bridge;
pub mod sdk_plugin;
pub mod signs;
pub mod spawn;
pub mod teleport;
pub mod userdata;
pub mod utility;
pub mod vault_bridge;
pub mod warps;

pub use sdk_bridge::{
    SdkComponent, SdkFeedbackEvent, SdkFeedbackSink, SdkRecordingFeedbackSink, SdkScheduler,
    SdkSchedulerOwner, SdkTaskHandle, SdkTaskId, SdkTaskSchedule, SdkTestScheduler, SdkTitle,
    from_sdk_component, schedule_delayed_action, send_action_bar_feedback, send_title_feedback,
    to_sdk_component,
};
pub use sdk_plugin::{EssentialsPlugin, EssentialsService};
pub use sunrise_plugin_sdk as sdk;
