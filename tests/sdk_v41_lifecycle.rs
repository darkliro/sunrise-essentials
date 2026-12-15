//! End-to-end lifecycle test for `sunrise-essentials` as a `sunrise-plugin-sdk` plugin.

use sunrise_essentials::kits::KitDelay;
use sunrise_essentials::kits::KitItem;
use sunrise_essentials::sdk_plugin::{
    AUTOSAVE_INTERVAL_TICKS, EssentialsPlugin, EssentialsService,
};
use sunrise_plugin_sdk::actor::{CommandActor, VecMessageSink};
use sunrise_plugin_sdk::error::SdkResult;
use sunrise_plugin_sdk::event::dispatch_event_observe;
use sunrise_plugin_sdk::events::player::{PlayerJoinEvent, PlayerQuitEvent};
use sunrise_plugin_sdk::identity::{PlayerId, PlayerRef, WorldId};
use sunrise_plugin_sdk::live_host::LiveServerHost;
use sunrise_plugin_sdk::manager::{PluginManager, PluginState};
use sunrise_plugin_sdk::player::{MockPlayer, Player};
use sunrise_plugin_sdk::plugin::CommandResult;
use sunrise_plugin_sdk::spatial::Location;
use sunrise_plugin_sdk::world::MockWorld;
use sunrise_plugin_sdk::world_services::GameMode;

const COMMAND_COUNT: usize = 58;

fn dispatch(
    host: &mut LiveServerHost,
    actor: &CommandActor,
    line: &str,
) -> (SdkResult<CommandResult>, Vec<String>) {
    let dispatcher = std::mem::take(host.commands_mut());
    let mut sink = VecMessageSink::new();
    let result = dispatcher.dispatch(actor, host, line, &mut sink);
    *host.commands_mut() = dispatcher;
    (result, sink.messages().to_vec())
}

#[test]
fn essentials_plugin_boots_serves_commands_and_tears_down() -> SdkResult<()> {
    let world = WorldId::new("overworld")?;
    let player = PlayerId::new(0x1234_5678_9abc_def0_1234_5678_9abc_def0);
    let other = PlayerId::new(0x0fed_cba9_8765_4321_0fed_cba9_8765_4321);
    let spawn = Location::at(world.clone(), 0.0, 64.0, 0.0);

    let data_dir = tempfile::tempdir().expect("temporary data directory");
    let mut host = LiveServerHost::new();
    host.server_mut().set_data_dir(data_dir.path());
    host.server_mut()
        .add_player(MockPlayer::new(player, "Steve", spawn.clone()));
    host.server_mut()
        .add_player(MockPlayer::new(other, "Alex", spawn.clone()));

    let mut manager = PluginManager::new();
    manager.register(Box::new(EssentialsPlugin::new()))?;
    let enabled = manager.enable_all(&mut host)?;
    assert_eq!(enabled, vec!["sunrise-essentials"]);
    assert_eq!(
        manager.state("sunrise-essentials"),
        Some(&PluginState::Enabled)
    );
    assert_eq!(host.commands().command_count(), COMMAND_COUNT);
    assert!(host.services().contains::<EssentialsService>());

    let service = host.services().require::<EssentialsService>()?;
    let actor = CommandActor::player(PlayerRef::new(player, "Steve"), Some(spawn.clone()));

    let (result, messages) = dispatch(&mut host, &actor, "/balance");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    assert_eq!(messages, vec!["Steve has $0.00.".to_owned()]);

    assert!(service.deposit(player.as_u128(), 5000).is_ok());
    let (result, messages) = dispatch(&mut host, &actor, "/pay Alex 10.50");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    assert_eq!(
        messages,
        vec!["Paid 10.50 to Alex. Balance: $39.50.".to_owned()]
    );
    assert_eq!(service.balance(player.as_u128()), 3_950);
    assert_eq!(service.balance(other.as_u128()), 1_050);

    let (result, _) = dispatch(&mut host, &actor, "/sethome base");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    assert_eq!(service.home_count(player.as_u128()), 1);
    let (result, messages) = dispatch(&mut host, &actor, "/home base");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    assert_eq!(messages, vec!["Teleported home.".to_owned()]);

    let (result, _) = dispatch(&mut host, &actor, "/setspawn");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, messages) = dispatch(&mut host, &actor, "/spawn");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    assert_eq!(messages, vec!["Teleported to spawn.".to_owned()]);

    let (result, _) = dispatch(&mut host, &actor, "/setwarp shop");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    assert_eq!(service.warp_names(), vec!["shop".to_owned()]);
    let (result, messages) = dispatch(&mut host, &actor, "/warp shop");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    assert_eq!(messages, vec!["Teleported to warp.".to_owned()]);

    let (result, _) = dispatch(&mut host, &actor, "/heal");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, _) = dispatch(&mut host, &actor, "/feed");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));

    dispatch_event_observe(
        &mut host,
        &mut PlayerJoinEvent {
            player,
            join_message: None,
        },
    )?;
    dispatch_event_observe(
        &mut host,
        &mut PlayerQuitEvent {
            player,
            quit_message: None,
        },
    )?;
    assert_eq!(service.join_count(), 1);
    assert_eq!(service.quit_count(), 1);
    assert_eq!(service.online_count(), 0);

    manager.disable_all(&mut host)?;
    assert_eq!(
        manager.state("sunrise-essentials"),
        Some(&PluginState::Disabled)
    );
    assert_eq!(host.commands().command_count(), 0);
    assert_eq!(host.event_bus().listener_count_for::<PlayerJoinEvent>(), 0);
    assert_eq!(host.event_bus().listener_count_for::<PlayerQuitEvent>(), 0);
    assert!(!host.services().contains::<EssentialsService>());
    assert!(host.folia().folia_handle().is_empty());
    Ok(())
}

