//! `sunrise-plugin-sdk` plugin surface for the Essentials engine.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

use serde::Serialize;
use serde::de::DeserializeOwned;
use sunrise_plugin_sdk::actor::MessageSink;
use sunrise_plugin_sdk::brigadier::ArgumentType;
use sunrise_plugin_sdk::command::{ArgSpec, CommandContext, CommandHandler, CommandSpec};
use sunrise_plugin_sdk::component::Component;
use sunrise_plugin_sdk::effect::{EffectHost, EffectOwner};
use sunrise_plugin_sdk::environment::WeatherState;
use sunrise_plugin_sdk::error::SdkResult;
use sunrise_plugin_sdk::event::EventPriority;
use sunrise_plugin_sdk::feedback::{Particle, Sound, SoundCategory};
use sunrise_plugin_sdk::folia::FoliaTaskId;
use sunrise_plugin_sdk::events::player::{PlayerJoinEvent, PlayerQuitEvent};
use sunrise_plugin_sdk::identity::{PlayerId as SdkPlayerId, WorldId};
use sunrise_plugin_sdk::inventory::{Inventory as SdkInventory, InventoryKind as SdkInventoryKind};
use sunrise_plugin_sdk::item::{ItemStack as SdkItemStack, MAX_STACK_SIZE, MaterialId};
use sunrise_plugin_sdk::lifecycle::PluginLogger;
use sunrise_plugin_sdk::pdc::NamespacedKey;
use sunrise_plugin_sdk::manager::{Plugin, PluginContext};
use sunrise_plugin_sdk::plugin::{ApiVersion, CommandResult, PluginMeta};
use sunrise_plugin_sdk::server::ServerContext;
use sunrise_plugin_sdk::spatial::Location as SdkLocation;
use sunrise_plugin_sdk::world_services::GameMode as SdkGameMode;
use sunrise_vault::{Economy as VaultEconomy, ServicePriority, VaultRegistry};

use crate::chat::ChatService;
use crate::config::EssentialsConfig;
use crate::economy::{EcoAction, EconomyLedger};
use crate::homes::HomeStore;
use crate::kits::{KitDefinition, KitDelay, KitItem, KitsService};
use crate::moderation::ModerationService;
use crate::permissions::PermissionResolver;
use crate::spawn::SpawnStore;
use crate::teleport::{
    PassthroughSafeResolver, SafeLocationResolver, TeleportEngine, TeleportOptions,
    TeleportOutcome, TpaDispatch, TpaKind,
};
use crate::utility::{GameMode, RepairScope, SpeedKind, TimeValue, UtilityService, Weather};
use crate::vault_bridge::VaultEconomyBridge;
use crate::warps::WarpStore;
use crate::{
    EssentialsError, Location, MoneyCents, PlayerId, Result, from_sdk_player_id, to_sdk_player_id,
};

pub const PLUGIN_NAME: &str = "sunrise-essentials";
pub const VAULT_SOFT_DEPENDENCY: &str = "sunrise-vault";

const PERMISSION_HEAL_OTHERS: &str = "essentials.heal.others";
const PERMISSION_FEED_OTHERS: &str = "essentials.feed.others";
const PERMISSION_BALANCE_OTHERS: &str = "essentials.balance.others";

const CONFIG_FILE: &str = "config.json";
const ECONOMY_FILE: &str = "economy.json";
const HOMES_FILE: &str = "homes.json";
const WARPS_FILE: &str = "warps.json";
const SPAWNS_FILE: &str = "spawns.json";
const MODERATION_FILE: &str = "moderation.json";
const KITS_FILE: &str = "kits.json";
pub const AUTOSAVE_INTERVAL_TICKS: u64 = 6_000;

#[derive(Debug, Default)]
struct EssentialsState {
    config: EssentialsConfig,
    homes: HomeStore,
    warps: WarpStore,
    spawns: SpawnStore,
    moderation: ModerationService,
    chat: ChatService,
    utility: UtilityService,
    teleport: TeleportEngine,
    kits: KitsService,
    online: BTreeSet<PlayerId>,
    joins: u64,
    quits: u64,
    data_dir: Option<PathBuf>,
    effect_owner: Option<EffectOwner>,
    autosave_task: Option<FoliaTaskId>,
    dirty: bool,
}

/// Shared Essentials core state exposed to other plugins through the service registry.
#[derive(Clone, Debug, Default)]
pub struct EssentialsService {
    state: Arc<Mutex<EssentialsState>>,
    economy: Arc<RwLock<EconomyLedger>>,
}

impl EssentialsService {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, EssentialsState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn read_economy(&self) -> RwLockReadGuard<'_, EconomyLedger> {
        self.economy
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn write_economy(&self) -> RwLockWriteGuard<'_, EconomyLedger> {
        self.economy
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn economy_ledger(&self) -> Arc<RwLock<EconomyLedger>> {
        Arc::clone(&self.economy)
    }

    pub fn balance(&self, player: PlayerId) -> MoneyCents {
        self.read_economy().balance(player)
    }

    pub fn deposit(&self, player: PlayerId, amount: MoneyCents) -> Result<MoneyCents> {
        self.write_economy().deposit(player, amount)
    }

    pub fn withdraw(&self, player: PlayerId, amount: MoneyCents) -> Result<MoneyCents> {
        self.write_economy().withdraw(player, amount)
    }

    pub fn home_count(&self, player: PlayerId) -> usize {
        self.lock().homes.home_count(player)
    }

    pub fn warp_names(&self) -> Vec<String> {
        self.lock().warps.list_warps()
    }

    pub fn kit_names(&self) -> Vec<String> {
        self.lock().kits.list_kits()
    }

    pub fn create_kit(
        &self,
        name: &str,
        delay: KitDelay,
        items: Vec<KitItem>,
    ) -> Result<KitDefinition> {
        let kit = self.lock().kits.create_kit(name, delay, items)?;
        self.mark_dirty();
        Ok(kit)
    }

    pub fn delete_kit(&self, name: &str) -> Result<KitDefinition> {
        let kit = self.lock().kits.delete_kit(name)?;
        self.mark_dirty();
        Ok(kit)
    }

    fn mark_dirty(&self) {
        self.lock().dirty = true;
    }

    fn load_persisted(&self, dir: &Path, logger: &dyn PluginLogger) -> Result<()> {
        std::fs::create_dir_all(dir).map_err(|error| {
            EssentialsError::Storage(format!(
                "unable to create data directory {}: {error}",
                dir.display()
            ))
        })?;
        let mut loaded_economy = None;
        load_into::<EconomyLedger>(dir, ECONOMY_FILE, logger, |economy| {
            loaded_economy = Some(economy);
        });
        let mut state = self.lock();
        state.data_dir = Some(dir.to_path_buf());
        load_into::<EssentialsConfig>(dir, CONFIG_FILE, logger, |config| {
            state.config = config;
        });
        load_into::<HomeStore>(dir, HOMES_FILE, logger, |homes| {
            state.homes = homes;
        });
        load_into::<WarpStore>(dir, WARPS_FILE, logger, |warps| {
            state.warps = warps;
        });
        load_into::<SpawnStore>(dir, SPAWNS_FILE, logger, |spawns| {
            state.spawns = spawns;
        });
        load_into::<ModerationService>(dir, MODERATION_FILE, logger, |moderation| {
            state.moderation = moderation;
        });
        load_into::<KitsService>(dir, KITS_FILE, logger, |kits| {
            state.kits = kits;
        });
        state.dirty = false;
        drop(state);
        if let Some(economy) = loaded_economy {
            *self.write_economy() = economy;
        }
        Ok(())
    }

    fn save(&self) -> Result<()> {
        let mut state = self.lock();
        let Some(dir) = state.data_dir.clone() else {
            return Ok(());
        };
        write_state(&dir, CONFIG_FILE, &state.config)?;
        write_state(&dir, ECONOMY_FILE, &*self.read_economy())?;
        write_state(&dir, HOMES_FILE, &state.homes)?;
        write_state(&dir, WARPS_FILE, &state.warps)?;
        write_state(&dir, SPAWNS_FILE, &state.spawns)?;
        write_state(&dir, MODERATION_FILE, &state.moderation)?;
        write_state(&dir, KITS_FILE, &state.kits)?;
        state.dirty = false;
        Ok(())
    }

    fn save_if_dirty(&self) -> Result<()> {
        if !self.lock().dirty {
            return Ok(());
        }
        self.save()
    }

    pub fn join_count(&self) -> u64 {
        self.lock().joins
    }

    pub fn quit_count(&self) -> u64 {
        self.lock().quits
    }

    pub fn online_count(&self) -> usize {
        self.lock().online.len()
    }

    fn on_join(&self, player: SdkPlayerId) {
        let mut state = self.lock();
        let player = from_sdk_player_id(player);
        state.online.insert(player);
        state.joins = state.joins.saturating_add(1);
        state.dirty = true;
        self.write_economy().create_account(player);
    }

    fn on_quit(&self, player: SdkPlayerId) {
        let mut state = self.lock();
        state.online.remove(&from_sdk_player_id(player));
        state.quits = state.quits.saturating_add(1);
    }
}

/// First-party Essentials plugin descriptor; owns its state and registers the core services.
pub struct EssentialsPlugin {
    meta: PluginMeta,
    service: EssentialsService,
}

impl Default for EssentialsPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl EssentialsPlugin {
    pub fn new() -> Self {
        let mut meta = PluginMeta::new(PLUGIN_NAME, env!("CARGO_PKG_VERSION"))
            .with_api_version(ApiVersion::new(8, 0));
        meta.soft_depends.push(VAULT_SOFT_DEPENDENCY.to_owned());
        Self {
            meta,
            service: EssentialsService::new(),
        }
    }

    pub fn service(&self) -> EssentialsService {
        self.service.clone()
    }
}

impl Plugin for EssentialsPlugin {
    fn meta(&self) -> &PluginMeta {
        &self.meta
    }

    fn on_enable(&mut self, ctx: &mut PluginContext<'_>) -> SdkResult<()> {
        let data_dir = ctx.data_dir();
        self.service
            .load_persisted(&data_dir, ctx.logger())
            .map_err(|error| sunrise_plugin_sdk::error::SdkError::PluginError(error.to_string()))?;
        ctx.register_service(Arc::new(self.service.clone()))?;

        let effect_owner = if ctx.server().effect_host().is_some() {
            Some(ctx.effect_owner())
        } else {
            None
        };
        self.service.lock().effect_owner = effect_owner;

        if let Some(registry) = ctx.server().services().get::<VaultRegistry>() {
            let bridge: Arc<dyn VaultEconomy> =
                Arc::new(VaultEconomyBridge::new(self.service.economy_ledger()));
            registry.register_economy(PLUGIN_NAME, ServicePriority::Normal, bridge);
        }

        let join_service = self.service.clone();
        ctx.subscribe::<PlayerJoinEvent>(EventPriority::Normal, move |event, _server| {
            join_service.on_join(event.player);
        });

        let quit_service = self.service.clone();
        ctx.subscribe::<PlayerQuitEvent>(EventPriority::Normal, move |event, server| {
            quit_service.on_quit(event.player);
            if let Err(error) = quit_service.save() {
                server.logger().warn(PLUGIN_NAME, &error.to_string());
            }
        });

        let autosave_service = self.service.clone();
        let owner = ctx.folia_owner();
        let task = ctx
            .server()
            .global_scheduler_mut()
            .run_at_fixed_rate(
                &owner,
                AUTOSAVE_INTERVAL_TICKS,
                AUTOSAVE_INTERVAL_TICKS,
                Box::new(move |server, _handle| {
                    if let Err(error) = autosave_service.save_if_dirty() {
                        server.logger().warn(PLUGIN_NAME, &error.to_string());
                    }
                }),
            )?;
        self.service.lock().autosave_task = Some(task);

        register_core_commands(ctx)
    }

