use sunrise_essentials::{EssentialsError, Location, MoneyCents, PlayerId, Result};

#[path = "../src/homes.rs"]
pub mod homes;
#[path = "../src/spawn.rs"]
pub mod spawn;
#[path = "../src/teleport.rs"]
pub mod teleport;
#[path = "../src/warps.rs"]
pub mod warps;

use homes::HomeStore;
use spawn::SpawnStore;
use teleport::{
    PassthroughSafeResolver, SafeLocationResolver, TeleportConfig, TeleportEngine, TeleportOptions,
    TeleportOutcome, TeleportReason, TeleportTickEvent, TpaDispatch, TpaKind,
};
use warps::WarpStore;

struct MockSafeResolver {
    y_offset: f64,
    top_y: f64,
    bottom_y: f64,
    reject_lava_world: bool,
}

impl SafeLocationResolver for MockSafeResolver {
    fn resolve_safe(&self, target: &Location) -> Result<Location> {
        if self.reject_lava_world && target.world == "lava" {
            return Err(EssentialsError::InvalidArgument(
                "unsafe destination".into(),
            ));
        }
        let mut safe = target.clone();
        safe.y += self.y_offset;
        Ok(safe)
    }

    fn highest_safe_y(&self, _world: &str, _x: f64, _z: f64) -> Result<f64> {
        Ok(self.top_y)
    }

    fn lowest_safe_y(&self, _world: &str, _x: f64, _z: f64) -> Result<f64> {
        Ok(self.bottom_y)
    }
}

#[test]
fn homes_crud_limits_and_bed_fallback() {
    let mut store = HomeStore::new();
    let alice: PlayerId = 1;
    let base = Location::new("world", 10.0, 64.0, -5.0);
    let mine = Location::new("world", 100.0, 12.0, 200.0);

    store
        .set_home(alice, Some("Base"), base.clone(), Some(2), 100)
        .unwrap();
    assert_eq!(store.get_home(alice, None).unwrap(), base);
    assert_eq!(store.get_home(alice, Some("base")).unwrap(), base);

    store
        .set_home(alice, Some("Mine"), mine.clone(), Some(2), 110)
        .unwrap();
    assert_eq!(store.list_homes(alice), vec!["base", "mine"]);

    let err = store
        .set_home(
            alice,
            Some("Nether"),
            Location::new("world_nether", 0.0, 64.0, 0.0),
            Some(2),
            120,
        )
        .unwrap_err();
    assert!(matches!(err, EssentialsError::PermissionDenied(_)));

    let updated_base = Location::new("world", 15.0, 70.0, -5.0);
    store
        .set_home(alice, Some("BASE"), updated_base.clone(), Some(2), 130)
        .unwrap();
    assert_eq!(store.get_home(alice, Some("base")).unwrap(), updated_base);

    let bed = Location::new("world", 1.0, 65.0, 1.0);
    store.set_bed_home(alice, bed.clone());
    assert_eq!(store.get_home(alice, Some("bed")).unwrap(), bed);

    store.del_home(alice, Some("base")).unwrap();
    store.del_home(alice, Some("mine")).unwrap();
    assert_eq!(store.home_count(alice), 0);
    assert_eq!(store.get_home(alice, None).unwrap(), bed);

    assert!(matches!(
        store.set_home(alice, Some("bad name!"), base, None, 140),
        Err(EssentialsError::InvalidArgument(_))
    ));
}

