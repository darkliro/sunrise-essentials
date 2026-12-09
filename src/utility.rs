//! Wave 3 utility and player commands: mail, ignore, gamemode, speed, time,
//! weather, repair, enchant, broadcast, motd/rules, portable workstations and
//! inventory inspection.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::permissions::PermissionResolver;
use crate::userdata::{MailMessage, UserStore};
use crate::{EssentialsError, PlayerId, Result};

pub const TICKS_PER_DAY: u64 = 24_000;
pub const DEFAULT_WALK_SPEED: f32 = 0.2;
pub const DEFAULT_FLY_SPEED: f32 = 0.1;
pub const MAX_ENCHANT_LEVEL: u16 = 255;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GameMode {
    Survival,
    Creative,
    Adventure,
    Spectator,
}

impl GameMode {
    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "survival" | "s" => Ok(Self::Survival),
            "creative" | "c" => Ok(Self::Creative),
            "adventure" | "a" => Ok(Self::Adventure),
            "spectator" | "spectate" | "sp" => Ok(Self::Spectator),
            other => Err(EssentialsError::InvalidArgument(format!(
                "unknown gamemode: {other}"
            ))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Survival => "survival",
            Self::Creative => "creative",
            Self::Adventure => "adventure",
            Self::Spectator => "spectator",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpeedKind {
    Walk,
    Fly,
}

impl SpeedKind {
    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "walk" | "walking" => Ok(Self::Walk),
            "fly" | "flying" => Ok(Self::Fly),
            other => Err(EssentialsError::InvalidArgument(format!(
                "unknown speed type: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SpeedSetting {
    pub walk: f32,
    pub fly: f32,
}

impl Default for SpeedSetting {
    fn default() -> Self {
        Self {
            walk: DEFAULT_WALK_SPEED,
            fly: DEFAULT_FLY_SPEED,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimeValue {
    Ticks(u64),
    Day,
    Noon,
    Night,
    Midnight,
}

impl TimeValue {
    pub fn parse(raw: &str) -> Result<Self> {
        let value = raw.trim().to_ascii_lowercase();
        match value.as_str() {
            "day" | "morning" => Ok(Self::Day),
            "noon" => Ok(Self::Noon),
            "night" => Ok(Self::Night),
            "midnight" => Ok(Self::Midnight),
            other => other.parse::<u64>().map(Self::Ticks).map_err(|_| {
                EssentialsError::InvalidArgument(format!("invalid time value: {raw}"))
            }),
        }
    }

    pub fn ticks(self) -> u64 {
        match self {
            Self::Ticks(ticks) => ticks,
            Self::Day => 1_000,
            Self::Noon => 6_000,
            Self::Night => 13_000,
            Self::Midnight => 18_000,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Weather {
    #[default]
    Clear,
    Rain,
    Thunder,
}

impl Weather {
    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "clear" | "sun" | "sunny" => Ok(Self::Clear),
            "rain" | "rainy" => Ok(Self::Rain),
            "thunder" | "storm" | "thunderstorm" => Ok(Self::Thunder),
            other => Err(EssentialsError::InvalidArgument(format!(
                "unknown weather: {other}"
            ))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Clear => "clear",
            Self::Rain => "rain",
            Self::Thunder => "thunder",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldState {
    pub time_ticks: u64,
    pub weather: Weather,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemStack {
    pub material: String,
    pub amount: u32,
    pub durability: Option<u32>,
    pub max_durability: Option<u32>,
    pub enchantments: BTreeMap<String, u16>,
}

impl ItemStack {
    pub fn new(material: impl Into<String>, amount: u32) -> Self {
        Self {
            material: material.into(),
            amount,
            durability: None,
            max_durability: None,
            enchantments: BTreeMap::new(),
        }
    }

    pub fn with_durability(
        material: impl Into<String>,
        amount: u32,
        durability: u32,
        max_durability: u32,
    ) -> Self {
        Self {
            material: material.into(),
            amount,
            durability: Some(durability),
            max_durability: Some(max_durability),
            enchantments: BTreeMap::new(),
        }
    }

    fn repair(&mut self) -> bool {
        match (self.durability, self.max_durability) {
            (Some(durability), Some(max)) if durability < max => {
                self.durability = Some(max);
                true
            }
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerInventory {
    pub slots: Vec<Option<ItemStack>>,
    pub armor: Vec<Option<ItemStack>>,
    pub enderchest: Vec<Option<ItemStack>>,
    pub held_slot: usize,
}

impl Default for PlayerInventory {
    fn default() -> Self {
        Self {
            slots: vec![None; 36],
            armor: vec![None; 4],
            enderchest: vec![None; 27],
            held_slot: 0,
        }
    }
}

impl PlayerInventory {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn select_slot(&mut self, slot: usize) -> Result<()> {
        if slot >= self.slots.len() {
            return Err(EssentialsError::InvalidArgument(format!(
                "hotbar slot out of range: {slot}"
            )));
        }
        self.held_slot = slot;
        Ok(())
    }

    pub fn held(&self) -> Option<&ItemStack> {
        self.slots.get(self.held_slot).and_then(Option::as_ref)
    }

    pub fn held_mut(&mut self) -> Option<&mut ItemStack> {
        self.slots.get_mut(self.held_slot).and_then(Option::as_mut)
    }

    pub fn set_held(&mut self, item: Option<ItemStack>) {
        if let Some(slot) = self.slots.get_mut(self.held_slot) {
            *slot = item;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepairScope {
    Hand,
    Armor,
    All,
}

impl RepairScope {
    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "hand" | "item" => Ok(Self::Hand),
            "armor" | "armour" => Ok(Self::Armor),
            "all" => Ok(Self::All),
            other => Err(EssentialsError::InvalidArgument(format!(
                "unknown repair scope: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InventoryKind {
    Inventory,
    EnderChest,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventoryView {
    pub kind: InventoryKind,
    pub owner: PlayerId,
    pub slots: Vec<Option<ItemStack>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Workstation {
    Workbench,
    Anvil,
}

impl Workstation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Workbench => "workbench",
            Self::Anvil => "anvil",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Broadcast {
    pub sender: PlayerId,
    pub message: String,
    pub sent_at_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MailAction<'a> {
    Send { to: &'a str, body: &'a str },
    Read,
    Clear,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MailOutcome {
    Sent(MailMessage),
    Read(Vec<MailMessage>),
    Cleared(usize),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UtilityService {
    motd: Vec<String>,
    rules: Vec<String>,
    broadcasts: Vec<Broadcast>,
    gamemodes: BTreeMap<PlayerId, GameMode>,
    speeds: BTreeMap<PlayerId, SpeedSetting>,
    worlds: BTreeMap<String, WorldState>,
    inventories: BTreeMap<PlayerId, PlayerInventory>,
}

impl Default for UtilityService {
    fn default() -> Self {
        Self {
            motd: vec!["Welcome to the server!".to_string()],
            rules: Vec::new(),
            broadcasts: Vec::new(),
            gamemodes: BTreeMap::new(),
            speeds: BTreeMap::new(),
            worlds: BTreeMap::new(),
            inventories: BTreeMap::new(),
        }
    }
}

impl UtilityService {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn motd(&self) -> &[String] {
        &self.motd
    }

    pub fn rules(&self) -> &[String] {
        &self.rules
    }

    pub fn broadcasts(&self) -> &[Broadcast] {
        &self.broadcasts
    }

    pub fn set_motd(&mut self, lines: Vec<String>, perms: &PermissionResolver) -> Result<()> {
        require(perms, "essentials.setmotd")?;
        self.motd = normalize_lines(lines, "motd")?;
        Ok(())
    }

    pub fn set_rules(&mut self, lines: Vec<String>, perms: &PermissionResolver) -> Result<()> {
        require(perms, "essentials.setrules")?;
        self.rules = normalize_lines(lines, "rules")?;
        Ok(())
    }

    pub fn broadcast(
        &mut self,
        actor: PlayerId,
        message: &str,
        now_secs: u64,
        perms: &PermissionResolver,
    ) -> Result<Broadcast> {
        require(perms, "essentials.broadcast")?;
        let message = message.trim();
        if message.is_empty() {
            return Err(EssentialsError::InvalidArgument(
                "broadcast message must not be empty".into(),
            ));
        }
        let record = Broadcast {
            sender: actor,
            message: message.to_string(),
            sent_at_secs: now_secs,
        };
        self.broadcasts.push(record.clone());
        Ok(record)
    }

    pub fn gamemode(
        &mut self,
        actor: PlayerId,
        target: PlayerId,
        mode: GameMode,
        perms: &PermissionResolver,
    ) -> Result<GameMode> {
        let node = if actor == target {
            "essentials.gamemode"
        } else {
            "essentials.gamemode.others"
        };
        require(perms, node)?;
        self.gamemodes.insert(target, mode);
        Ok(mode)
    }

    pub fn gamemode_of(&self, player: PlayerId) -> GameMode {
        self.gamemodes
            .get(&player)
            .copied()
            .unwrap_or(GameMode::Survival)
    }

    pub fn set_speed(
        &mut self,
        actor: PlayerId,
        target: PlayerId,
        kind: SpeedKind,
        value: f32,
        perms: &PermissionResolver,
    ) -> Result<SpeedSetting> {
        let node = if actor == target {
            "essentials.speed"
        } else {
            "essentials.speed.others"
        };
        require(perms, node)?;
        if !value.is_finite() || !(0.0..=1.0).contains(&value) {
            return Err(EssentialsError::InvalidArgument(format!(
                "speed must be between 0.0 and 1.0: {value}"
            )));
        }
        let entry = self.speeds.entry(target).or_default();
        match kind {
            SpeedKind::Walk => entry.walk = value,
            SpeedKind::Fly => entry.fly = value,
        }
        Ok(*entry)
    }

    pub fn speed_of(&self, player: PlayerId) -> SpeedSetting {
        self.speeds.get(&player).copied().unwrap_or_default()
    }

    pub fn set_time(
        &mut self,
        world: &str,
        value: TimeValue,
        perms: &PermissionResolver,
    ) -> Result<u64> {
        require(perms, "essentials.time.set")?;
        let key = normalize_world(world)?;
        let ticks = value.ticks() % TICKS_PER_DAY;
        self.worlds.entry(key).or_default().time_ticks = ticks;
        Ok(ticks)
    }

    pub fn add_time(&mut self, world: &str, ticks: u64, perms: &PermissionResolver) -> Result<u64> {
        require(perms, "essentials.time.set")?;
        let key = normalize_world(world)?;
        let state = self.worlds.entry(key).or_default();
        state.time_ticks = state.time_ticks.wrapping_add(ticks) % TICKS_PER_DAY;
        Ok(state.time_ticks)
    }

    pub fn world_time(&self, world: &str) -> u64 {
        self.worlds
            .get(&world.trim().to_ascii_lowercase())
            .map_or(0, |state| state.time_ticks)
    }

    pub fn set_weather(
        &mut self,
        world: &str,
        weather: Weather,
        perms: &PermissionResolver,
    ) -> Result<Weather> {
        require(perms, "essentials.weather")?;
        let key = normalize_world(world)?;
        self.worlds.entry(key).or_default().weather = weather;
        Ok(weather)
    }

    pub fn world_weather(&self, world: &str) -> Weather {
        self.worlds
            .get(&world.trim().to_ascii_lowercase())
            .map_or(Weather::Clear, |state| state.weather)
    }

    pub fn inventory(&self, player: PlayerId) -> Option<&PlayerInventory> {
        self.inventories.get(&player)
    }

    pub fn inventory_mut(&mut self, player: PlayerId) -> &mut PlayerInventory {
        self.inventories.entry(player).or_default()
    }

    pub fn repair(
        &mut self,
        actor: PlayerId,
        target: PlayerId,
        scope: RepairScope,
        perms: &PermissionResolver,
    ) -> Result<usize> {
        let node = if actor == target {
            "essentials.repair"
        } else {
            "essentials.repair.others"
        };
        require(perms, node)?;
        let inventory = self.inventories.entry(target).or_default();
        match scope {
            RepairScope::Hand => {
                let held = inventory.held_mut().ok_or_else(|| {
                    EssentialsError::InvalidArgument("no item in hand to repair".into())
                })?;
                if held.repair() {
                    Ok(1)
                } else {
                    Err(EssentialsError::InvalidArgument(
                        "held item does not need repair".into(),
                    ))
                }
            }
            RepairScope::Armor => {
                let mut repaired = 0;
                for item in inventory.armor.iter_mut().flatten() {
                    if item.repair() {
                        repaired += 1;
                    }
                }
                Ok(repaired)
            }
            RepairScope::All => {
                let mut repaired = 0;
                for item in inventory
                    .slots
                    .iter_mut()
                    .chain(inventory.armor.iter_mut())
                    .flatten()
                {
                    if item.repair() {
                        repaired += 1;
                    }
                }
                Ok(repaired)
            }
        }
    }

    pub fn enchant(
        &mut self,
        actor: PlayerId,
        target: PlayerId,
        enchantment: &str,
        level: u16,
        perms: &PermissionResolver,
    ) -> Result<u16> {
        let node = if actor == target {
            "essentials.enchant"
        } else {
            "essentials.enchant.others"
        };
        require(perms, node)?;
        if level == 0 || level > MAX_ENCHANT_LEVEL {
            return Err(EssentialsError::InvalidArgument(format!(
                "enchantment level must be between 1 and {MAX_ENCHANT_LEVEL}: {level}"
            )));
        }
        let key = normalize_enchantment(enchantment)?;
        let inventory = self.inventories.entry(target).or_default();
        let held = inventory
            .held_mut()
            .ok_or_else(|| EssentialsError::InvalidArgument("no item in hand".into()))?;
        held.enchantments.insert(key, level);
        Ok(level)
    }

    pub fn enderchest(
        &mut self,
        actor: PlayerId,
        target: PlayerId,
        perms: &PermissionResolver,
    ) -> Result<InventoryView> {
        let node = if actor == target {
            "essentials.enderchest"
        } else {
            "essentials.enderchest.others"
        };
        require(perms, node)?;
        let inventory = self.inventories.entry(target).or_default();
        Ok(InventoryView {
            kind: InventoryKind::EnderChest,
            owner: target,
            slots: inventory.enderchest.clone(),
        })
    }

    pub fn invsee(
        &mut self,
        target: PlayerId,
        perms: &PermissionResolver,
    ) -> Result<InventoryView> {
        require(perms, "essentials.invsee")?;
        let inventory = self.inventories.entry(target).or_default();
        Ok(InventoryView {
            kind: InventoryKind::Inventory,
            owner: target,
            slots: inventory.slots.clone(),
        })
    }

    pub fn open_workstation(
        &self,
        kind: Workstation,
        perms: &PermissionResolver,
    ) -> Result<Workstation> {
        let node = match kind {
            Workstation::Workbench => "essentials.workbench",
            Workstation::Anvil => "essentials.anvil",
        };
        require(perms, node)?;
        Ok(kind)
    }
}

pub fn send_mail(
    users: &mut UserStore,
    from: PlayerId,
    from_name: &str,
    to_name: &str,
    body: &str,
    now_secs: u64,
    max_mail: usize,
) -> Result<MailMessage> {
    let from_name = from_name.trim();
    if from_name.is_empty() {
        return Err(EssentialsError::InvalidArgument(
            "sender name must not be empty".into(),
        ));
    }
    let body = body.trim();
    if body.is_empty() {
        return Err(EssentialsError::InvalidArgument(
            "mail body must not be empty".into(),
        ));
    }
    if max_mail == 0 {
        return Err(EssentialsError::InvalidArgument(
            "mailbox capacity must be greater than zero".into(),
        ));
    }
    let to = users
        .resolve_name(to_name)
        .ok_or_else(|| EssentialsError::PlayerNotFound(to_name.trim().to_string()))?;
    if to == from {
        return Err(EssentialsError::InvalidArgument(
            "cannot send mail to yourself".into(),
        ));
    }
    let user = users
        .get_mut(to)
        .ok_or_else(|| EssentialsError::PlayerNotFound(to_name.trim().to_string()))?;
    if user.mail.len() >= max_mail {
        return Err(EssentialsError::InvalidArgument(format!(
            "{}'s mailbox is full",
            user.username
        )));
    }
    Ok(user.send_mail(from, from_name, body, now_secs).clone())
}

pub fn read_mail(users: &mut UserStore, player: PlayerId) -> Result<Vec<MailMessage>> {
    let user = users
        .get_mut(player)
        .ok_or_else(|| EssentialsError::PlayerNotFound(format!("{player:032x}")))?;
    for message in &mut user.mail {
        message.read = true;
    }
    Ok(user.mail.clone())
}

pub fn clear_mail(users: &mut UserStore, player: PlayerId) -> Result<usize> {
    let user = users
        .get_mut(player)
        .ok_or_else(|| EssentialsError::PlayerNotFound(format!("{player:032x}")))?;
    let cleared = user.mail.len();
    user.mail.clear();
    Ok(cleared)
}

pub fn mail(
    users: &mut UserStore,
    player: PlayerId,
    player_name: &str,
    action: MailAction<'_>,
    now_secs: u64,
    max_mail: usize,
) -> Result<MailOutcome> {
    match action {
        MailAction::Send { to, body } => {
            send_mail(users, player, player_name, to, body, now_secs, max_mail)
                .map(MailOutcome::Sent)
        }
        MailAction::Read => read_mail(users, player).map(MailOutcome::Read),
        MailAction::Clear => clear_mail(users, player).map(MailOutcome::Cleared),
    }
}

pub fn set_ignore(
    users: &mut UserStore,
    player: PlayerId,
    target_name: &str,
    ignored: bool,
) -> Result<bool> {
    let target = users
        .resolve_name(target_name)
        .ok_or_else(|| EssentialsError::PlayerNotFound(target_name.trim().to_string()))?;
    if target == player {
        return Err(EssentialsError::InvalidArgument(
            "cannot ignore yourself".into(),
        ));
    }
    let user = users
        .get_mut(player)
        .ok_or_else(|| EssentialsError::PlayerNotFound(format!("{player:032x}")))?;
    user.set_ignored(target, ignored);
    Ok(ignored)
}

pub fn ignore_list(users: &UserStore, player: PlayerId) -> Result<Vec<PlayerId>> {
    let user = users
        .get(player)
        .ok_or_else(|| EssentialsError::PlayerNotFound(format!("{player:032x}")))?;
    Ok(user.ignored.iter().copied().collect())
}

fn require(perms: &PermissionResolver, node: &str) -> Result<()> {
    if perms.has(node) {
        Ok(())
    } else {
        Err(EssentialsError::PermissionDenied(node.to_string()))
    }
}

fn normalize_world(world: &str) -> Result<String> {
    let key = world.trim().to_ascii_lowercase();
    if key.is_empty() {
        return Err(EssentialsError::InvalidArgument(
            "world must not be empty".into(),
        ));
    }
    Ok(key)
}

fn normalize_lines(lines: Vec<String>, label: &str) -> Result<Vec<String>> {
    let normalized: Vec<String> = lines
        .into_iter()
        .map(|line| line.trim().to_string())
        .collect();
    if normalized.iter().all(|line| line.trim().is_empty()) {
        return Err(EssentialsError::InvalidArgument(format!(
            "{label} must contain at least one non-empty line"
        )));
    }
    Ok(normalized)
}

fn normalize_enchantment(name: &str) -> Result<String> {
    let key = name.trim().to_ascii_lowercase();
    if key.is_empty()
        || !key
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | ':' | '.'))
    {
        return Err(EssentialsError::InvalidArgument(format!(
            "invalid enchantment: {name}"
        )));
    }
    Ok(key)
}