    fn on_disable(&mut self, ctx: &mut PluginContext<'_>) -> SdkResult<()> {
        let owner = ctx.folia_owner();
        if let Some(task) = self.service.lock().autosave_task.take()
            && let Err(error) = ctx.server().global_scheduler_mut().cancel(&owner, task)
        {
            ctx.logger().warn(PLUGIN_NAME, &error.to_string());
        }
        if let Some(registry) = ctx.server().services().get::<VaultRegistry>() {
            registry.unregister_economy(PLUGIN_NAME);
        }
        if let Err(error) = self.service.save() {
            ctx.logger().warn(PLUGIN_NAME, &error.to_string());
        }
        let mut state = self.service.lock();
        state.effect_owner = None;
        state.online.clear();
        Ok(())
    }
}

fn register_core_commands(ctx: &mut PluginContext<'_>) -> SdkResult<()> {
    let heal = CommandSpec::new("heal")
        .permission("essentials.heal")
        .description("Restore your health and hunger")
        .usage("/heal [player]")
        .arg(ArgSpec::optional("player"));
    let feed = CommandSpec::new("feed")
        .permission("essentials.feed")
        .description("Restore your hunger")
        .usage("/feed [player]")
        .arg(ArgSpec::optional("player"));
    let home = CommandSpec::new("home")
        .alias("h")
        .permission("essentials.home")
        .description("Teleport to one of your homes")
        .usage("/home [name]")
        .arg(ArgSpec::optional("name"));
    let sethome = CommandSpec::new("sethome")
        .permission("essentials.sethome")
        .description("Set a home at your current position")
        .usage("/sethome [name]")
        .arg(ArgSpec::optional("name"));
    let delhome = CommandSpec::new("delhome")
        .permission("essentials.delhome")
        .description("Delete one of your homes")
        .usage("/delhome [name]")
        .arg(ArgSpec::optional("name"));
    let spawn = CommandSpec::new("spawn")
        .permission("essentials.spawn")
        .description("Teleport to the server spawn")
        .usage("/spawn [group]")
        .arg(ArgSpec::optional("group"));
    let setspawn = CommandSpec::new("setspawn")
        .permission("essentials.setspawn")
        .description("Set the server spawn at your current position")
        .usage("/setspawn [group]")
        .arg(ArgSpec::optional("group"));
    let warp = CommandSpec::new("warp")
        .permission("essentials.warp")
        .description("Teleport to a warp")
        .usage("/warp <name>")
        .arg(ArgSpec::required("name"));
    let setwarp = CommandSpec::new("setwarp")
        .permission("essentials.setwarp")
        .description("Create a warp at your current position")
        .usage("/setwarp <name>")
        .arg(ArgSpec::required("name"));
    let delwarp = CommandSpec::new("delwarp")
        .permission("essentials.delwarp")
        .description("Delete a warp")
        .usage("/delwarp <name>")
        .arg(ArgSpec::required("name"));
    let balance = CommandSpec::new("balance")
        .alias("bal")
        .permission("essentials.balance")
        .description("Show an account balance")
        .usage("/balance [player]")
        .arg(ArgSpec::optional("player"));
    let pay = CommandSpec::new("pay")
        .permission("essentials.pay")
        .description("Send money to another player")
        .usage("/pay <player> <amount>")
        .arg(ArgSpec::required("player"))
        .arg(ArgSpec::required("amount"));

    let commands: Vec<(CommandSpec, CommandHandler)> = vec![
        (heal, Box::new(handle_heal)),
        (feed, Box::new(handle_feed)),
        (home, Box::new(handle_home)),
        (sethome, Box::new(handle_sethome)),
        (delhome, Box::new(handle_delhome)),
        (spawn, Box::new(handle_spawn)),
        (setspawn, Box::new(handle_setspawn)),
        (warp, Box::new(handle_warp)),
        (setwarp, Box::new(handle_setwarp)),
        (delwarp, Box::new(handle_delwarp)),
        (balance, Box::new(handle_balance)),
        (pay, Box::new(handle_pay)),
    ];

    for (spec, handler) in commands {
        ctx.register_command(spec, handler)?;
    }

    register_teleport_commands(ctx)?;
    register_moderation_commands(ctx)?;
    register_utility_commands(ctx)?;
    register_chat_commands(ctx)?;
    register_kit_commands(ctx)?;
    register_economy_commands(ctx)?;
    Ok(())
}

fn register_teleport_commands(ctx: &mut PluginContext<'_>) -> SdkResult<()> {
    let commands: Vec<(CommandSpec, CommandHandler)> = vec![
        (
            CommandSpec::new("back")
                .permission("essentials.back")
                .description("Teleport to your previous location")
                .usage("/back"),
            Box::new(handle_back),
        ),
        (
            CommandSpec::new("tp")
                .permission("essentials.tp")
                .description("Teleport a player to another player")
                .usage("/tp <player> [target]")
                .arg(ArgSpec::required("player"))
                .arg(ArgSpec::optional("target")),
            Box::new(handle_tp),
        ),
        (
            CommandSpec::new("tphere")
                .permission("essentials.tphere")
                .description("Teleport a player to you")
                .usage("/tphere <player>")
                .arg(ArgSpec::required("player")),
            Box::new(handle_tphere),
        ),
        (
            CommandSpec::new("tpall")
                .permission("essentials.tpall")
                .description("Teleport every online player to you")
                .usage("/tpall"),
            Box::new(handle_tpall),
        ),
        (
            CommandSpec::new("tpa")
                .permission("essentials.tpa")
                .description("Request to teleport to a player")
                .usage("/tpa <player>")
                .arg(ArgSpec::required("player")),
            Box::new(handle_tpa),
        ),
        (
            CommandSpec::new("tpahere")
                .permission("essentials.tpahere")
                .description("Request a player to teleport to you")
                .usage("/tpahere <player>")
                .arg(ArgSpec::required("player")),
            Box::new(handle_tpahere),
        ),
        (
            CommandSpec::new("tpaccept")
                .permission("essentials.tpaccept")
                .description("Accept a pending teleport request")
                .usage("/tpaccept [player]")
                .arg(ArgSpec::optional("player")),
            Box::new(handle_tpaccept),
        ),
        (
            CommandSpec::new("tpdeny")
                .permission("essentials.tpdeny")
                .description("Deny a pending teleport request")
                .usage("/tpdeny [player]")
                .arg(ArgSpec::optional("player")),
            Box::new(handle_tpdeny),
        ),
        (
            CommandSpec::new("tpacancel")
                .permission("essentials.tpacancel")
                .description("Cancel your pending teleport requests")
                .usage("/tpacancel [player]")
                .arg(ArgSpec::optional("player")),
            Box::new(handle_tpacancel),
        ),
        (
            CommandSpec::new("tpauto")
                .permission("essentials.tpauto")
                .description("Toggle automatic teleport request acceptance")
                .usage("/tpauto"),
            Box::new(handle_tpauto),
        ),
        (
            CommandSpec::new("tptoggle")
                .permission("essentials.tptoggle")
                .description("Toggle whether players may teleport to you")
                .usage("/tptoggle"),
            Box::new(handle_tptoggle),
        ),
        (
            CommandSpec::new("tpr")
                .permission("essentials.tpr")
                .description("Teleport to a random nearby location")
                .usage("/tpr"),
            Box::new(handle_tpr),
        ),
        (
            CommandSpec::new("tppos")
                .permission("essentials.tppos")
                .description("Teleport to exact coordinates")
                .usage("/tppos <x> <y> <z>")
                .arg(ArgSpec::required("x"))
                .arg(ArgSpec::required("y"))
                .arg(ArgSpec::required("z")),
            Box::new(handle_tppos),
        ),
        (
            CommandSpec::new("top")
                .permission("essentials.top")
                .description("Teleport to the highest block above you")
                .usage("/top"),
            Box::new(handle_top),
        ),
    ];
    for (spec, handler) in commands {
        ctx.register_command(spec, handler)?;
    }
    Ok(())
}

fn register_moderation_commands(ctx: &mut PluginContext<'_>) -> SdkResult<()> {
    let commands: Vec<(CommandSpec, CommandHandler)> = vec![
        (
            CommandSpec::new("fly")
                .permission("essentials.fly")
                .description("Toggle flight")
                .usage("/fly [player]")
                .arg(ArgSpec::optional("player")),
            Box::new(handle_fly),
        ),
        (
            CommandSpec::new("god")
                .permission("essentials.god")
                .description("Toggle god mode")
                .usage("/god [player]")
                .arg(ArgSpec::optional("player")),
            Box::new(handle_god),
        ),
        (
            CommandSpec::new("vanish")
                .alias("v")
                .permission("essentials.vanish")
                .description("Toggle vanish mode")
                .usage("/vanish [player]")
                .arg(ArgSpec::optional("player")),
            Box::new(handle_vanish),
        ),
        (
            CommandSpec::new("mute")
                .permission("essentials.mute")
                .description("Mute a player")
                .usage("/mute <player> [duration] [reason]")
                .arg(ArgSpec::required("player"))
                .arg(ArgSpec::optional("duration"))
                .arg(ArgSpec::optional("reason").with_type(ArgumentType::GreedyString)),
            Box::new(handle_mute),
        ),
        (
            CommandSpec::new("unmute")
                .permission("essentials.unmute")
                .description("Unmute a player")
                .usage("/unmute <player>")
                .arg(ArgSpec::required("player")),
            Box::new(handle_unmute),
        ),
        (
            CommandSpec::new("kick")
                .permission("essentials.kick")
                .description("Kick a player from the server")
                .usage("/kick <player> [reason]")
                .arg(ArgSpec::required("player"))
                .arg(ArgSpec::optional("reason").with_type(ArgumentType::GreedyString)),
            Box::new(handle_kick),
        ),
        (
            CommandSpec::new("tempban")
                .permission("essentials.tempban")
                .description("Temporarily ban a player")
                .usage("/tempban <player> <duration> [reason]")
                .arg(ArgSpec::required("player"))
                .arg(ArgSpec::required("duration"))
                .arg(ArgSpec::optional("reason").with_type(ArgumentType::GreedyString)),
            Box::new(handle_tempban),
        ),
        (
            CommandSpec::new("unban")
                .permission("essentials.unban")
                .description("Lift a temporary ban")
                .usage("/unban <player>")
                .arg(ArgSpec::required("player")),
            Box::new(handle_unban),
        ),
    ];
    for (spec, handler) in commands {
        ctx.register_command(spec, handler)?;
    }
    Ok(())
}