#[test]
fn warps_crud_info_permissions_and_cost() {
    let mut store = WarpStore::new();
    let admin: PlayerId = 99;
    let shop = Location::new("world", 0.0, 65.0, 0.0);
    let pvp = Location::new("arena", 50.0, 80.0, 50.0);

    let entry = store
        .set_warp("Shop", shop.clone(), Some(admin), 1000)
        .unwrap();
    assert_eq!(entry.name, "shop");
    assert_eq!(entry.permission_node(), "essentials.warps.shop");

    store
        .set_warp("pvp", pvp.clone(), Some(admin), 1010)
        .unwrap();
    store.set_warp_cost("shop", 500 as MoneyCents).unwrap();

    let info = store.warp_info("SHOP").unwrap();
    assert_eq!(info.location, shop);
    assert_eq!(info.last_owner, Some(admin));
    assert_eq!(info.cost, 500);

    let accessible = store.list_accessible_warps(|perm| perm == "essentials.warps.shop");
    assert_eq!(accessible, vec!["shop"]);

    store.del_warp("pvp").unwrap();
    assert_eq!(store.list_warps(), vec!["shop"]);
    assert!(matches!(
        store.get_warp("pvp"),
        Err(EssentialsError::InvalidArgument(_))
    ));
}

#[test]
fn spawn_groups_and_default_fallback() {
    let mut store = SpawnStore::new();
    let default_spawn = Location::new("world", 0.0, 64.0, 0.0);
    let vip_spawn = Location::new("world", 100.0, 90.0, 100.0);

    assert!(store.get_spawn(None).is_err());

    store.set_spawn(None, default_spawn.clone()).unwrap();
    store.set_spawn(Some("VIP"), vip_spawn.clone()).unwrap();

    assert_eq!(store.get_spawn(Some("vip")).unwrap(), vip_spawn);
    assert_eq!(store.get_spawn(Some("member")).unwrap(), default_spawn);
    assert_eq!(store.list_groups(), vec!["default", "vip"]);

    store.del_spawn(Some("vip")).unwrap();
    assert_eq!(store.get_spawn(Some("vip")).unwrap(), default_spawn);
}

#[test]
fn teleport_warmup_cancel_on_move_and_cooldown() {
    let mut engine = TeleportEngine::new(TeleportConfig {
        warmup_secs: 5,
        cooldown_secs: 30,
        cancel_on_move: true,
        cancel_on_move_threshold: 0.5,
        ..TeleportConfig::default()
    });
    let resolver = PassthroughSafeResolver;
    let p1: PlayerId = 1;
    let origin = Location::new("world", 0.0, 64.0, 0.0);
    let dest = Location::new("world", 500.0, 64.0, 500.0);

    let outcome = engine
        .request_teleport(
            p1,
            origin.clone(),
            dest.clone(),
            100,
            TeleportOptions::default(),
            TeleportReason::Home,
            &resolver,
        )
        .unwrap();
    assert!(matches!(
        outcome,
        TeleportOutcome::WarmupStarted {
            execute_at: 105,
            ..
        }
    ));

    // Small jitter within threshold does not cancel
    assert!(!engine.on_player_move(p1, &Location::new("world", 0.1, 64.0, 0.1)));
    assert!(engine.pending_warmup(p1).is_some());

    // Moving past threshold cancels warmup
    assert!(engine.on_player_move(p1, &Location::new("world", 2.0, 64.0, 0.0)));
    assert!(engine.pending_warmup(p1).is_none());

    // Re-request and complete via tick
    engine
        .request_teleport(
            p1,
            origin.clone(),
            dest.clone(),
            110,
            TeleportOptions::default(),
            TeleportReason::Home,
            &resolver,
        )
        .unwrap();
    assert!(engine.tick(114, &resolver).is_empty());
    let events = engine.tick(115, &resolver);
    assert_eq!(
        events,
        vec![TeleportTickEvent::Executed {
            player: p1,
            from: origin.clone(),
            to: dest.clone(),
            reason: TeleportReason::Home,
        }]
    );

    // Cooldown is now active until 145
    let err = engine
        .request_teleport(
            p1,
            dest.clone(),
            origin.clone(),
            120,
            TeleportOptions::default(),
            TeleportReason::Warp,
            &resolver,
        )
        .unwrap_err();
    assert!(matches!(
        err,
        EssentialsError::CooldownActive { remaining_secs: 25 }
    ));

    // Bypass cooldown + warmup executes immediately
    let bypass = engine
        .request_teleport(
            p1,
            dest.clone(),
            origin.clone(),
            120,
            TeleportOptions {
                bypass_cooldown: true,
                bypass_warmup: true,
            },
            TeleportReason::Warp,
            &resolver,
        )
        .unwrap();
    assert!(matches!(bypass, TeleportOutcome::Executed { .. }));
}