#[test]
fn exposed_engine_commands_respond_through_the_sdk() -> SdkResult<()> {
    let world = WorldId::new("overworld")?;
    let player = PlayerId::new(0x1111_2222_3333_4444_5555_6666_7777_8888);
    let other = PlayerId::new(0x9999_aaaa_bbbb_cccc_dddd_eeee_ffff_0000);
    let spawn = Location::at(world.clone(), 0.0, 64.0, 0.0);

    let data_dir = tempfile::tempdir().expect("temporary data directory");
    let mut host = LiveServerHost::new();
    host.server_mut().set_data_dir(data_dir.path());
    host.server_mut()
        .add_player(MockPlayer::new(player, "Steve", spawn.clone()));
    host.server_mut()
        .add_player(MockPlayer::new(other, "Alex", spawn.clone()));

    host.server_mut().add_world(MockWorld::new(world.clone()));

    let mut manager = PluginManager::new();
    manager.register(Box::new(EssentialsPlugin::new()))?;
    manager.enable_all(&mut host)?;
    let service = host.services().require::<EssentialsService>()?.clone();

    let actor = CommandActor::player(PlayerRef::new(player, "Steve"), Some(spawn.clone()));
    let other_actor = CommandActor::player(PlayerRef::new(other, "Alex"), Some(spawn.clone()));

    let (result, _) = dispatch(&mut host, &actor, "/fly");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    assert!(
        host.server()
            .mock_player(player)
            .expect("player")
            .is_flying()
    );
    let (result, _) = dispatch(&mut host, &actor, "/god");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, _) = dispatch(&mut host, &actor, "/vanish");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));

    let (result, _) = dispatch(&mut host, &actor, "/gamemode creative");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    assert_eq!(
        host.server()
            .mock_player(player)
            .expect("player")
            .game_mode(),
        GameMode::Creative
    );
    let (result, _) = dispatch(&mut host, &actor, "/speed 0.5");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, _) = dispatch(&mut host, &actor, "/time day");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, _) = dispatch(&mut host, &actor, "/weather rain");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));

    let (result, _) = dispatch(&mut host, &actor, "/nick GoldenSteve");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, _) = dispatch(&mut host, &actor, "/msg Alex hello there");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    assert!(
        host.server()
            .mock_player(other)
            .expect("player")
            .sent_components()
            .iter()
            .any(|component| component.to_plain_text().contains("hello there"))
    );
    let (result, _) = dispatch(&mut host, &other_actor, "/reply hi Steve");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, _) = dispatch(&mut host, &actor, "/afk building");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));

    let (result, _) = dispatch(&mut host, &actor, "/motd set Welcome to Sunrise");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, messages) = dispatch(&mut host, &actor, "/motd");
    assert!(matches!(result, Ok(CommandResult::Ok(None))));
    assert_eq!(messages, vec!["Welcome to Sunrise".to_owned()]);
    let (result, _) = dispatch(&mut host, &actor, "/rules set Be nice");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, _) = dispatch(&mut host, &actor, "/broadcast server restart in 5");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));

    let (result, _) = dispatch(&mut host, &actor, "/invsee Alex");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, _) = dispatch(&mut host, &actor, "/workbench");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, _) = dispatch(&mut host, &actor, "/enderchest");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));

    let (result, _) = dispatch(&mut host, &actor, "/tpa Alex");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, _) = dispatch(&mut host, &other_actor, "/tpaccept");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, _) = dispatch(&mut host, &actor, "/back");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, _) = dispatch(&mut host, &actor, "/top");
    assert!(
        matches!(result, Ok(CommandResult::Ok(Some(_)))),
        "/top returned {result:?}"
    );

    service
        .create_kit(
            "starter",
            KitDelay::NoCooldown,
            vec![KitItem::new("stone", 3)],
        )
        .expect("create kit");
    let (result, _) = dispatch(&mut host, &actor, "/kit starter");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, messages) = dispatch(&mut host, &actor, "/kits");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    assert_eq!(messages, vec!["Kits: starter.".to_owned()]);

    assert!(service.deposit(player.as_u128(), 5000).is_ok());
    let (result, _) = dispatch(&mut host, &actor, "/balancetop");
    assert!(matches!(result, Ok(CommandResult::Ok(None))));
    let (result, _) = dispatch(&mut host, &actor, "/eco give Alex 5");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    assert_eq!(service.balance(other.as_u128()), 500);

    let (result, _) = dispatch(&mut host, &actor, "/mute Alex 10m spam");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, _) = dispatch(&mut host, &actor, "/unmute Alex");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, _) = dispatch(&mut host, &actor, "/tempban Alex 1h griefing");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, _) = dispatch(&mut host, &actor, "/unban Alex");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, _) = dispatch(&mut host, &actor, "/delkit starter");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));

    manager.disable_all(&mut host)?;
    Ok(())
}