fn register_utility_commands(ctx: &mut PluginContext<'_>) -> SdkResult<()> {
    let commands: Vec<(CommandSpec, CommandHandler)> = vec![
        (
            CommandSpec::new("gamemode")
                .alias("gm")
                .permission("essentials.gamemode")
                .description("Change a player's game mode")
                .usage("/gamemode <mode> [player]")
                .arg(
                    ArgSpec::required("mode")
                        .with_type(ArgumentType::GameMode)
                        .with_suggestions(["survival", "creative", "adventure", "spectator"]),
                )
                .arg(ArgSpec::optional("player")),
            Box::new(handle_gamemode),
        ),
        (
            CommandSpec::new("speed")
                .permission("essentials.speed")
                .description("Change walk or fly speed")
                .usage("/speed <value> [player]")
                .arg(ArgSpec::required("value"))
                .arg(ArgSpec::optional("player"))
                .arg(ArgSpec::optional("target")),
            Box::new(handle_speed),
        ),
        (
            CommandSpec::new("time")
                .permission("essentials.time")
                .description("Set the world time")
                .usage("/time <value> [world]")
                .arg(ArgSpec::required("value"))
                .arg(ArgSpec::optional("world")),
            Box::new(handle_time),
        ),
        (
            CommandSpec::new("weather")
                .permission("essentials.weather")
                .description("Set the world weather")
                .usage("/weather <clear|rain|thunder> [world]")
                .arg(ArgSpec::required("value").with_suggestions(["clear", "rain", "thunder"]))
                .arg(ArgSpec::optional("world")),
            Box::new(handle_weather),
        ),
        (
            CommandSpec::new("motd")
                .permission("essentials.motd")
                .description("Show or set the message of the day")
                .usage("/motd [set <text>]")
                .arg(ArgSpec::optional("action"))
                .arg(ArgSpec::optional("text").with_type(ArgumentType::GreedyString)),
            Box::new(handle_motd),
        ),
        (
            CommandSpec::new("rules")
                .permission("essentials.rules")
                .description("Show or set the server rules")
                .usage("/rules [set <text>]")
                .arg(ArgSpec::optional("action"))
                .arg(ArgSpec::optional("text").with_type(ArgumentType::GreedyString)),
            Box::new(handle_rules),
        ),
        (
            CommandSpec::new("repair")
                .permission("essentials.repair")
                .description("Repair items in your inventory")
                .usage("/repair [hand|armor|all] [player]")
                .arg(ArgSpec::optional("scope"))
                .arg(ArgSpec::optional("player")),
            Box::new(handle_repair),
        ),
        (
            CommandSpec::new("enchant")
                .permission("essentials.enchant")
                .description("Enchant the item in your hand")
                .usage("/enchant <enchantment> <level> [player]")
                .arg(ArgSpec::required("enchantment"))
                .arg(ArgSpec::required("level"))
                .arg(ArgSpec::optional("player")),
            Box::new(handle_enchant),
        ),
        (
            CommandSpec::new("enderchest")
                .alias("ec")
                .permission("essentials.enderchest")
                .description("Open an ender chest")
                .usage("/enderchest [player]")
                .arg(ArgSpec::optional("player")),
            Box::new(handle_enderchest),
        ),
        (
            CommandSpec::new("invsee")
                .permission("essentials.invsee")
                .description("Inspect a player's inventory")
                .usage("/invsee <player>")
                .arg(ArgSpec::required("player")),
            Box::new(handle_invsee),
        ),
        (
            CommandSpec::new("workbench")
                .alias("wb")
                .permission("essentials.workbench")
                .description("Open a portable workbench")
                .usage("/workbench"),
            Box::new(handle_workbench),
        ),
        (
            CommandSpec::new("anvil")
                .permission("essentials.anvil")
                .description("Open a portable anvil")
                .usage("/anvil"),
            Box::new(handle_anvil),
        ),
        (
            CommandSpec::new("broadcast")
                .alias("bc")
                .permission("essentials.broadcast")
                .description("Broadcast a message to the server")
                .usage("/broadcast <message>")
                .arg(ArgSpec::required("message").with_type(ArgumentType::GreedyString)),
            Box::new(handle_broadcast),
        ),
    ];
    for (spec, handler) in commands {
        ctx.register_command(spec, handler)?;
    }
    Ok(())
}

fn register_chat_commands(ctx: &mut PluginContext<'_>) -> SdkResult<()> {
    let commands: Vec<(CommandSpec, CommandHandler)> = vec![
        (
            CommandSpec::new("msg")
                .alias("m")
                .permission("essentials.msg")
                .description("Send a private message")
                .usage("/msg <player> <message>")
                .arg(ArgSpec::required("player"))
                .arg(ArgSpec::required("message").with_type(ArgumentType::GreedyString)),
            Box::new(handle_msg),
        ),
        (
            CommandSpec::new("reply")
                .alias("r")
                .permission("essentials.reply")
                .description("Reply to the last private message")
                .usage("/reply <message>")
                .arg(ArgSpec::required("message").with_type(ArgumentType::GreedyString)),
            Box::new(handle_reply),
        ),
        (
            CommandSpec::new("nick")
                .permission("essentials.nick")
                .description("Set your nickname")
                .usage("/nick [nickname]")
                .arg(ArgSpec::optional("nickname")),
            Box::new(handle_nick),
        ),
        (
            CommandSpec::new("afk")
                .permission("essentials.afk")
                .description("Toggle AFK status")
                .usage("/afk [reason]")
                .arg(ArgSpec::optional("reason").with_type(ArgumentType::GreedyString)),
            Box::new(handle_afk),
        ),
        (
            CommandSpec::new("ignore")
                .permission("essentials.ignore")
                .description("Ignore a player's messages")
                .usage("/ignore <player>")
                .arg(ArgSpec::required("player")),
            Box::new(handle_ignore),
        ),
        (
            CommandSpec::new("unignore")
                .permission("essentials.ignore")
                .description("Stop ignoring a player")
                .usage("/unignore <player>")
                .arg(ArgSpec::required("player")),
            Box::new(handle_unignore),
        ),
    ];
    for (spec, handler) in commands {
        ctx.register_command(spec, handler)?;
    }
    Ok(())
}

fn register_kit_commands(ctx: &mut PluginContext<'_>) -> SdkResult<()> {
    let commands: Vec<(CommandSpec, CommandHandler)> = vec![
        (
            CommandSpec::new("kit")
                .permission("essentials.kit")
                .description("Claim a kit or list available kits")
                .usage("/kit [name]")
                .arg(ArgSpec::optional("name")),
            Box::new(handle_kit),
        ),
        (
            CommandSpec::new("kits")
                .permission("essentials.kit")
                .description("List available kits")
                .usage("/kits"),
            Box::new(handle_kits),
        ),
        (
            CommandSpec::new("delkit")
                .permission("essentials.delkit")
                .description("Delete a kit")
                .usage("/delkit <name>")
                .arg(ArgSpec::required("name")),
            Box::new(handle_delkit),
        ),
    ];
    for (spec, handler) in commands {
        ctx.register_command(spec, handler)?;
    }
    Ok(())
}

fn register_economy_commands(ctx: &mut PluginContext<'_>) -> SdkResult<()> {
    let commands: Vec<(CommandSpec, CommandHandler)> = vec![
        (
            CommandSpec::new("balancetop")
                .alias("baltop")
                .permission("essentials.balancetop")
                .description("Show the richest players")
                .usage("/balancetop [page]")
                .arg(ArgSpec::optional("page")),
            Box::new(handle_balancetop),
        ),
        (
            CommandSpec::new("eco")
                .permission("essentials.eco")
                .description("Manage player balances")
                .usage("/eco <give|take|set|reset> <player> [amount]")
                .arg(ArgSpec::required("action"))
                .arg(ArgSpec::required("player"))
                .arg(ArgSpec::optional("amount")),
            Box::new(handle_eco),
        ),
    ];
    for (spec, handler) in commands {
        ctx.register_command(spec, handler)?;
    }
    Ok(())
}

