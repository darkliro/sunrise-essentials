//! `sunrise-plugin-sdk` v3.3.0 plugin surface for the Essentials engine.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard};

use sunrise_plugin_sdk::actor::MessageSink;
use sunrise_plugin_sdk::command::{ArgSpec, CommandContext, CommandHandler, CommandSpec};
use sunrise_plugin_sdk::error::SdkResult;
use sunrise_plugin_sdk::event::EventPriority;
use sunrise_plugin_sdk::events::player::{PlayerJoinEvent, PlayerQuitEvent};
use sunrise_plugin_sdk::identity::{PlayerId as SdkPlayerId, WorldId};
use sunrise_plugin_sdk::manager::{Plugin, PluginContext};
use sunrise_plugin_sdk::plugin::{CommandResult, PluginMeta};
use sunrise_plugin_sdk::server::ServerContext;
use sunrise_plugin_sdk::spatial::Location as SdkLocation;

use crate::economy::EconomyLedger;
use crate::homes::HomeStore;
use crate::moderation::ModerationService;
use crate::spawn::SpawnStore;
use crate::warps::WarpStore;
use crate::{
    EssentialsError, Location, MoneyCents, PlayerId, Result, from_sdk_player_id, to_sdk_player_id,
};

pub const PLUGIN_NAME: &str = "sunrise-essentials";
pub const VAULT_SOFT_DEPENDENCY: &str = "sunrise-vault";

const PERMISSION_HEAL_OTHERS: &str = "essentials.heal.others";
const PERMISSION_FEED_OTHERS: &str = "essentials.feed.others";
const PERMISSION_BALANCE_OTHERS: &str = "essentials.balance.others";

#[derive(Debug, Default)]
struct EssentialsState {
    economy: EconomyLedger,
    homes: HomeStore,
    warps: WarpStore,
    spawns: SpawnStore,
    moderation: ModerationService,
    online: BTreeSet<PlayerId>,
    joins: u64,
    quits: u64,
}

/// Shared Essentials core state exposed to other plugins through the service registry.
#[derive(Clone, Debug, Default)]
pub struct EssentialsService {
    state: Arc<Mutex<EssentialsState>>,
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

    pub fn balance(&self, player: PlayerId) -> MoneyCents {
        self.lock().economy.balance(player)
    }

    pub fn deposit(&self, player: PlayerId, amount: MoneyCents) -> Result<MoneyCents> {
        self.lock().economy.deposit(player, amount)
    }

    pub fn withdraw(&self, player: PlayerId, amount: MoneyCents) -> Result<MoneyCents> {
        self.lock().economy.withdraw(player, amount)
    }

    pub fn home_count(&self, player: PlayerId) -> usize {
        self.lock().homes.home_count(player)
    }

    pub fn warp_names(&self) -> Vec<String> {
        self.lock().warps.list_warps()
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
        state.economy.create_account(player);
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
        let mut meta = PluginMeta::new(PLUGIN_NAME, env!("CARGO_PKG_VERSION"));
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
        ctx.register_service(Arc::new(self.service.clone()))?;

        let join_service = self.service.clone();
        ctx.subscribe::<PlayerJoinEvent>(EventPriority::Normal, move |event, _server| {
            join_service.on_join(event.player);
        });

        let quit_service = self.service.clone();
        ctx.subscribe::<PlayerQuitEvent>(EventPriority::Normal, move |event, _server| {
            quit_service.on_quit(event.player);
        });

        register_core_commands(ctx)
    }

    fn on_disable(&mut self, _ctx: &mut PluginContext<'_>) -> SdkResult<()> {
        let mut state = self.service.lock();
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
    Ok(())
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
        let state = service.lock();
        state.economy.format_money(state.economy.balance(target))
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
        let mut state = service.lock();
        let result = state.economy.cmd_pay(sender, target, amount);
        result
            .map(|(sender_balance, _)| (sender_balance, state.economy.format_money(sender_balance)))
    };
    match result {
        Ok((_, formatted)) => {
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
    let destination = match to_sdk_location(location) {
        Ok(destination) => destination,
        Err(err) => return fail(err),
    };
    let mut teleported = false;
    let mut error = None;
    server.with_player(to_sdk_player_id(player), &mut |target| match target
        .teleport(destination.clone())
    {
        Ok(()) => teleported = true,
        Err(err) => error = Some(err.to_string()),
    });
    if let Some(error) = error {
        return CommandResult::Error(error);
    }
    if !teleported {
        return CommandResult::Error("player is not online".to_owned());
    }
    sink.send_message(message);
    CommandResult::Ok(Some(message.to_owned()))
}

fn actor_or_player_location(
    ctx: &CommandContext<'_>,
    server: &mut dyn ServerContext,
) -> Option<Location> {
    if let Some(location) = ctx.actor.location() {
        return Some(from_sdk_location(location));
    }
    let player = ctx.actor.player_id()?;
    let mut found = None;
    server.with_player(player, &mut |target| {
        found = Some(from_sdk_location(&target.location()));
    });
    found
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