#[test]
fn homes_warps_and_economy_survive_disable_and_re_enable() -> SdkResult<()> {
    let world = WorldId::new("overworld")?;
    let player = PlayerId::new(0x1212_3434_5656_7878_9a9a_bcbc_dede_f0f0);
    let spawn = Location::at(world.clone(), 12.5, 70.0, -8.5);

    let data_dir = tempfile::tempdir().expect("temporary data directory");
    let mut host = LiveServerHost::new();
    host.server_mut().set_data_dir(data_dir.path());
    host.server_mut()
        .add_player(MockPlayer::new(player, "Steve", spawn.clone()));

    let mut manager = PluginManager::new();
    manager.register(Box::new(EssentialsPlugin::new()))?;
    manager.enable_all(&mut host)?;
    let service = host.services().require::<EssentialsService>()?.clone();
    let actor = CommandActor::player(PlayerRef::new(player, "Steve"), Some(spawn.clone()));

    let (result, _) = dispatch(&mut host, &actor, "/sethome base");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, _) = dispatch(&mut host, &actor, "/setwarp shop");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, _) = dispatch(&mut host, &actor, "/eco give Steve 250");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    assert_eq!(service.home_count(player.as_u128()), 1);
    assert_eq!(service.balance(player.as_u128()), 25000);

    manager.disable_all(&mut host)?;
    assert!(host.commands().command_count() == 0);
    assert!(
        data_dir
            .path()
            .join("sunrise-essentials")
            .join("homes.json")
            .exists()
    );
    assert!(
        data_dir
            .path()
            .join("sunrise-essentials")
            .join("warps.json")
            .exists()
    );
    assert!(
        data_dir
            .path()
            .join("sunrise-essentials")
            .join("economy.json")
            .exists()
    );
    assert!(
        data_dir
            .path()
            .join("sunrise-essentials")
            .join("config.json")
            .exists()
    );

    let mut manager = PluginManager::new();
    manager.register(Box::new(EssentialsPlugin::new()))?;
    let enabled = manager.enable_all(&mut host)?;
    assert_eq!(enabled, vec!["sunrise-essentials"]);
    let restored = host.services().require::<EssentialsService>()?.clone();
    assert_eq!(restored.home_count(player.as_u128()), 1);
    assert_eq!(restored.balance(player.as_u128()), 25000);
    assert_eq!(restored.warp_names(), vec!["shop".to_owned()]);

    let (result, messages) = dispatch(&mut host, &actor, "/home base");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    assert_eq!(messages, vec!["Teleported home.".to_owned()]);
    let (result, _) = dispatch(&mut host, &actor, "/warp shop");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));

    manager.disable_all(&mut host)?;
    Ok(())
}