fn handle_back(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(player) = actor_player(ctx) else {
        return CommandResult::Error("only a player can teleport back".to_owned());
    };
    let Some(origin) = player_location(ctx, server, player) else {
        return CommandResult::Error("cannot determine your position".to_owned());
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let outcome = service.lock().teleport.back(
        player,
        origin,
        now_secs(),
        TeleportOptions::default(),
        &PassthroughSafeResolver,
    );
    apply_teleport_outcome(
        server,
        outcome,
        sink,
        "Teleported to your previous location.",
    )
}

fn handle_tp(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let (mover, target) = if let Some(destination_name) = ctx.args.get(1) {
        let Some(mover) = server.player_by_name(&ctx.args[0]) else {
            return CommandResult::Error(format!("player not found: {}", ctx.args[0]));
        };
        let Some(target) = server.player_by_name(destination_name) else {
            return CommandResult::Error(format!("player not found: {destination_name}"));
        };
        (from_sdk_player_id(mover), from_sdk_player_id(target))
    } else {
        let Some(mover) = actor_player(ctx) else {
            return CommandResult::Error("only a player can teleport".to_owned());
        };
        let Some(target) = server.player_by_name(&ctx.args[0]) else {
            return CommandResult::Error(format!("player not found: {}", ctx.args[0]));
        };
        (mover, from_sdk_player_id(target))
    };
    let (Some(origin), Some(destination)) = (
        player_location(ctx, server, mover),
        player_location(ctx, server, target),
    ) else {
        return CommandResult::Error("both players must be online".to_owned());
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let outcome = service.lock().teleport.tp(
        mover,
        origin,
        target,
        destination,
        true,
        now_secs(),
        TeleportOptions::default(),
        &PassthroughSafeResolver,
    );
    let message = format!("Teleported {}.", player_name(ctx, server, mover));
    apply_teleport_outcome(server, outcome, sink, &message)
}

fn handle_tphere(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(requester) = actor_player(ctx) else {
        return CommandResult::Error("only a player can teleport players".to_owned());
    };
    let Some(target) = server.player_by_name(&ctx.args[0]) else {
        return CommandResult::Error(format!("player not found: {}", ctx.args[0]));
    };
    let target = from_sdk_player_id(target);
    let (Some(requester_loc), Some(target_loc)) = (
        player_location(ctx, server, requester),
        player_location(ctx, server, target),
    ) else {
        return CommandResult::Error("both players must be online".to_owned());
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let outcome = service.lock().teleport.tphere(
        requester_loc,
        target,
        target_loc,
        false,
        now_secs(),
        TeleportOptions::default(),
        &PassthroughSafeResolver,
    );
    let message = format!("Teleported {}.", player_name(ctx, server, target));
    apply_teleport_outcome(server, outcome, sink, &message)
}

fn handle_tpall(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(requester) = actor_player(ctx) else {
        return CommandResult::Error("only a player can teleport players".to_owned());
    };
    let Some(destination) = player_location(ctx, server, requester) else {
        return CommandResult::Error("cannot determine your position".to_owned());
    };
    let mut players = Vec::new();
    for reference in server.online_players() {
        let id = from_sdk_player_id(reference.id);
        if id == requester {
            continue;
        }
        if let Some(location) = player_location(ctx, server, id) {
            players.push((id, location));
        }
    }
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let results = service.lock().teleport.tpall(
        &destination,
        &players,
        now_secs(),
        TeleportOptions::default(),
        &PassthroughSafeResolver,
    );
    let mut moved = 0usize;
    for (player, outcome) in results {
        let destination = match outcome {
            Ok(TeleportOutcome::Executed { to, .. }) => to,
            Ok(TeleportOutcome::WarmupStarted { destination, .. }) => destination,
            Err(_) => continue,
        };
        if move_player(server, player, &destination) {
            moved += 1;
        }
    }
    let message = format!("Teleported {moved} player(s) to you.");
    sink.send_message(&message);
    CommandResult::Ok(Some(message))
}

fn handle_tpa(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    send_tpa_request(ctx, server, sink, TpaKind::ToTarget)
}

fn handle_tpahere(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    send_tpa_request(ctx, server, sink, TpaKind::TargetToRequester)
}

fn send_tpa_request(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
    kind: TpaKind,
) -> CommandResult {
    let Some(requester) = actor_player(ctx) else {
        return CommandResult::Error("only a player can send teleport requests".to_owned());
    };
    let Some(target_name) = ctx.args.first() else {
        return CommandResult::Usage("/tpa <player>".to_owned());
    };
    let Some(target) = server.player_by_name(target_name) else {
        return CommandResult::Error(format!("player not found: {target_name}"));
    };
    let target = from_sdk_player_id(target);
    let (Some(requester_loc), Some(target_loc)) = (
        player_location(ctx, server, requester),
        player_location(ctx, server, target),
    ) else {
        return CommandResult::Error("both players must be online".to_owned());
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let dispatch = service.lock().teleport.send_tpa(
        requester,
        target,
        kind,
        requester_loc,
        target_loc,
        now_secs(),
        TeleportOptions::default(),
        &PassthroughSafeResolver,
    );
    match dispatch {
        Ok(TpaDispatch::Pending(_)) => {
            let message = format!("Teleport request sent to {target_name}.");
            sink.send_message(&message);
            CommandResult::Ok(Some(message))
        }
        Ok(TpaDispatch::AutoAccepted(outcome)) => {
            apply_teleport_outcome(server, Ok(outcome), sink, "Teleport request accepted.")
        }
        Err(err) => fail(err),
    }
}

fn handle_tpaccept(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(target) = actor_player(ctx) else {
        return CommandResult::Error("only a player can accept teleport requests".to_owned());
    };
    let filter = match ctx.args.first() {
        Some(name) => match server.player_by_name(name) {
            Some(id) => Some(from_sdk_player_id(id)),
            None => return CommandResult::Error(format!("player not found: {name}")),
        },
        None => None,
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let request = {
        let state = service.lock();
        state
            .teleport
            .pending_tpa_for(target, now_secs())
            .into_iter()
            .rev()
            .find(|request| filter.is_none_or(|id| request.requester == id))
    };
    let Some(request) = request else {
        return CommandResult::Error("no pending teleport request found".to_owned());
    };
    let (Some(requester_loc), Some(target_loc)) = (
        player_location(ctx, server, request.requester),
        player_location(ctx, server, target),
    ) else {
        return CommandResult::Error("both players must be online".to_owned());
    };
    let outcome = service.lock().teleport.accept_tpa(
        target,
        Some(request.requester),
        requester_loc,
        target_loc,
        now_secs(),
        TeleportOptions::default(),
        &PassthroughSafeResolver,
    );
    apply_teleport_outcome(server, outcome, sink, "Teleport request accepted.")
}

fn handle_tpdeny(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(target) = actor_player(ctx) else {
        return CommandResult::Error("only a player can deny teleport requests".to_owned());
    };
    let filter = match ctx.args.first() {
        Some(name) => match server.player_by_name(name) {
            Some(id) => Some(from_sdk_player_id(id)),
            None => return CommandResult::Error(format!("player not found: {name}")),
        },
        None => None,
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let result = service.lock().teleport.deny_tpa(target, filter, now_secs());
    match result {
        Ok(_) => {
            let message = "Teleport request denied.".to_owned();
            sink.send_message(&message);
            CommandResult::Ok(Some(message))
        }
        Err(err) => fail(err),
    }
}

fn handle_tpacancel(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(requester) = actor_player(ctx) else {
        return CommandResult::Error("only a player can cancel teleport requests".to_owned());
    };
    let filter = match ctx.args.first() {
        Some(name) => match server.player_by_name(name) {
            Some(id) => Some(from_sdk_player_id(id)),
            None => return CommandResult::Error(format!("player not found: {name}")),
        },
        None => None,
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let cancelled = service.lock().teleport.cancel_tpa(requester, filter);
    let message = format!("Cancelled {cancelled} teleport request(s).");
    sink.send_message(&message);
    CommandResult::Ok(Some(message))
}

fn handle_tpauto(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(player) = actor_player(ctx) else {
        return CommandResult::Error("only a player can toggle teleport requests".to_owned());
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let enabled = service.lock().teleport.toggle_tp_auto(player);
    let message = format!(
        "Automatic teleport requests {}.",
        if enabled { "enabled" } else { "disabled" }
    );
    sink.send_message(&message);
    CommandResult::Ok(Some(message))
}

fn handle_tptoggle(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(player) = actor_player(ctx) else {
        return CommandResult::Error("only a player can toggle teleport requests".to_owned());
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let enabled = service.lock().teleport.toggle_tp(player);
    let message = format!(
        "Teleport requests {}.",
        if enabled { "enabled" } else { "disabled" }
    );
    sink.send_message(&message);
    CommandResult::Ok(Some(message))
}

fn handle_tpr(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(player) = actor_player(ctx) else {
        return CommandResult::Error("only a player can teleport".to_owned());
    };
    let Some(origin) = player_location(ctx, server, player) else {
        return CommandResult::Error("cannot determine your position".to_owned());
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let now = now_secs();
    let outcome = service.lock().teleport.tpr(
        player,
        origin.clone(),
        &origin,
        now,
        now,
        TeleportOptions::default(),
        &PassthroughSafeResolver,
    );
    apply_teleport_outcome(server, outcome, sink, "Teleported to a random location.")
}

fn handle_tppos(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(player) = actor_player(ctx) else {
        return CommandResult::Error("only a player can teleport".to_owned());
    };
    let Some(origin) = player_location(ctx, server, player) else {
        return CommandResult::Error("cannot determine your position".to_owned());
    };
    let mut coordinates = [0.0f64; 3];
    for (index, raw) in ctx.args.iter().take(3).enumerate() {
        match raw.parse::<f64>() {
            Ok(value) if value.is_finite() => coordinates[index] = value,
            _ => return CommandResult::Error(format!("invalid coordinate: {raw}")),
        }
    }
    let destination = Location::new(
        origin.world.clone(),
        coordinates[0],
        coordinates[1],
        coordinates[2],
    );
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let outcome = service.lock().teleport.tppos(
        player,
        origin,
        destination,
        now_secs(),
        TeleportOptions::default(),
        &PassthroughSafeResolver,
    );
    apply_teleport_outcome(
        server,
        outcome,
        sink,
        "Teleported to the requested position.",
    )
}

fn handle_top(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(player) = actor_player(ctx) else {
        return CommandResult::Error("only a player can teleport".to_owned());
    };
    let Some(origin) = player_location(ctx, server, player) else {
        return CommandResult::Error("cannot determine your position".to_owned());
    };
    let world = match WorldId::new(origin.world.clone()) {
        Ok(world) => world,
        Err(err) => return CommandResult::Error(err.to_string()),
    };
    let mut top_y = origin.y;
    let found = server.with_world(&world, &mut |world| {
        top_y = f64::from(world.highest_block_y(origin.x.floor() as i32, origin.z.floor() as i32))
            + 1.0;
    });
    if !found {
        return CommandResult::Error(format!("world not found: {}", origin.world));
    }
    let resolver = TopSafeResolver {
        world: origin.world.clone(),
        top_y,
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let outcome = service.lock().teleport.top(
        player,
        origin,
        now_secs(),
        TeleportOptions::default(),
        &resolver,
    );
    apply_teleport_outcome(server, outcome, sink, "Teleported to the surface.")
}

fn handle_fly(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(target) = else_target(ctx, server) else {
        return CommandResult::Error("specify a player or run this in game".to_owned());
    };
    if let Err(result) = require_others(ctx, server, target, "essentials.fly.others") {
        return result;
    }
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let enabled = service.lock().moderation.toggle_fly(target);
    if let Err(err) = service.save() {
        return fail(err);
    }
    server.with_player(to_sdk_player_id(target), &mut |player| {
        player.set_allow_flight(enabled);
        player.set_flying(enabled);
    });
    let message = format!(
        "Flight {} for {}.",
        if enabled { "enabled" } else { "disabled" },
        target_name(ctx, target)
    );
    sink.send_message(&message);
    CommandResult::Ok(Some(message))
}

fn handle_god(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(target) = else_target(ctx, server) else {
        return CommandResult::Error("specify a player or run this in game".to_owned());
    };
    if let Err(result) = require_others(ctx, server, target, "essentials.god.others") {
        return result;
    }
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let enabled = service.lock().moderation.toggle_god(target);
    if let Err(err) = service.save() {
        return fail(err);
    }
    let message = format!(
        "God mode {} for {}.",
        if enabled { "enabled" } else { "disabled" },
        target_name(ctx, target)
    );
    sink.send_message(&message);
    CommandResult::Ok(Some(message))
}

fn handle_vanish(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(target) = else_target(ctx, server) else {
        return CommandResult::Error("specify a player or run this in game".to_owned());
    };
    if let Err(result) = require_others(ctx, server, target, "essentials.vanish.others") {
        return result;
    }
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let enabled = service.lock().moderation.toggle_vanish(target);
    if let Err(err) = service.save() {
        return fail(err);
    }
    let message = format!(
        "Vanish {} for {}.",
        if enabled { "enabled" } else { "disabled" },
        target_name(ctx, target)
    );
    sink.send_message(&message);
    CommandResult::Ok(Some(message))
}

fn handle_mute(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(name) = ctx.args.first() else {
        return CommandResult::Usage("/mute <player> [duration] [reason]".to_owned());
    };
    let Some(target) = server.player_by_name(name) else {
        return CommandResult::Error(format!("player not found: {name}"));
    };
    let target = from_sdk_player_id(target);
    let mut reason_start = 2;
    let duration = match ctx.args.get(1) {
        Some(raw) => match parse_duration_secs(raw) {
            Ok(secs) => Some(secs),
            Err(_) => {
                reason_start = 1;
                None
            }
        },
        None => None,
    };
    let reason = ctx
        .args
        .iter()
        .skip(reason_start)
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let result =
        service
            .lock()
            .moderation
            .mute(target, actor_player(ctx), duration, reason, now_secs());
    match result {
        Ok(_) => {
            if let Err(err) = service.save() {
                return fail(err);
            }
            let message = format!("Muted {}.", target_name(ctx, target));
            sink.send_message(&message);
            CommandResult::Ok(Some(message))
        }
        Err(err) => fail(err),
    }
}

fn handle_unmute(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(name) = ctx.args.first() else {
        return CommandResult::Usage("/unmute <player>".to_owned());
    };
    let Some(target) = resolve_target_id(server, name) else {
        return CommandResult::Error(format!("player not found: {name}"));
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let changed = service.lock().moderation.unmute(target);
    if changed {
        if let Err(err) = service.save() {
            return fail(err);
        }
        let message = format!("Unmuted {name}.");
        sink.send_message(&message);
        CommandResult::Ok(Some(message))
    } else {
        CommandResult::Error(format!("{name} was not muted"))
    }
}

fn handle_kick(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(name) = ctx.args.first() else {
        return CommandResult::Usage("/kick <player> [reason]".to_owned());
    };
    let Some(target) = server.player_by_name(name) else {
        return CommandResult::Error(format!("player not found: {name}"));
    };
    let target = from_sdk_player_id(target);
    let reason = ctx
        .args
        .iter()
        .skip(1)
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let record = service
        .lock()
        .moderation
        .kick(target, actor_player(ctx), reason, now_secs());
    if let Err(err) = service.save() {
        return fail(err);
    }
    let kick_reason = Component::text(record.reason.clone());
    server.with_player(to_sdk_player_id(target), &mut |player| {
        player.kick(&kick_reason);
    });
    let message = format!("Kicked {name}.");
    sink.send_message(&message);
    CommandResult::Ok(Some(message))
}

fn handle_tempban(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(name) = ctx.args.first() else {
        return CommandResult::Usage("/tempban <player> <duration> [reason]".to_owned());
    };
    let Some(raw_duration) = ctx.args.get(1) else {
        return CommandResult::Usage("/tempban <player> <duration> [reason]".to_owned());
    };
    let duration = match parse_duration_secs(raw_duration) {
        Ok(secs) => secs,
        Err(err) => return fail(err),
    };
    let Some(target) = resolve_target_id(server, name) else {
        return CommandResult::Error(format!("player not found: {name}"));
    };
    let reason = ctx
        .args
        .iter()
        .skip(2)
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let result =
        service
            .lock()
            .moderation
            .tempban(target, actor_player(ctx), duration, reason, now_secs());
    match result {
        Ok(_) => {
            if let Err(err) = service.save() {
                return fail(err);
            }
            let message = format!("Temporarily banned {name} for {raw_duration}.");
            sink.send_message(&message);
            CommandResult::Ok(Some(message))
        }
        Err(err) => fail(err),
    }
}

fn handle_unban(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(name) = ctx.args.first() else {
        return CommandResult::Usage("/unban <player>".to_owned());
    };
    let Some(target) = resolve_target_id(server, name) else {
        return CommandResult::Error(format!("player not found: {name}"));
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let changed = service.lock().moderation.unban(target);
    if changed {
        if let Err(err) = service.save() {
            return fail(err);
        }
        let message = format!("Unbanned {name}.");
        sink.send_message(&message);
        CommandResult::Ok(Some(message))
    } else {
        CommandResult::Error(format!("{name} was not banned"))
    }
}

fn handle_gamemode(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(raw_mode) = ctx.args.first() else {
        return CommandResult::Usage("/gamemode <mode> [player]".to_owned());
    };
    let mode = match GameMode::parse(raw_mode) {
        Ok(mode) => mode,
        Err(err) => return fail(err),
    };
    let target = match ctx.args.get(1) {
        Some(name) => match server.player_by_name(name) {
            Some(id) => from_sdk_player_id(id),
            None => return CommandResult::Error(format!("player not found: {name}")),
        },
        None => match actor_player(ctx) {
            Some(player) => player,
            None => {
                return CommandResult::Error(
                    "specify a player when running from console".to_owned(),
                );
            }
        },
    };
    let actor = actor_player(ctx).unwrap_or(target);
    let resolver = resolver_for(
        ctx,
        server,
        &["essentials.gamemode", "essentials.gamemode.others"],
    );
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    if let Err(err) = service
        .lock()
        .utility
        .gamemode(actor, target, mode, &resolver)
    {
        return fail(err);
    }
    server.with_player(to_sdk_player_id(target), &mut |player| {
        player.set_game_mode(to_sdk_game_mode(mode));
    });
    let message = format!(
        "Set game mode of {} to {}.",
        target_name(ctx, target),
        mode.as_str()
    );
    sink.send_message(&message);
    CommandResult::Ok(Some(message))
}

fn handle_speed(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(first) = ctx.args.first() else {
        return CommandResult::Usage("/speed <value> [player]".to_owned());
    };
    let (kind, raw_value, raw_player) = match (ctx.args.get(1), ctx.args.get(2)) {
        (Some(second), Some(third)) => match SpeedKind::parse(first) {
            Ok(kind) => (kind, second, Some(third)),
            Err(_) => return CommandResult::Usage("/speed <value> [player]".to_owned()),
        },
        (Some(second), None) => match SpeedKind::parse(first) {
            Ok(kind) => (kind, second, None),
            Err(_) => (SpeedKind::Walk, first, Some(second)),
        },
        (None, _) => (SpeedKind::Walk, first, None),
    };
    let value = match raw_value.parse::<f32>() {
        Ok(value) => value,
        Err(_) => return CommandResult::Error(format!("invalid speed: {raw_value}")),
    };
    let target = match raw_player {
        Some(name) => match server.player_by_name(name) {
            Some(id) => from_sdk_player_id(id),
            None => return CommandResult::Error(format!("player not found: {name}")),
        },
        None => match actor_player(ctx) {
            Some(player) => player,
            None => {
                return CommandResult::Error(
                    "specify a player when running from console".to_owned(),
                );
            }
        },
    };
    let actor = actor_player(ctx).unwrap_or(target);
    let resolver = resolver_for(
        ctx,
        server,
        &["essentials.speed", "essentials.speed.others"],
    );
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    if let Err(err) = service
        .lock()
        .utility
        .set_speed(actor, target, kind, value, &resolver)
    {
        return fail(err);
    }
    let mut applied_error = None;
    server.with_player(to_sdk_player_id(target), &mut |player| {
        let outcome = match kind {
            SpeedKind::Walk => player.set_walk_speed(value),
            SpeedKind::Fly => player.set_fly_speed(value),
        };
        if let Err(err) = outcome {
            applied_error = Some(err.to_string());
        }
    });
    if let Some(error) = applied_error {
        return CommandResult::Error(error);
    }
    let message = format!(
        "Set {} speed of {} to {value}.",
        speed_label(kind),
        target_name(ctx, target)
    );
    sink.send_message(&message);
    CommandResult::Ok(Some(message))
}

fn handle_time(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(raw) = ctx.args.first() else {
        return CommandResult::Usage("/time <value> [world]".to_owned());
    };
    let value = match TimeValue::parse(raw) {
        Ok(value) => value,
        Err(err) => return fail(err),
    };
    let Some(world) = ctx.args.get(1).cloned().or_else(|| world_name(ctx, server)) else {
        return CommandResult::Error("specify a world when running from console".to_owned());
    };
    let resolver = resolver_for(ctx, server, &["essentials.time", "essentials.time.set"]);
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let ticks = match service.lock().utility.set_time(&world, value, &resolver) {
        Ok(ticks) => ticks,
        Err(err) => return fail(err),
    };
    if let Err(err) = apply_world_time(server, &world, ticks) {
        return fail(err);
    }
    let message = format!("Set time to {ticks} in {world}.");
    sink.send_message(&message);
    CommandResult::Ok(Some(message))
}

fn handle_weather(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(raw) = ctx.args.first() else {
        return CommandResult::Usage("/weather <clear|rain|thunder> [world]".to_owned());
    };
    let weather = match Weather::parse(raw) {
        Ok(weather) => weather,
        Err(err) => return fail(err),
    };
    let Some(world) = ctx.args.get(1).cloned().or_else(|| world_name(ctx, server)) else {
        return CommandResult::Error("specify a world when running from console".to_owned());
    };
    let resolver = resolver_for(ctx, server, &["essentials.weather"]);
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    if let Err(err) = service
        .lock()
        .utility
        .set_weather(&world, weather, &resolver)
    {
        return fail(err);
    }
    if let Err(err) = apply_world_weather(server, &world, weather) {
        return fail(err);
    }
    let message = format!("Set weather to {} in {world}.", weather.as_str());
    sink.send_message(&message);
    CommandResult::Ok(Some(message))
}

fn handle_motd(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    edit_lines(ctx, server, sink, true)
}

fn handle_rules(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    edit_lines(ctx, server, sink, false)
}

fn edit_lines(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
    motd: bool,
) -> CommandResult {
    let label = if motd { "motd" } else { "rules" };
    let setting = ctx.args.first().map(String::as_str) == Some("set");
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    if setting {
        let node = if motd {
            "essentials.setmotd"
        } else {
            "essentials.setrules"
        };
        let resolver = resolver_for(ctx, server, &[node]);
        let text = ctx
            .args
            .iter()
            .skip(1)
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        if text.trim().is_empty() {
            return CommandResult::Usage(format!("/{label} set <text>"));
        }
        let lines = vec![text];
        let result = {
            let mut state = service.lock();
            if motd {
                state.utility.set_motd(lines, &resolver)
            } else {
                state.utility.set_rules(lines, &resolver)
            }
        };
        return match result {
            Ok(()) => {
                let message = format!("Updated {label}.");
                sink.send_message(&message);
                CommandResult::Ok(Some(message))
            }
            Err(err) => fail(err),
        };
    }
    let lines = {
        let state = service.lock();
        if motd {
            state.utility.motd().to_vec()
        } else {
            state.utility.rules().to_vec()
        }
    };
    if lines.is_empty() {
        let message = format!("No {label} configured.");
        sink.send_message(&message);
        return CommandResult::Ok(Some(message));
    }
    for line in &lines {
        sink.send_message(line);
    }
    CommandResult::Ok(None)
}

fn handle_repair(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let scope = match RepairScope::parse(ctx.args.first().map(String::as_str).unwrap_or("")) {
        Ok(scope) => scope,
        Err(err) => return fail(err),
    };
    let target = match ctx.args.get(1) {
        Some(name) => match server.player_by_name(name) {
            Some(id) => from_sdk_player_id(id),
            None => return CommandResult::Error(format!("player not found: {name}")),
        },
        None => match actor_player(ctx) {
            Some(player) => player,
            None => {
                return CommandResult::Error(
                    "specify a player when running from console".to_owned(),
                );
            }
        },
    };
    let actor = actor_player(ctx).unwrap_or(target);
    let resolver = resolver_for(
        ctx,
        server,
        &["essentials.repair", "essentials.repair.others"],
    );
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let result = service
        .lock()
        .utility
        .repair(actor, target, scope, &resolver);
    match result {
        Ok(repaired) => {
            let message = format!(
                "Repaired {repaired} item(s) for {}.",
                target_name(ctx, target)
            );
            sink.send_message(&message);
            CommandResult::Ok(Some(message))
        }
        Err(err) => fail(err),
    }
}

fn handle_enchant(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(enchantment) = ctx.args.first() else {
        return CommandResult::Usage("/enchant <enchantment> <level> [player]".to_owned());
    };
    let Some(raw_level) = ctx.args.get(1) else {
        return CommandResult::Usage("/enchant <enchantment> <level> [player]".to_owned());
    };
    let level = match raw_level.parse::<u16>() {
        Ok(level) => level,
        Err(_) => return CommandResult::Error(format!("invalid level: {raw_level}")),
    };
    let target = match ctx.args.get(2) {
        Some(name) => match server.player_by_name(name) {
            Some(id) => from_sdk_player_id(id),
            None => return CommandResult::Error(format!("player not found: {name}")),
        },
        None => match actor_player(ctx) {
            Some(player) => player,
            None => {
                return CommandResult::Error(
                    "specify a player when running from console".to_owned(),
                );
            }
        },
    };
    let actor = actor_player(ctx).unwrap_or(target);
    let resolver = resolver_for(
        ctx,
        server,
        &["essentials.enchant", "essentials.enchant.others"],
    );
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let result = service
        .lock()
        .utility
        .enchant(actor, target, enchantment, level, &resolver);
    match result {
        Ok(level) => {
            let message = format!(
                "Enchanted {} with {enchantment} {level}.",
                target_name(ctx, target)
            );
            sink.send_message(&message);
            CommandResult::Ok(Some(message))
        }
        Err(err) => fail(err),
    }
}

fn handle_enderchest(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(viewer) = actor_player(ctx) else {
        return CommandResult::Error("only a player can open an ender chest".to_owned());
    };
    let target = match ctx.args.first() {
        Some(name) => match server.player_by_name(name) {
            Some(id) => from_sdk_player_id(id),
            None => return CommandResult::Error(format!("player not found: {name}")),
        },
        None => viewer,
    };
    let resolver = resolver_for(
        ctx,
        server,
        &["essentials.enderchest", "essentials.enderchest.others"],
    );
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    if let Err(err) = service.lock().utility.enderchest(viewer, target, &resolver) {
        return fail(err);
    }
    let opened = open_player_ender_chest(server, viewer);
    if let Err(error) = opened {
        return CommandResult::Error(error);
    }
    let message = format!("Opened ender chest of {}.", target_name(ctx, target));
    sink.send_message(&message);
    CommandResult::Ok(Some(message))
}

fn handle_invsee(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(viewer) = actor_player(ctx) else {
        return CommandResult::Error("only a player can inspect inventories".to_owned());
    };
    let Some(name) = ctx.args.first() else {
        return CommandResult::Usage("/invsee <player>".to_owned());
    };
    let Some(target) = server.player_by_name(name) else {
        return CommandResult::Error(format!("player not found: {name}"));
    };
    let target = from_sdk_player_id(target);
    let resolver = resolver_for(ctx, server, &["essentials.invsee"]);
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    if let Err(err) = service.lock().utility.invsee(target, &resolver) {
        return fail(err);
    }
    let opened = open_player_inventory(server, viewer, target);
    if let Err(error) = opened {
        return CommandResult::Error(error);
    }
    let message = format!("Opened inventory of {name}.");
    sink.send_message(&message);
    CommandResult::Ok(Some(message))
}

fn handle_workbench(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    open_workstation(ctx, server, sink, crate::utility::Workstation::Workbench)
}

fn handle_anvil(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    open_workstation(ctx, server, sink, crate::utility::Workstation::Anvil)
}

fn open_workstation(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
    workstation: crate::utility::Workstation,
) -> CommandResult {
    let Some(viewer) = actor_player(ctx) else {
        return CommandResult::Error("only a player can open a workstation".to_owned());
    };
    let node = match workstation {
        crate::utility::Workstation::Workbench => "essentials.workbench",
        crate::utility::Workstation::Anvil => "essentials.anvil",
    };
    let resolver = resolver_for(ctx, server, &[node]);
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    if let Err(err) = service
        .lock()
        .utility
        .open_workstation(workstation, &resolver)
    {
        return fail(err);
    }
    let (kind, title) = match workstation {
        crate::utility::Workstation::Workbench => (SdkInventoryKind::Workbench, "Workbench"),
        crate::utility::Workstation::Anvil => (SdkInventoryKind::Anvil, "Anvil"),
    };
    let inventory = SdkInventory::new(kind);
    let mut error = None;
    server.with_player(to_sdk_player_id(viewer), &mut |player| {
        if let Err(err) = player.open_inventory(inventory.clone(), Component::text(title)) {
            error = Some(err.to_string());
        }
    });
    if let Some(error) = error {
        return CommandResult::Error(error);
    }
    let message = format!("Opened {}.", title.to_ascii_lowercase());
    sink.send_message(&message);
    CommandResult::Ok(Some(message))
}

fn handle_broadcast(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let message_text = ctx.args.join(" ");
    let resolver = resolver_for(ctx, server, &["essentials.broadcast"]);
    let actor = actor_player(ctx).unwrap_or_default();
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let result = service
        .lock()
        .utility
        .broadcast(actor, &message_text, now_secs(), &resolver);
    match result {
        Ok(record) => {
            server.broadcast(&Component::text(record.message.clone()));
            let message = format!("Broadcast: {}", record.message);
            sink.send_message(&message);
            CommandResult::Ok(Some(message))
        }
        Err(err) => fail(err),
    }
}

fn handle_msg(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(from) = actor_player(ctx) else {
        return CommandResult::Error("only a player can send messages".to_owned());
    };
    let Some(target_name) = ctx.args.first() else {
        return CommandResult::Usage("/msg <player> <message>".to_owned());
    };
    let Some(target) = server.player_by_name(target_name) else {
        return CommandResult::Error(format!("player not found: {target_name}"));
    };
    let target = from_sdk_player_id(target);
    let body = ctx
        .args
        .iter()
        .skip(1)
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
    if body.trim().is_empty() {
        return CommandResult::Usage("/msg <player> <message>".to_owned());
    }
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let result = service
        .lock()
        .chat
        .send_msg(from, target, &body, now_secs());
    match result {
        Ok(message) => {
            deliver_private_message(server, ctx.actor.name(), target, &message.body);
            let confirmation = format!("Message sent to {target_name}.");
            sink.send_message(&confirmation);
            CommandResult::Ok(Some(confirmation))
        }
        Err(err) => fail(err),
    }
}

fn handle_reply(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(from) = actor_player(ctx) else {
        return CommandResult::Error("only a player can reply to messages".to_owned());
    };
    let body = ctx.args.join(" ");
    if body.trim().is_empty() {
        return CommandResult::Usage("/reply <message>".to_owned());
    }
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let result = service.lock().chat.reply(from, &body, now_secs());
    match result {
        Ok(message) => {
            let name = player_name(ctx, server, message.to);
            deliver_private_message(server, ctx.actor.name(), message.to, &message.body);
            let confirmation = format!("Message sent to {name}.");
            sink.send_message(&confirmation);
            CommandResult::Ok(Some(confirmation))
        }
        Err(err) => fail(err),
    }
}

fn handle_nick(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(player) = actor_player(ctx) else {
        return CommandResult::Error("only a player can set a nickname".to_owned());
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let Some(nick) = ctx.args.first() else {
        let current = {
            let state = service.lock();
            state.chat.nick(player).map(ToOwned::to_owned)
        };
        let message = current.unwrap_or_else(|| "No nickname set.".to_owned());
        sink.send_message(&message);
        return CommandResult::Ok(Some(message));
    };
    let result = service.lock().chat.set_nick(player, nick);
    match result {
        Ok(nick) if nick.is_empty() => {
            let message = "Nickname cleared.".to_owned();
            sink.send_message(&message);
            CommandResult::Ok(Some(message))
        }
        Ok(nick) => {
            let message = format!("Nickname set to {nick}.");
            sink.send_message(&message);
            CommandResult::Ok(Some(message))
        }
        Err(err) => fail(err),
    }
}

fn handle_afk(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(player) = actor_player(ctx) else {
        return CommandResult::Error("only a player can toggle AFK".to_owned());
    };
    let reason = ctx.args.join(" ");
    let reason = if reason.trim().is_empty() {
        None
    } else {
        Some(reason.as_str())
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let status = service.lock().chat.toggle_afk(player, reason, now_secs());
    let message = match status {
        Some(status) => match status.reason {
            Some(reason) => format!("You are now AFK: {reason}"),
            None => "You are now AFK.".to_owned(),
        },
        None => "You are no longer AFK.".to_owned(),
    };
    sink.send_message(&message);
    CommandResult::Ok(Some(message))
}

fn handle_ignore(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    set_ignore(ctx, server, sink, true)
}

fn handle_unignore(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    set_ignore(ctx, server, sink, false)
}

fn set_ignore(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
    ignored: bool,
) -> CommandResult {
    let Some(player) = actor_player(ctx) else {
        return CommandResult::Error("only a player can manage ignored players".to_owned());
    };
    let Some(name) = ctx.args.first() else {
        return CommandResult::Usage("/ignore <player>".to_owned());
    };
    let Some(target) = resolve_target_id(server, name) else {
        return CommandResult::Error(format!("player not found: {name}"));
    };
    if target == player {
        return CommandResult::Error("cannot ignore yourself".to_owned());
    }
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    service.lock().chat.set_ignore(player, target, ignored);
    let message = format!(
        "{} {name}.",
        if ignored {
            "Ignoring"
        } else {
            "No longer ignoring"
        }
    );
    sink.send_message(&message);
    CommandResult::Ok(Some(message))
}

fn handle_kit(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(player) = actor_player(ctx) else {
        return CommandResult::Error("only a player can claim kits".to_owned());
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let Some(name) = ctx.args.first() else {
        return list_kits(&service, sink);
    };
    let result = service
        .lock()
        .kits
        .claim_kit(player, name, now_secs(), false);
    match result {
        Ok(items) => {
            if let Err(err) = service.save() {
                return fail(err);
            }
            if let Err(error) = grant_kit_items(server, player, &items) {
                return CommandResult::Error(error);
            }
            let message = format!("Claimed kit '{name}'.");
            sink.send_message(&message);
            CommandResult::Ok(Some(message))
        }
        Err(err) => fail(err),
    }
}

fn handle_kits(
    _ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    list_kits(&service, sink)
}

fn list_kits(service: &EssentialsService, sink: &mut dyn MessageSink) -> CommandResult {
    let kits = service.kit_names();
    if kits.is_empty() {
        let message = "No kits available.".to_owned();
        sink.send_message(&message);
        return CommandResult::Ok(Some(message));
    }
    let message = format!("Kits: {}.", kits.join(", "));
    sink.send_message(&message);
    CommandResult::Ok(Some(message))
}

fn handle_delkit(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(name) = ctx.args.first() else {
        return CommandResult::Usage("/delkit <name>".to_owned());
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    match service.delete_kit(name) {
        Ok(entry) => {
            if let Err(err) = service.save() {
                return fail(err);
            }
            let message = format!("Kit '{}' deleted.", entry.name);
            sink.send_message(&message);
            CommandResult::Ok(Some(message))
        }
        Err(err) => fail(err),
    }
}

fn handle_balancetop(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let page = ctx
        .args
        .first()
        .map_or(Ok(1usize), |raw| raw.parse::<usize>());
    let page = match page {
        Ok(page) if page > 0 => page,
        _ => return CommandResult::Error("page must be a positive number".to_owned()),
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let entries = {
        let economy = service.read_economy();
        economy
            .cmd_baltop(page, 10)
            .into_iter()
            .map(|entry| (entry.player, economy.format_money(entry.balance)))
            .collect::<Vec<_>>()
    };
    if entries.is_empty() {
        let message = "No balances recorded.".to_owned();
        sink.send_message(&message);
        return CommandResult::Ok(Some(message));
    }
    let offset = (page - 1) * 10;
    for (index, (player, balance)) in entries.iter().enumerate() {
        let line = format!(
            "{}. {}: {balance}",
            offset + index + 1,
            player_name(ctx, server, *player)
        );
        sink.send_message(&line);
    }
    CommandResult::Ok(None)
}

fn handle_eco(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(raw_action) = ctx.args.first() else {
        return CommandResult::Usage("/eco <give|take|set|reset> <player> [amount]".to_owned());
    };
    let action = match raw_action.to_ascii_lowercase().as_str() {
        "give" => EcoAction::Give,
        "take" => EcoAction::Take,
        "set" => EcoAction::Set,
        "reset" => EcoAction::Reset,
        other => return CommandResult::Error(format!("unknown eco action: {other}")),
    };
    let Some(name) = ctx.args.get(1) else {
        return CommandResult::Usage("/eco <give|take|set|reset> <player> [amount]".to_owned());
    };
    let Some(target) = resolve_target_id(server, name) else {
        return CommandResult::Error(format!("player not found: {name}"));
    };
    let amount = match ctx.args.get(2) {
        Some(raw) => match parse_money_cents(raw) {
            Ok(amount) => Some(amount),
            Err(err) => return fail(err),
        },
        None => None,
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let result = service.write_economy().cmd_eco(action, target, amount);
    match result {
        Ok(balance) => {
            if let Err(err) = service.save() {
                return fail(err);
            }
            let formatted = service.read_economy().format_money(balance);
            let message = format!("Balance of {name} is now {formatted}.");
            sink.send_message(&message);
            CommandResult::Ok(Some(message))
        }
        Err(err) => fail(err),
    }
}

fn handle_heal(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(target) = else_target(ctx, server) else {
        return CommandResult::Error("only a player can be healed".to_owned());
    };
    if let Err(result) = require_others(ctx, server, target, PERMISSION_HEAL_OTHERS) {
        return result;
    }
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    service.lock().moderation.heal(target);
    if let Err(err) = service.save() {
        return fail(err);
    }
    server.with_player(to_sdk_player_id(target), &mut |player| {
        let _ = player.set_health(20.0);
        player.set_food_level(20);
    });
    let message = format!("Healed {}.", target_name(ctx, target));
    sink.send_message(&message);
    CommandResult::Ok(Some(message))
}

fn handle_feed(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(target) = else_target(ctx, server) else {
        return CommandResult::Error("only a player can be fed".to_owned());
    };
    if let Err(result) = require_others(ctx, server, target, PERMISSION_FEED_OTHERS) {
        return result;
    }
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    service.lock().moderation.feed(target);
    if let Err(err) = service.save() {
        return fail(err);
    }
    server.with_player(to_sdk_player_id(target), &mut |player| {
        player.set_food_level(20);
    });
    let message = format!("Fed {}.", target_name(ctx, target));
    sink.send_message(&message);
    CommandResult::Ok(Some(message))
}

fn handle_home(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(player) = ctx.actor.player_id().map(from_sdk_player_id) else {
        return CommandResult::Error("only a player can use homes".to_owned());
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let location = {
        let state = service.lock();
        state
            .homes
            .get_home(player, ctx.args.first().map(String::as_str))
    };
    match location {
        Ok(location) => teleport(server, player, &location, sink, "Teleported home."),
        Err(err) => fail(err),
    }
}

fn handle_sethome(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(player) = ctx.actor.player_id().map(from_sdk_player_id) else {
        return CommandResult::Error("only a player can set a home".to_owned());
    };
    let Some(location) = actor_or_player_location(ctx, server) else {
        return CommandResult::Error("cannot determine your position".to_owned());
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let result = service.lock().homes.set_home(
        player,
        ctx.args.first().map(String::as_str),
        location,
        None,
        now_secs(),
    );
    match result {
        Ok(entry) => {
            if let Err(err) = service.save() {
                return fail(err);
            }
            let message = format!("Home '{}' set.", entry.name);
            sink.send_message(&message);
            CommandResult::Ok(Some(message))
        }
        Err(err) => fail(err),
    }
}

fn handle_delhome(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(player) = ctx.actor.player_id().map(from_sdk_player_id) else {
        return CommandResult::Error("only a player can delete a home".to_owned());
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let result = service
        .lock()
        .homes
        .del_home(player, ctx.args.first().map(String::as_str));
    match result {
        Ok(entry) => {
            if let Err(err) = service.save() {
                return fail(err);
            }
            let message = format!("Home '{}' deleted.", entry.name);
            sink.send_message(&message);
            CommandResult::Ok(Some(message))
        }
        Err(err) => fail(err),
    }
}

fn handle_spawn(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(player) = ctx.actor.player_id().map(from_sdk_player_id) else {
        return CommandResult::Error("only a player can teleport to spawn".to_owned());
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let location = {
        let state = service.lock();
        state.spawns.get_spawn(ctx.args.first().map(String::as_str))
    };
    match location {
        Ok(location) => teleport(server, player, &location, sink, "Teleported to spawn."),
        Err(err) => fail(err),
    }
}

fn handle_setspawn(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(location) = actor_or_player_location(ctx, server) else {
        return CommandResult::Error("cannot determine your position".to_owned());
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let result = service
        .lock()
        .spawns
        .set_spawn(ctx.args.first().map(String::as_str), location);
    match result {
        Ok(group) => {
            if let Err(err) = service.save() {
                return fail(err);
            }
            let message = format!("Spawn '{group}' set.");
            sink.send_message(&message);
            CommandResult::Ok(Some(message))
        }
        Err(err) => fail(err),
    }
}

fn handle_warp(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(player) = ctx.actor.player_id().map(from_sdk_player_id) else {
        return CommandResult::Error("only a player can use warps".to_owned());
    };
    let Some(name) = ctx.args.first() else {
        return CommandResult::Usage("/warp <name>".to_owned());
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let entry = {
        let state = service.lock();
        state.warps.warp_info(name)
    };
    let entry = match entry {
        Ok(entry) => entry,
        Err(err) => return fail(err),
    };
    if !ctx
        .actor
        .has_permission(server.permissions(), &entry.permission_node())
    {
        return CommandResult::Denied(format!("missing permission {}", entry.permission_node()));
    }
    teleport(server, player, &entry.location, sink, "Teleported to warp.")
}

fn handle_setwarp(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(name) = ctx.args.first() else {
        return CommandResult::Usage("/setwarp <name>".to_owned());
    };
    let Some(location) = actor_or_player_location(ctx, server) else {
        return CommandResult::Error("cannot determine your position".to_owned());
    };
    let owner = ctx.actor.player_id().map(from_sdk_player_id);
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let result = service
        .lock()
        .warps
        .set_warp(name, location, owner, now_secs());
    match result {
        Ok(entry) => {
            if let Err(err) = service.save() {
                return fail(err);
            }
            let message = format!("Warp '{}' set.", entry.name);
            sink.send_message(&message);
            CommandResult::Ok(Some(message))
        }
        Err(err) => fail(err),
    }
}

fn handle_delwarp(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(name) = ctx.args.first() else {
        return CommandResult::Usage("/delwarp <name>".to_owned());
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let result = service.lock().warps.del_warp(name);
    match result {
        Ok(entry) => {
            if let Err(err) = service.save() {
                return fail(err);
            }
            let message = format!("Warp '{}' deleted.", entry.name);
            sink.send_message(&message);
            CommandResult::Ok(Some(message))
        }
        Err(err) => fail(err),
    }
}

fn handle_balance(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(target) = else_target(ctx, server) else {
        return CommandResult::Error("specify a player or run this in game".to_owned());
    };
    if let Err(result) = require_others(ctx, server, target, PERMISSION_BALANCE_OTHERS) {
        return result;
    }
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let formatted = {
        let economy = service.read_economy();
        economy.format_money(economy.balance(target))
    };
    let message = format!("{} has {formatted}.", target_name(ctx, target));
    sink.send_message(&message);
    CommandResult::Ok(Some(message))
}

fn handle_pay(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    sink: &mut dyn MessageSink,
) -> CommandResult {
    let Some(sender) = ctx.actor.player_id().map(from_sdk_player_id) else {
        return CommandResult::Error("only a player can send money".to_owned());
    };
    let Some(target_name) = ctx.args.first() else {
        return CommandResult::Usage("/pay <player> <amount>".to_owned());
    };
    let Some(raw_amount) = ctx.args.get(1) else {
        return CommandResult::Usage("/pay <player> <amount>".to_owned());
    };
    let Some(target) = server.player_by_name(target_name) else {
        return CommandResult::Error(format!("player not found: {target_name}"));
    };
    let target = from_sdk_player_id(target);
    let amount = match parse_money_cents(raw_amount) {
        Ok(amount) => amount,
        Err(err) => return fail(err),
    };
    let service = match service_from(server) {
        Ok(service) => service,
        Err(result) => return result,
    };
    let result = {
        let mut economy = service.write_economy();
        economy
            .cmd_pay(sender, target, amount)
            .map(|(sender_balance, _)| (sender_balance, economy.format_money(sender_balance)))
    };
    match result {
        Ok((_, formatted)) => {
            if let Err(err) = service.save() {
                return fail(err);
            }
            let message = format!("Paid {raw_amount} to {target_name}. Balance: {formatted}.");
            sink.send_message(&message);
            CommandResult::Ok(Some(message))
        }
        Err(err) => fail(err),
    }
}

fn service_from(
    server: &dyn ServerContext,
) -> std::result::Result<EssentialsService, CommandResult> {
    match server.services().require::<EssentialsService>() {
        Ok(service) => Ok((*service).clone()),
        Err(err) => Err(CommandResult::Error(err.to_string())),
    }
}

fn load_into<T: DeserializeOwned>(
    dir: &Path,
    file: &str,
    logger: &dyn PluginLogger,
    apply: impl FnOnce(T),
) {
    let path = dir.join(file);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => {
            logger.warn(
                PLUGIN_NAME,
                &format!("unable to read {}: {error}", path.display()),
            );
            return;
        }
    };
    match serde_json::from_str::<T>(&text) {
        Ok(value) => apply(value),
        Err(error) => logger.warn(
            PLUGIN_NAME,
            &format!("ignoring invalid {}: {error}", path.display()),
        ),
    }
}

fn write_state<T: Serialize>(dir: &Path, file: &str, value: &T) -> Result<()> {
    let text = serde_json::to_string_pretty(value).map_err(|error| {
        EssentialsError::Storage(format!("unable to serialize {file}: {error}"))
    })?;
    let path = dir.join(file);
    let temporary = dir.join(format!("{file}.tmp"));
    std::fs::write(&temporary, text).map_err(|error| {
        EssentialsError::Storage(format!("unable to write {}: {error}", path.display()))
    })?;
    std::fs::rename(&temporary, &path).map_err(|error| {
        EssentialsError::Storage(format!("unable to replace {}: {error}", path.display()))
    })
}

fn actor_player(ctx: &CommandContext<'_>) -> Option<PlayerId> {
    ctx.actor.player_id().map(from_sdk_player_id)
}

fn player_location(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
    player: PlayerId,
) -> Option<Location> {
    if ctx.actor.player_id().map(from_sdk_player_id) == Some(player)
        && let Some(location) = ctx.actor.location()
    {
        return Some(from_sdk_location(location));
    }
    let mut found = None;
    server.with_player(to_sdk_player_id(player), &mut |target| {
        found = Some(from_sdk_location(&target.location()));
    });
    found
}

fn player_name(ctx: &CommandContext<'_>, server: &dyn ServerContext, player: PlayerId) -> String {
    if ctx.actor.player_id().map(from_sdk_player_id) == Some(player) {
        return ctx.actor.name().to_owned();
    }
    server
        .online_players()
        .into_iter()
        .find(|reference| from_sdk_player_id(reference.id) == player)
        .map(|reference| reference.name)
        .unwrap_or_else(|| format!("{player:032x}"))
}

fn resolve_target_id(server: &dyn ServerContext, name: &str) -> Option<PlayerId> {
    if let Some(player) = server.player_by_name(name) {
        return Some(from_sdk_player_id(player));
    }
    server
        .offline_player_by_name(name)
        .map(|player| from_sdk_player_id(player.id()))
}

fn resolver_for(
    ctx: &CommandContext<'_>,
    server: &dyn ServerContext,
    nodes: &[&str],
) -> PermissionResolver {
    let mut resolver = PermissionResolver::default();
    for node in nodes {
        if ctx.actor.has_permission(server.permissions(), node) {
            resolver.grant(node);
        }
    }
    resolver
}

fn apply_teleport_outcome(
    server: &mut dyn ServerContext,
    outcome: Result<TeleportOutcome>,
    sink: &mut dyn MessageSink,
    message: &str,
) -> CommandResult {
    match outcome {
        Ok(TeleportOutcome::Executed { player, to, .. }) => {
            teleport(server, player, &to, sink, message)
        }
        Ok(TeleportOutcome::WarmupStarted {
            player,
            destination,
            ..
        }) => teleport(server, player, &destination, sink, message),
        Err(err) => fail(err),
    }
}

struct TopSafeResolver {
    world: String,
    top_y: f64,
}

impl SafeLocationResolver for TopSafeResolver {
    fn resolve_safe(&self, target: &Location) -> Result<Location> {
        Ok(target.clone())
    }

    fn highest_safe_y(&self, world: &str, _x: f64, _z: f64) -> Result<f64> {
        if world.eq_ignore_ascii_case(&self.world) {
            Ok(self.top_y)
        } else {
            Err(EssentialsError::InvalidArgument(format!(
                "unknown world: {world}"
            )))
        }
    }
}

fn to_sdk_game_mode(mode: GameMode) -> SdkGameMode {
    match mode {
        GameMode::Survival => SdkGameMode::Survival,
        GameMode::Creative => SdkGameMode::Creative,
        GameMode::Adventure => SdkGameMode::Adventure,
        GameMode::Spectator => SdkGameMode::Spectator,
    }
}

fn world_name(ctx: &CommandContext<'_>, server: &mut dyn ServerContext) -> Option<String> {
    if let Some(location) = ctx.actor.location() {
        return Some(location.world.as_str().to_owned());
    }
    let player = ctx.actor.player_id()?;
    let mut found = None;
    server.with_player(player, &mut |target| {
        found = Some(target.location().world.as_str().to_owned());
    });
    found
}

fn apply_world_time(server: &mut dyn ServerContext, world: &str, ticks: u64) -> Result<()> {
    let world_id = WorldId::new(world.to_owned())
        .map_err(|error| EssentialsError::InvalidArgument(error.to_string()))?;
    server.with_world(&world_id, &mut |world| {
        world.set_time(ticks as i64);
    });
    Ok(())
}

fn apply_world_weather(
    server: &mut dyn ServerContext,
    world: &str,
    weather: Weather,
) -> Result<()> {
    let world_id = WorldId::new(world.to_owned())
        .map_err(|error| EssentialsError::InvalidArgument(error.to_string()))?;
    let state = match weather {
        Weather::Clear => WeatherState::Clear { duration_ticks: 0 },
        Weather::Rain => WeatherState::Rain { duration_ticks: 0 },
        Weather::Thunder => WeatherState::Thunder { duration_ticks: 0 },
    };
    server.with_world(&world_id, &mut |world| {
        world.set_weather(state);
    });
    Ok(())
}

fn deliver_private_message(
    server: &mut dyn ServerContext,
    sender: &str,
    target: PlayerId,
    body: &str,
) {
    let message = Component::text(format!("[{sender} -> you] {body}"));
    server.with_player(to_sdk_player_id(target), &mut |player| {
        player.send_component(&message);
    });
}

fn open_player_ender_chest(
    server: &mut dyn ServerContext,
    player: PlayerId,
) -> std::result::Result<(), String> {
    let mut opened = false;
    let mut error = None;
    server.with_player(to_sdk_player_id(player), &mut |handle| {
        let inventory = handle.ender_chest().clone();
        match handle.open_inventory(inventory, Component::text("Ender Chest")) {
            Ok(_) => opened = true,
            Err(err) => error = Some(err.to_string()),
        }
    });
    match (opened, error) {
        (_, Some(error)) => Err(error),
        (true, None) => Ok(()),
        (false, None) => Err("player is not online".to_owned()),
    }
}

fn open_player_inventory(
    server: &mut dyn ServerContext,
    viewer: PlayerId,
    target: PlayerId,
) -> std::result::Result<(), String> {
    let mut inventory = None;
    server.with_player(to_sdk_player_id(target), &mut |handle| {
        inventory = Some(handle.inventory().clone());
    });
    let Some(inventory) = inventory else {
        return Err("target is not online".to_owned());
    };
    let mut opened = false;
    let mut error = None;
    server.with_player(to_sdk_player_id(viewer), &mut |handle| match handle
        .open_inventory(inventory.clone(), Component::text("Inventory"))
    {
        Ok(_) => opened = true,
        Err(err) => error = Some(err.to_string()),
    });
    match (opened, error) {
        (_, Some(error)) => Err(error),
        (true, None) => Ok(()),
        (false, None) => Err("player is not online".to_owned()),
    }
}

fn grant_kit_items(
    server: &mut dyn ServerContext,
    player: PlayerId,
    items: &[KitItem],
) -> std::result::Result<(), String> {
    let mut granted = false;
    let mut error = None;
    server.with_player(to_sdk_player_id(player), &mut |handle| {
        for item in items {
            let material = match MaterialId::parse(&item.material) {
                Ok(material) => material,
                Err(err) => {
                    error = Some(err.to_string());
                    return;
                }
            };
            let mut remaining = item.amount;
            while remaining > 0 {
                let amount = remaining.min(u32::from(MAX_STACK_SIZE)) as u8;
                let Ok(stack) = SdkItemStack::new(material.clone(), amount) else {
                    error = Some(format!("invalid item amount: {amount}"));
                    return;
                };
                let _ = handle.inventory_mut().add_item(stack, MAX_STACK_SIZE);
                remaining -= u32::from(amount);
            }
        }
        granted = true;
    });
    match (granted, error) {
        (_, Some(error)) => Err(error),
        (true, None) => Ok(()),
        (false, None) => Err("player is not online".to_owned()),
    }
}

fn parse_duration_secs(raw: &str) -> Result<u64> {
    let value = raw.trim().to_ascii_lowercase();
    if value.is_empty() {
        return Err(EssentialsError::InvalidArgument(
            "duration must not be empty".to_owned(),
        ));
    }
    let (number, multiplier) = match value.chars().last() {
        Some('s') => (&value[..value.len() - 1], 1),
        Some('m') => (&value[..value.len() - 1], 60),
        Some('h') => (&value[..value.len() - 1], 3_600),
        Some('d') => (&value[..value.len() - 1], 86_400),
        Some('w') => (&value[..value.len() - 1], 604_800),
        _ => (value.as_str(), 1),
    };
    let amount = number
        .parse::<u64>()
        .map_err(|_| EssentialsError::InvalidArgument(format!("invalid duration: {raw}")))?;
    amount
        .checked_mul(multiplier)
        .filter(|secs| *secs > 0)
        .ok_or_else(|| EssentialsError::InvalidArgument(format!("invalid duration: {raw}")))
}

fn speed_label(kind: SpeedKind) -> &'static str {
    match kind {
        SpeedKind::Walk => "walk",
        SpeedKind::Fly => "fly",
    }
}

fn else_target(ctx: &CommandContext<'_>, server: &dyn ServerContext) -> Option<PlayerId> {
    match ctx.args.first() {
        Some(name) => server.player_by_name(name).map(from_sdk_player_id),
        None => ctx.actor.player_id().map(from_sdk_player_id),
    }
}

fn require_others(
    ctx: &CommandContext<'_>,
    server: &dyn ServerContext,
    target: PlayerId,
    node: &str,
) -> std::result::Result<(), CommandResult> {
    let actor = ctx.actor.player_id().map(from_sdk_player_id);
    if actor == Some(target) || ctx.actor.is_console() {
        return Ok(());
    }
    if ctx.actor.has_permission(server.permissions(), node) {
        Ok(())
    } else {
        Err(CommandResult::Denied(format!("missing permission {node}")))
    }
}

fn target_name(ctx: &CommandContext<'_>, target: PlayerId) -> String {
    if ctx.actor.player_id().map(from_sdk_player_id) == Some(target) {
        return ctx.actor.name().to_owned();
    }
    ctx.args
        .first()
        .cloned()
        .unwrap_or_else(|| target.to_string())
}

fn teleport(
    server: &mut dyn ServerContext,
    player: PlayerId,
    location: &Location,
    sink: &mut dyn MessageSink,
    message: &str,
) -> CommandResult {
    if !move_player(server, player, location) {
        return CommandResult::Error("player is not online".to_owned());
    }
    sink.send_message(message);
    CommandResult::Ok(Some(message.to_owned()))
}

fn move_player(server: &mut dyn ServerContext, player: PlayerId, location: &Location) -> bool {
    let Ok(destination) = to_sdk_location(location) else {
        return false;
    };
    let owner = match service_from(server) {
        Ok(service) => service.lock().effect_owner.clone(),
        Err(_) => None,
    };
    let mut origin = None;
    let mut teleported = false;
    server.with_player(to_sdk_player_id(player), &mut |target| {
        origin = Some(from_sdk_location(&target.location()));
        teleported = target.teleport(destination.clone()).is_ok();
    });
    if teleported && let Some(origin) = origin.as_ref() {
        let host = server.effect_host();
        emit_teleport_effects_with(host, owner.as_ref(), player, origin, location);
    }
    teleported
}

fn teleport_particle() -> Particle {
    Particle::new(
        NamespacedKey::from_static("minecraft", "portal"),
        16,
        0.2,
        0.2,
        0.2,
        0.05,
    )
}

fn teleport_sound() -> Sound {
    Sound {
        key: NamespacedKey::from_static("minecraft", "entity.enderman.teleport"),
        category: SoundCategory::Master,
        volume: 1.0,
        pitch: 1.0,
    }
}

fn emit_teleport_effects_with(
    host: Option<&mut dyn EffectHost>,
    owner: Option<&EffectOwner>,
    player: PlayerId,
    origin: &Location,
    destination: &Location,
) {
    let (Some(host), Some(owner)) = (host, owner) else {
        return;
    };
    let particle = teleport_particle();
    if let Ok(location) = to_sdk_location(origin) {
        let _ = host.spawn_particle(owner, &location, &particle);
    }
    if let Ok(location) = to_sdk_location(destination) {
        let _ = host.spawn_particle(owner, &location, &particle);
    }
    let _ = host.play_sound(owner, to_sdk_player_id(player), &teleport_sound());
}

fn actor_or_player_location(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
) -> Option<Location> {
    if let Some(location) = ctx.actor.location() {
        return Some(from_sdk_location(location));
    }
    let player = ctx.actor.player_id()?;
    player_location(ctx, server, from_sdk_player_id(player))
}

fn from_sdk_location(location: &SdkLocation) -> Location {
    Location {
        world: location.world.as_str().to_owned(),
        x: location.x,
        y: location.y,
        z: location.z,
        yaw: location.yaw,
        pitch: location.pitch,
    }
}

fn to_sdk_location(location: &Location) -> Result<SdkLocation> {
    let world = WorldId::new(location.world.clone())
        .map_err(|err| EssentialsError::InvalidArgument(err.to_string()))?;
    Ok(SdkLocation::new(
        world,
        location.x,
        location.y,
        location.z,
        location.yaw,
        location.pitch,
    ))
}

fn parse_money_cents(raw: &str) -> Result<MoneyCents> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(EssentialsError::InvalidArgument(
            "amount must not be empty".to_owned(),
        ));
    }
    let (negative, body) = match trimmed.strip_prefix('-') {
        Some(body) => (true, body),
        None => (false, trimmed),
    };
    let (whole, fraction) = match body.split_once('.') {
        Some((whole, fraction)) => (whole, fraction),
        None => (body, ""),
    };
    if (whole.is_empty() && fraction.is_empty())
        || !whole.chars().all(|c| c.is_ascii_digit())
        || !fraction.chars().all(|c| c.is_ascii_digit())
        || fraction.len() > 2
    {
        return Err(EssentialsError::InvalidArgument(format!(
            "invalid amount: {raw}"
        )));
    }
    let whole: MoneyCents = if whole.is_empty() {
        0
    } else {
        whole
            .parse()
            .map_err(|_| EssentialsError::InvalidArgument(format!("invalid amount: {raw}")))?
    };
    let fraction: MoneyCents = match fraction.len() {
        0 => 0,
        1 => {
            fraction
                .parse::<MoneyCents>()
                .map_err(|_| EssentialsError::InvalidArgument(format!("invalid amount: {raw}")))?
                * 10
        }
        _ => fraction
            .parse::<MoneyCents>()
            .map_err(|_| EssentialsError::InvalidArgument(format!("invalid amount: {raw}")))?,
    };
    let cents = whole
        .checked_mul(100)
        .and_then(|value| value.checked_add(fraction))
        .ok_or_else(|| EssentialsError::InvalidArgument(format!("amount too large: {raw}")))?;
    Ok(if negative { -cents } else { cents })
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn fail(err: EssentialsError) -> CommandResult {
    CommandResult::Error(err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sunrise_plugin_sdk::effect::{EffectEngine, EffectPacket};
    use sunrise_plugin_sdk::live_host::LiveServerHost;
    use sunrise_plugin_sdk::manager::PluginManager;

    #[test]
    fn the_plugin_declares_the_v50_api() {
        let plugin = EssentialsPlugin::new();
        let meta = plugin.meta();
        assert_eq!(meta.name, PLUGIN_NAME);
        assert_eq!(meta.api_version, Some(ApiVersion::new(8, 0)));
    }

    #[test]
    fn teleport_effects_use_the_effect_host_and_generation_owner() -> SdkResult<()> {
        let mut host = LiveServerHost::new();
        let owner = host.plugin_context(PLUGIN_NAME).effect_owner();
        let origin = Location::new("world", 0.0, 64.0, 0.0);
        let destination = Location::new("world", 8.0, 70.0, -4.0);
        let mut effects = EffectEngine::new();

        emit_teleport_effects_with(
            Some(&mut effects),
            Some(&owner),
            7,
            &origin,
            &destination,
        );

        let packets = effects.packets();
        assert_eq!(packets.len(), 3);
        assert!(matches!(packets[0], EffectPacket::Particle { .. }));
        assert!(matches!(packets[1], EffectPacket::Particle { .. }));
        assert!(matches!(
            &packets[2],
            EffectPacket::Sound { player, .. } if *player == to_sdk_player_id(7)
        ));
        assert!(packets.iter().all(|packet| packet.owner() == PLUGIN_NAME));

        assert_eq!(effects.cleanup_plugin_direct(PLUGIN_NAME), 3);
        assert!(EffectHost::play_sound(
            &mut effects,
            &owner,
            to_sdk_player_id(7),
            &teleport_sound(),
        )
        .is_err());
        let reloaded = host.plugin_context(PLUGIN_NAME).effect_owner();
        assert!(reloaded.generation() > owner.generation());
        assert!(EffectHost::play_sound(
            &mut effects,
            &reloaded,
            to_sdk_player_id(7),
            &teleport_sound(),
        )
        .is_ok());
        Ok(())
    }

    #[test]
    fn teleport_effects_fall_back_when_effect_host_is_missing() {
        let origin = Location::new("world", 0.0, 64.0, 0.0);
        let destination = Location::new("world", 1.0, 64.0, 1.0);
        emit_teleport_effects_with(None, None, 1, &origin, &destination);

        let mut host = LiveServerHost::new();
        assert!(server_effect_host_is_none(&mut host));
        let owner = host.plugin_context(PLUGIN_NAME).effect_owner();
        emit_teleport_effects_with(None, Some(&owner), 1, &origin, &destination);
    }

    fn server_effect_host_is_none(host: &mut LiveServerHost) -> bool {
        host.effect_host().is_none()
    }

    #[test]
    fn plugin_clears_owned_effect_owner_on_disable_and_reload() -> SdkResult<()> {
        let data_dir = tempfile::tempdir().expect("temporary data directory");
        let mut host = LiveServerHost::new();
        host.server_mut().set_data_dir(data_dir.path());
        let mut manager = PluginManager::new();
        manager.register(Box::new(EssentialsPlugin::new()))?;
        manager.enable_all(&mut host)?;
        let service = host.services().require::<EssentialsService>()?.clone();
        assert!(service.lock().effect_owner.is_none());
        let owner = host.plugin_context("probe").effect_owner();
        service.lock().effect_owner = Some(owner);
        assert!(service.lock().effect_owner.is_some());

        manager.disable_all(&mut host)?;
        assert!(service.lock().effect_owner.is_none());

        let mut manager = PluginManager::new();
        manager.register(Box::new(EssentialsPlugin::new()))?;
        manager.enable_all(&mut host)?;
        let reloaded = host.services().require::<EssentialsService>()?.clone();
        assert!(reloaded.lock().effect_owner.is_none());
        manager.disable_all(&mut host)?;
        Ok(())
    }
}
