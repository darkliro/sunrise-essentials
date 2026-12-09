use std::sync::{Arc, RwLock};

use sunrise_essentials::EssentialsError;
use sunrise_essentials::economy::{BaltopEntry, EcoAction, EconomyConfig, EconomyLedger};
use sunrise_essentials::kits::{KitDelay, KitItem, KitsService};
use sunrise_essentials::vault_bridge::{
    VaultEconomyBridge, VaultEconomyService, player_ref_from_id,
};
use sunrise_vault::{Economy, ServicePriority, VaultRegistry};

#[test]
fn economy_ledger_and_vault_bridge_registration() {
    let config = EconomyConfig {
        starting_balance: 5000,
        max_balance: 50000,
        ..EconomyConfig::default()
    };
    let ledger = Arc::new(RwLock::new(EconomyLedger::new(config)));
    let bridge = Arc::new(VaultEconomyBridge::new(Arc::clone(&ledger)));

    let registry = VaultRegistry::new();
    registry.register_economy("sunrise-essentials", ServicePriority::High, bridge.clone());

    let eco = registry.economy().expect("economy should be registered");
    assert!(eco.is_enabled());
    assert_eq!(eco.name(), "SunriseEssentials");
    assert_eq!(eco.fractional_digits(), 2);
    assert_eq!(eco.format(12.5), "$12.50");

    let alice_id = 1u128;
    let alice = player_ref_from_id(alice_id);
    assert!(!eco.has_account(&alice, None));
    assert!(eco.create_player_account(&alice, None));
    assert!(eco.has_account(&alice, None));
    assert_eq!(eco.get_balance(&alice, None), 50.0);

    let dep = eco.deposit_player(&alice, None, 25.5);
    assert!(dep.transaction_success());
    assert_eq!(dep.balance, 75.5);

    let wd = eco.withdraw_player(&alice, None, 100.0);
    assert!(!wd.transaction_success());
    assert_eq!(eco.get_balance(&alice, None), 75.5);
}

#[test]
fn vault_backed_bal_pay_eco_and_baltop() {
    let config = EconomyConfig {
        starting_balance: 10000,
        ..EconomyConfig::default()
    };
    let ledger = Arc::new(RwLock::new(EconomyLedger::new(config)));
    let bridge: Arc<dyn Economy> = Arc::new(VaultEconomyBridge::new(ledger));
    let mut svc = VaultEconomyService::new(bridge, 10000);

    let alice = 10u128;
    let bob = 20u128;
    let carol = 30u128;

    assert_eq!(svc.cmd_bal(alice).unwrap(), 10000);
    assert_eq!(svc.cmd_bal(bob).unwrap(), 10000);
    assert_eq!(svc.cmd_bal(carol).unwrap(), 10000);

    let (alice_bal, bob_bal) = svc.cmd_pay(alice, bob, 4000).unwrap();
    assert_eq!(alice_bal, 6000);
    assert_eq!(bob_bal, 14000);

    assert!(matches!(
        svc.cmd_pay(alice, alice, 1000),
        Err(EssentialsError::InvalidArgument(_))
    ));
    assert!(matches!(
        svc.cmd_pay(alice, bob, 99900),
        Err(EssentialsError::InsufficientFunds {
            required: 99900,
            available: 6000
        })
    ));

    assert!(!svc.toggle_pay(bob));
    assert!(matches!(
        svc.cmd_pay(alice, bob, 500),
        Err(EssentialsError::PermissionDenied(_))
    ));
    assert!(svc.toggle_pay(bob));

    assert_eq!(
        svc.cmd_eco(EcoAction::Give, carol, Some(20000)).unwrap(),
        30000
    );
    assert_eq!(
        svc.cmd_eco(EcoAction::Take, carol, Some(5000)).unwrap(),
        25000
    );
    assert_eq!(
        svc.cmd_eco(EcoAction::Set, alice, Some(25000)).unwrap(),
        25000
    );
    assert_eq!(svc.cmd_eco(EcoAction::Reset, bob, None).unwrap(), 10000);

    let top_page1 = svc.cmd_baltop(1, 2);
    assert_eq!(
        top_page1,
        vec![
            BaltopEntry {
                player: alice,
                balance: 25000
            },
            BaltopEntry {
                player: carol,
                balance: 25000
            },
        ]
    );

    let top_page2 = svc.cmd_baltop(2, 2);
    assert_eq!(
        top_page2,
        vec![BaltopEntry {
            player: bob,
            balance: 10000
        }]
    );
}

#[test]
fn kits_create_claim_cooldowns_and_onetime() {
    let mut kits = KitsService::new();
    let alice = 1u128;

    kits.create_kit(
        "Starter",
        KitDelay::CooldownSecs(300),
        vec![KitItem::new("stone_sword", 1), KitItem::new("bread", 8)],
    )
    .unwrap();
    kits.create_kit(
        "Welcome",
        KitDelay::OneTime,
        vec![KitItem::new("diamond", 1)],
    )
    .unwrap();

    assert_eq!(
        kits.list_kits(),
        vec!["starter".to_string(), "welcome".to_string()]
    );

    let items = kits.claim_kit(alice, "starter", 1_000, false).unwrap();
    assert_eq!(items.len(), 2);

    assert_eq!(
        kits.remaining_cooldown(alice, "starter", 1_100).unwrap(),
        Some(200)
    );
    assert!(matches!(
        kits.claim_kit(alice, "starter", 1_100, false),
        Err(EssentialsError::CooldownActive {
            remaining_secs: 200
        })
    ));

    // Bypass cooldown works even while cooldown is active.
    assert_eq!(
        kits.claim_kit(alice, "starter", 1_100, true).unwrap().len(),
        2
    );

    // After cooldown expires from the latest claim (1_100 + 300 = 1_400), claiming succeeds.
    assert_eq!(
        kits.claim_kit(alice, "starter", 1_400, false)
            .unwrap()
            .len(),
        2
    );

    // One-time kit can only be claimed once unless reset or bypassed.
    assert_eq!(
        kits.claim_kit(alice, "welcome", 1_000, false)
            .unwrap()
            .len(),
        1
    );
    assert!(matches!(
        kits.claim_kit(alice, "welcome", 99_999, false),
        Err(EssentialsError::PermissionDenied(_))
    ));
    assert!(kits.reset_cooldown(alice, "welcome").unwrap());
    assert_eq!(
        kits.claim_kit(alice, "welcome", 100_000, false)
            .unwrap()
            .len(),
        1
    );

    kits.delete_kit("welcome").unwrap();
    assert_eq!(kits.list_kits(), vec!["starter".to_string()]);
}