#[test]
fn moderation_and_kits_survive_disable_and_re_enable() -> SdkResult<()> {
    let world = WorldId::new("overworld")?;
    let player = PlayerId::new(0x2222_4444_6666_8888_aaaa_cccc_eeee_0000);
    let other = PlayerId::new(0x1357_9bdf_2468_ace0_1111_2222_3333_4444);
    let spawn = Location::at(world, 0.0, 64.0, 0.0);

    let data_dir = tempfile::tempdir().expect("temporary data directory");
    let mut host = LiveServerHost::new();
    host.server_mut().set_data_dir(data_dir.path());
    host.server_mut()
        .add_player(MockPlayer::new(player, "Steve", spawn.clone()));
    host.server_mut()
        .add_player(MockPlayer::new(other, "Alex", spawn.clone()));

    let mut manager = PluginManager::new();
    manager.register(Box::new(EssentialsPlugin::new()))?;
    manager.enable_all(&mut host)?;
    let service = host.services().require::<EssentialsService>()?.clone();
    let actor = CommandActor::player(PlayerRef::new(player, "Steve"), Some(spawn.clone()));

    service
        .create_kit(
            "starter",
            KitDelay::CooldownSecs(300),
            vec![KitItem::new("stone_sword", 1)],
        )
        .expect("create kit");
    let (result, _) = dispatch(&mut host, &actor, "/kit starter");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, _) = dispatch(&mut host, &actor, "/mute Alex 10m spam");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let (result, _) = dispatch(&mut host, &actor, "/tempban Alex 1h griefing");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));

    manager.disable_all(&mut host)?;
    let plugin_dir = data_dir.path().join("sunrise-essentials");
    assert!(plugin_dir.join("moderation.json").exists());
    assert!(plugin_dir.join("kits.json").exists());

    let mut manager = PluginManager::new();
    manager.register(Box::new(EssentialsPlugin::new()))?;
    manager.enable_all(&mut host)?;
    let restored = host.services().require::<EssentialsService>()?.clone();
    assert_eq!(restored.kit_names(), vec!["starter".to_owned()]);

    let (result, _) = dispatch(&mut host, &actor, "/kit starter");
    assert!(
        matches!(result, Ok(CommandResult::Error(ref message)) if message.contains("cooldown")),
        "kit cooldown should survive reload: {result:?}"
    );
    let (result, _) = dispatch(&mut host, &actor, "/unmute Alex");
    assert!(
        matches!(result, Ok(CommandResult::Ok(Some(_)))),
        "mute should survive reload: {result:?}"
    );
    let (result, _) = dispatch(&mut host, &actor, "/unban Alex");
    assert!(
        matches!(result, Ok(CommandResult::Ok(Some(_)))),
        "ban should survive reload: {result:?}"
    );

    manager.disable_all(&mut host)?;
    Ok(())
}

