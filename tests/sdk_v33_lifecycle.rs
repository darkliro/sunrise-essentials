//! End-to-end lifecycle test for `sunrise-essentials` as an SDK v3.3.0 plugin.

use sunrise_essentials::sdk_plugin::{EssentialsPlugin, EssentialsService};
use sunrise_plugin_sdk::actor::{CommandActor, VecMessageSink};
use sunrise_plugin_sdk::error::SdkResult;
use sunrise_plugin_sdk::event::dispatch_event;
use sunrise_plugin_sdk::events::player::{PlayerJoinEvent, PlayerQuitEvent};
use sunrise_plugin_sdk::identity::{PlayerId, PlayerRef, WorldId};
use sunrise_plugin_sdk::live_host::LiveServerHost;
use sunrise_plugin_sdk::manager::{PluginManager, PluginState};
use sunrise_plugin_sdk::player::MockPlayer;
use sunrise_plugin_sdk::plugin::CommandResult;
use sunrise_plugin_sdk::spatial::Location;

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

    let mut host = LiveServerHost::new();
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
    assert_eq!(host.commands().command_count(), 12);
    assert!(host.services().contains::<EssentialsService>());

    let service = host.services().require::<EssentialsService>()?;
    let actor = CommandActor::player(PlayerRef::new(player, "Steve"), Some(spawn.clone()));

    let (result, messages) = dispatch(&mut host, &actor, "/balance");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    assert_eq!(messages, vec!["Steve has $0.00.".to_owned()]);

    assert!(service.deposit(player.as_u128(), 5_000).is_ok());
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

    dispatch_event(
        &mut host,
        &mut PlayerJoinEvent {
            player,
            join_message: None,
        },
    )?;
    dispatch_event(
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