#[test]
fn tpa_tpahere_tpaccept_tpdeny_tpacancel_tpauto_tptoggle_and_expiry() {
    let mut engine = TeleportEngine::new(TeleportConfig {
        tpa_timeout_secs: 60,
        ..TeleportConfig::default()
    });
    let resolver = PassthroughSafeResolver;
    let alice: PlayerId = 1;
    let bob: PlayerId = 2;
    let charlie: PlayerId = 3;
    let loc_a = Location::new("world", 10.0, 64.0, 10.0);
    let loc_b = Location::new("world", 200.0, 64.0, 200.0);
    let loc_c = Location::new("world", -50.0, 70.0, -50.0);

    // /tpa Alice -> Bob, Bob accepts
    let dispatch = engine
        .send_tpa(
            alice,
            bob,
            TpaKind::ToTarget,
            loc_a.clone(),
            loc_b.clone(),
            10,
            TeleportOptions::default(),
            &resolver,
        )
        .unwrap();
    assert!(matches!(dispatch, TpaDispatch::Pending(_)));

    let accepted = engine
        .accept_tpa(
            bob,
            Some(alice),
            loc_a.clone(),
            loc_b.clone(),
            20,
            TeleportOptions::default(),
            &resolver,
        )
        .unwrap();
    assert_eq!(
        accepted,
        TeleportOutcome::Executed {
            player: alice,
            from: loc_a.clone(),
            to: loc_b.clone(),
            reason: TeleportReason::Tpa,
        }
    );

    // /tpahere Alice -> Bob, Bob denies
    engine
        .send_tpa(
            alice,
            bob,
            TpaKind::TargetToRequester,
            loc_a.clone(),
            loc_b.clone(),
            30,
            TeleportOptions::default(),
            &resolver,
        )
        .unwrap();
    let denied = engine.deny_tpa(bob, None, 35).unwrap();
    assert_eq!(denied.requester, alice);
    assert_eq!(denied.kind, TpaKind::TargetToRequester);

    // /tpaall + /tpacancel
    let all_res = engine.send_tpaall(
        alice,
        &[(bob, loc_b.clone()), (charlie, loc_c.clone())],
        &loc_a,
        40,
        TeleportOptions::default(),
        &resolver,
    );
    assert_eq!(all_res.len(), 2);
    assert_eq!(engine.cancel_tpa(alice, Some(bob)), 1);
    assert!(engine.pending_tpa_for(bob, 45).is_empty());
    assert_eq!(engine.pending_tpa_for(charlie, 45).len(), 1);

    // Expiry on tick
    let expired = engine.tick(100, &resolver);
    assert_eq!(
        expired,
        vec![TeleportTickEvent::TpaExpired {
            requester: alice,
            target: charlie,
        }]
    );

    // /tptoggle blocks /tpa and /tp, but /tpo overrides
    assert!(!engine.toggle_tp(bob));
    assert!(matches!(
        engine.send_tpa(
            alice,
            bob,
            TpaKind::ToTarget,
            loc_a.clone(),
            loc_b.clone(),
            110,
            TeleportOptions::default(),
            &resolver,
        ),
        Err(EssentialsError::PermissionDenied(_))
    ));
    assert!(matches!(
        engine.tp(
            alice,
            loc_a.clone(),
            bob,
            loc_b.clone(),
            false,
            110,
            TeleportOptions::default(),
            &resolver,
        ),
        Err(EssentialsError::PermissionDenied(_))
    ));
    assert!(
        engine
            .tp(
                alice,
                loc_a.clone(),
                bob,
                loc_b.clone(),
                true,
                110,
                TeleportOptions::default(),
                &resolver,
            )
            .is_ok()
    );

    // /tpauto auto-accepts incoming /tpa
    assert!(engine.toggle_tp(bob));
    assert!(engine.toggle_tp_auto(bob));
    let auto = engine
        .send_tpa(
            alice,
            bob,
            TpaKind::ToTarget,
            loc_a.clone(),
            loc_b.clone(),
            120,
            TeleportOptions::default(),
            &resolver,
        )
        .unwrap();
    assert!(matches!(
        auto,
        TpaDispatch::AutoAccepted(TeleportOutcome::Executed { .. })
    ));
}