#[test]
fn quit_event_flushes_dirty_state() -> SdkResult<()> {
    let data_dir = tempfile::tempdir().expect("temporary data directory");
    let mut host = LiveServerHost::new();
    host.server_mut().set_data_dir(data_dir.path());

    let mut manager = PluginManager::new();
    manager.register(Box::new(EssentialsPlugin::new()))?;
    manager.enable_all(&mut host)?;
    let service = host.services().require::<EssentialsService>()?.clone();
    service
        .create_kit(
            "quitkit",
            KitDelay::NoCooldown,
            vec![KitItem::new("stone", 1)],
        )
        .expect("create kit");
    let kits_path = data_dir
        .path()
        .join("sunrise-essentials")
        .join("kits.json");
    assert!(!kits_path.exists());

    let player = PlayerId::new(0x5555_6666_7777_8888_9999_aaaa_bbbb_cccc);
    dispatch_event_observe(
        &mut host,
        &mut PlayerQuitEvent {
            player,
            quit_message: None,
        },
    )?;
    assert!(kits_path.exists());
    let contents = std::fs::read_to_string(&kits_path).expect("kits file readable");
    assert!(contents.contains("quitkit"));

    manager.disable_all(&mut host)?;
    Ok(())
}

#[test]
fn periodic_autosave_flushes_dirty_state_and_stops_on_disable() -> SdkResult<()> {
    let data_dir = tempfile::tempdir().expect("temporary data directory");
    let mut host = LiveServerHost::new();
    host.server_mut().set_data_dir(data_dir.path());

    let mut manager = PluginManager::new();
    manager.register(Box::new(EssentialsPlugin::new()))?;
    manager.enable_all(&mut host)?;
    let service = host.services().require::<EssentialsService>()?.clone();
    service
        .create_kit(
            "autokit",
            KitDelay::NoCooldown,
            vec![KitItem::new("dirt", 1)],
        )
        .expect("create kit");
    let kits_path = data_dir
        .path()
        .join("sunrise-essentials")
        .join("kits.json");
    assert!(!kits_path.exists());

    host.advance_folia(AUTOSAVE_INTERVAL_TICKS);
    assert!(kits_path.exists());
    let contents = std::fs::read_to_string(&kits_path).expect("kits file readable");
    assert!(contents.contains("autokit"));

    manager.disable_all(&mut host)?;
    std::fs::remove_file(&kits_path).expect("remove saved kits");
    host.advance_folia(AUTOSAVE_INTERVAL_TICKS);
    assert!(!kits_path.exists());
    Ok(())
}

#[test]
fn fresh_data_dir_boots_without_persisted_files() -> SdkResult<()> {
    let world = WorldId::new("overworld")?;
    let player = PlayerId::new(0xaaaa_bbbb_cccc_dddd_eeee_ffff_0000_1111);
    let spawn = Location::at(world, 0.0, 64.0, 0.0);

    let data_dir = tempfile::tempdir().expect("temporary data directory");
    let mut host = LiveServerHost::new();
    host.server_mut().set_data_dir(data_dir.path());
    host.server_mut()
        .add_player(MockPlayer::new(player, "Steve", spawn.clone()));

    let mut manager = PluginManager::new();
    manager.register(Box::new(EssentialsPlugin::new()))?;
    let enabled = manager.enable_all(&mut host)?;
    assert_eq!(enabled, vec!["sunrise-essentials"]);
    let service = host.services().require::<EssentialsService>()?.clone();
    assert_eq!(service.home_count(player.as_u128()), 0);
    assert!(service.warp_names().is_empty());
    assert_eq!(host.commands().command_count(), COMMAND_COUNT);
    manager.disable_all(&mut host)?;
    Ok(())
}

#[test]
fn vault_registry_binding_follows_plugin_lifecycle() -> SdkResult<()> {
    use std::sync::Arc;

    use sunrise_vault::VaultRegistry;

    let data_dir = tempfile::tempdir().expect("temporary data directory");
    let registry = Arc::new(VaultRegistry::new());
    let mut host = LiveServerHost::new();
    host.server_mut().set_data_dir(data_dir.path());
    host.plugin_context("test-host")
        .register_service(Arc::clone(&registry))?;

    let mut manager = PluginManager::new();
    manager.register(Box::new(EssentialsPlugin::new()))?;
    manager.enable_all(&mut host)?;
    let provider = match registry.economy() {
        Some(provider) => provider,
        None => panic!("essentials should register a vault economy provider"),
    };
    assert_eq!(provider.name(), "SunriseEssentials");

    manager.disable_all(&mut host)?;
    assert!(registry.economy().is_none());
    Ok(())
}