#[test]
fn back_safe_tp_and_direct_navigation_commands() {
    let mut engine = TeleportEngine::default();
    let resolver = MockSafeResolver {
        y_offset: 1.0,
        top_y: 120.0,
        bottom_y: 5.0,
        reject_lava_world: true,
    };
    let p1: PlayerId = 1;
    let p2: PlayerId = 2;
    let start = Location::new("world", 10.0, 64.0, 20.0);

    // /top adjusts with safe resolver
    let top_res = engine
        .top(p1, start.clone(), 1, TeleportOptions::default(), &resolver)
        .unwrap();
    assert_eq!(
        top_res,
        TeleportOutcome::Executed {
            player: p1,
            from: start.clone(),
            to: Location::new("world", 10.0, 121.0, 20.0),
            reason: TeleportReason::Top,
        }
    );

    // /back returns to start (adjusted by safe resolver)
    let back_res = engine
        .back(
            p1,
            Location::new("world", 10.0, 121.0, 20.0),
            2,
            TeleportOptions::default(),
            &resolver,
        )
        .unwrap();
    assert!(matches!(
        back_res,
        TeleportOutcome::Executed {
            reason: TeleportReason::Back,
            ..
        }
    ));

    // Death records /back location
    let death_loc = Location::new("world", -99.0, 30.0, 42.0);
    engine.record_death(p1, death_loc.clone());
    assert_eq!(engine.back_location(p1), Some(&death_loc));

    // /bottom, /jump, /tppos, /world, /tpr, /tpall
    assert!(
        engine
            .bottom(p1, start.clone(), 3, TeleportOptions::default(), &resolver)
            .is_ok()
    );
    assert!(
        engine
            .jump(
                p1,
                start.clone(),
                Location::new("world", 25.0, 64.0, 20.0),
                4,
                TeleportOptions::default(),
                &resolver,
            )
            .is_ok()
    );
    assert!(
        engine
            .tppos(
                p1,
                start.clone(),
                Location::new("world", 1.0, 2.0, 3.0),
                5,
                TeleportOptions::default(),
                &resolver,
            )
            .is_ok()
    );
    assert!(
        engine
            .world(
                p1,
                start.clone(),
                Location::new("world_nether", 0.0, 64.0, 0.0),
                6,
                TeleportOptions::default(),
                &resolver,
            )
            .is_ok()
    );
    assert!(
        engine
            .tpr(
                p1,
                start.clone(),
                &start,
                42,
                7,
                TeleportOptions::default(),
                &resolver,
            )
            .is_ok()
    );

    let tpall_res = engine.tpall(
        &start,
        &[
            (p1, Location::new("world", 5.0, 64.0, 5.0)),
            (p2, Location::new("world", 8.0, 64.0, 8.0)),
        ],
        8,
        TeleportOptions::default(),
        &resolver,
    );
    assert_eq!(tpall_res.len(), 2);
    assert!(tpall_res.iter().all(|(_, r)| r.is_ok()));

    // Unsafe destination is rejected
    assert!(
        engine
            .tppos(
                p1,
                start,
                Location::new("lava", 0.0, 10.0, 0.0),
                9,
                TeleportOptions::default(),
                &resolver,
            )
            .is_err()
    );
}
