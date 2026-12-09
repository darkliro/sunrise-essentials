use sunrise_essentials::permissions::PermissionResolver;
use sunrise_essentials::userdata::UserStore;
use sunrise_essentials::utility::{
    DEFAULT_FLY_SPEED, GameMode, InventoryKind, ItemStack, MailAction, MailOutcome, RepairScope,
    SpeedKind, SpeedSetting, TimeValue, UtilityService, Weather, Workstation, clear_mail,
    ignore_list, mail, read_mail, send_mail, set_ignore,
};
use sunrise_essentials::{EssentialsError, PlayerId};

const ALICE: PlayerId = 1;
const BOB: PlayerId = 2;
const ADMIN: PlayerId = 99;

fn perms(nodes: &[&str]) -> PermissionResolver {
    PermissionResolver::from_nodes(nodes.iter().copied())
}

fn store() -> UserStore {
    let mut users = UserStore::default();
    users.load_or_create(ALICE, "Alice", 100).unwrap();
    users.load_or_create(BOB, "Bob", 100).unwrap();
    users
}

#[test]
fn gamemode_and_speed_commands_enforce_permissions() {
    let mut service = UtilityService::new();
    let admin = perms(&[
        "essentials.gamemode",
        "essentials.gamemode.others",
        "essentials.speed",
        "essentials.speed.others",
    ]);
    let none = PermissionResolver::default();

    assert_eq!(
        service
            .gamemode(ADMIN, ALICE, GameMode::Creative, &admin)
            .unwrap(),
        GameMode::Creative
    );
    assert_eq!(service.gamemode_of(ALICE), GameMode::Creative);
    assert_eq!(service.gamemode_of(BOB), GameMode::Survival);
    assert_eq!(
        service
            .gamemode(ALICE, ALICE, GameMode::Adventure, &admin)
            .unwrap(),
        GameMode::Adventure
    );
    assert!(matches!(
        service.gamemode(ALICE, BOB, GameMode::Spectator, &none),
        Err(EssentialsError::PermissionDenied(_))
    ));

    assert_eq!(GameMode::parse("SP").unwrap(), GameMode::Spectator);
    assert!(GameMode::parse("hardcore").is_err());

    let setting = service
        .set_speed(ALICE, ALICE, SpeedKind::Walk, 0.35, &admin)
        .unwrap();
    assert_eq!(setting.walk, 0.35);
    assert_eq!(setting.fly, DEFAULT_FLY_SPEED);
    assert_eq!(service.speed_of(ALICE).walk, 0.35);

    let flying = service
        .set_speed(ADMIN, ALICE, SpeedKind::Fly, 0.8, &admin)
        .unwrap();
    assert_eq!(flying.walk, 0.35);
    assert_eq!(flying.fly, 0.8);

    assert!(
        service
            .set_speed(ALICE, ALICE, SpeedKind::Walk, 1.5, &admin)
            .is_err()
    );
    assert!(matches!(
        service.set_speed(ALICE, BOB, SpeedKind::Walk, 0.5, &none),
        Err(EssentialsError::PermissionDenied(_))
    ));
    assert_eq!(service.speed_of(BOB), SpeedSetting::default());
}

#[test]
fn time_and_weather_commands_shift_world_state() {
    let mut service = UtilityService::new();
    let admin = perms(&["essentials.time.set", "essentials.weather"]);
    let none = PermissionResolver::default();

    assert_eq!(
        service.set_time("World", TimeValue::Night, &admin).unwrap(),
        13_000
    );
    assert_eq!(service.world_time("world"), 13_000);
    assert_eq!(service.add_time("WORLD", 500, &admin).unwrap(), 13_500);
    assert_eq!(service.world_time("world"), 13_500);
    assert_eq!(
        service
            .set_time("world", TimeValue::Ticks(24_000 + 1_000), &admin)
            .unwrap(),
        1_000
    );
    assert_eq!(service.world_time("nether"), 0);
    assert!(service.set_time("  ", TimeValue::Day, &admin).is_err());
    assert!(matches!(
        service.set_time("world", TimeValue::Day, &none),
        Err(EssentialsError::PermissionDenied(_))
    ));

    assert_eq!(TimeValue::parse("noon").unwrap().ticks(), 6_000);
    assert_eq!(TimeValue::parse("1200").unwrap().ticks(), 1_200);
    assert!(TimeValue::parse("-5").is_err());

    service
        .set_weather("WORLD", Weather::Thunder, &admin)
        .unwrap();
    assert_eq!(service.world_weather("world"), Weather::Thunder);
    assert_eq!(service.world_weather("nether"), Weather::Clear);
    assert_eq!(Weather::parse("sunny").unwrap(), Weather::Clear);
    assert_eq!(Weather::parse("storm").unwrap(), Weather::Thunder);
    assert!(matches!(
        service.set_weather("world", Weather::Rain, &none),
        Err(EssentialsError::PermissionDenied(_))
    ));
}

#[test]
fn repair_and_enchant_update_held_items() {
    let mut service = UtilityService::new();
    let admin = perms(&[
        "essentials.repair",
        "essentials.repair.others",
        "essentials.enchant",
        "essentials.enchant.others",
    ]);
    let none = PermissionResolver::default();

    {
        let inventory = service.inventory_mut(ALICE);
        inventory.set_held(Some(ItemStack::with_durability(
            "diamond_pickaxe",
            1,
            10,
            1_561,
        )));
        inventory.armor[0] = Some(ItemStack::with_durability("diamond_helmet", 1, 5, 363));
        inventory.slots[1] = Some(ItemStack::with_durability("iron_sword", 1, 2, 250));
        inventory.slots[2] = Some(ItemStack::new("stone", 64));
    }

    assert_eq!(
        service
            .repair(ALICE, ALICE, RepairScope::Hand, &admin)
            .unwrap(),
        1
    );
    assert_eq!(
        service
            .inventory(ALICE)
            .and_then(|inventory| inventory.held())
            .and_then(|item| item.durability),
        Some(1_561)
    );
    assert!(
        service
            .repair(ALICE, ALICE, RepairScope::Hand, &admin)
            .is_err()
    );
    assert_eq!(
        service
            .repair(ALICE, ALICE, RepairScope::Armor, &admin)
            .unwrap(),
        1
    );
    assert_eq!(
        service
            .repair(ALICE, ALICE, RepairScope::All, &admin)
            .unwrap(),
        1
    );
    assert_eq!(
        service
            .inventory(ALICE)
            .and_then(|inventory| inventory.slots.get(1))
            .and_then(Option::as_ref)
            .and_then(|item| item.durability),
        Some(250)
    );
    assert!(matches!(
        service.repair(ALICE, BOB, RepairScope::All, &none),
        Err(EssentialsError::PermissionDenied(_))
    ));

    assert_eq!(
        service
            .enchant(ALICE, ALICE, "Sharpness", 5, &admin)
            .unwrap(),
        5
    );
    assert_eq!(
        service
            .inventory(ALICE)
            .and_then(|inventory| inventory.held())
            .and_then(|item| item.enchantments.get("sharpness")),
        Some(&5)
    );
    assert!(
        service
            .enchant(ALICE, ALICE, "sharpness", 0, &admin)
            .is_err()
    );
    assert!(
        service
            .enchant(ALICE, ALICE, "sharpness", 256, &admin)
            .is_err()
    );
    assert!(
        service
            .enchant(ALICE, ALICE, "bad name", 1, &admin)
            .is_err()
    );
    assert!(service.enchant(ADMIN, BOB, "sharpness", 1, &admin).is_err());

    assert_eq!(RepairScope::parse("all").unwrap(), RepairScope::All);
    assert_eq!(RepairScope::parse("").unwrap(), RepairScope::Hand);
    assert!(RepairScope::parse("everything").is_err());
}

#[test]
fn broadcast_motd_rules_and_portable_workstations() {
    let mut service = UtilityService::new();
    let admin = perms(&[
        "essentials.broadcast",
        "essentials.setmotd",
        "essentials.setrules",
        "essentials.workbench",
        "essentials.anvil",
    ]);
    let none = PermissionResolver::default();

    let broadcast = service
        .broadcast(ADMIN, "  Server restart in 5m  ", 100, &admin)
        .unwrap();
    assert_eq!(broadcast.sender, ADMIN);
    assert_eq!(broadcast.message, "Server restart in 5m");
    assert_eq!(broadcast.sent_at_secs, 100);
    assert_eq!(service.broadcasts().len(), 1);
    assert!(service.broadcast(ADMIN, "   ", 101, &admin).is_err());
    assert!(matches!(
        service.broadcast(ALICE, "hello", 1, &none),
        Err(EssentialsError::PermissionDenied(_))
    ));

    service
        .set_motd(
            vec!["Line one".to_string(), "  Line two  ".to_string()],
            &admin,
        )
        .unwrap();
    assert_eq!(service.motd(), ["Line one", "Line two"]);
    service
        .set_rules(vec!["Be nice".to_string()], &admin)
        .unwrap();
    assert_eq!(service.rules(), ["Be nice"]);
    assert!(service.set_rules(vec!["   ".to_string()], &admin).is_err());
    assert!(service.set_motd(vec!["nope".to_string()], &none).is_err());

    assert_eq!(
        service
            .open_workstation(Workstation::Workbench, &admin)
            .unwrap(),
        Workstation::Workbench
    );
    assert_eq!(
        service
            .open_workstation(Workstation::Anvil, &admin)
            .unwrap(),
        Workstation::Anvil
    );
    assert!(matches!(
        service.open_workstation(Workstation::Anvil, &none),
        Err(EssentialsError::PermissionDenied(_))
    ));
}

#[test]
fn mail_send_read_and_clear_lifecycle() {
    let mut users = store();

    let sent = send_mail(&mut users, ALICE, "Alice", "bob", "  hello  ", 200, 2).unwrap();
    assert_eq!(sent.from, ALICE);
    assert_eq!(sent.from_name, "Alice");
    assert_eq!(sent.body, "hello");
    assert!(!sent.read);

    let outcome = mail(
        &mut users,
        ALICE,
        "Alice",
        MailAction::Send {
            to: "BOB",
            body: "second",
        },
        210,
        2,
    )
    .unwrap();
    assert!(matches!(outcome, MailOutcome::Sent(_)));
    assert!(send_mail(&mut users, ALICE, "Alice", "bob", "third", 220, 2).is_err());

    let read = read_mail(&mut users, BOB).unwrap();
    assert_eq!(read.len(), 2);
    assert!(read.iter().all(|message| message.read));
    assert!(
        users
            .get(BOB)
            .unwrap()
            .mail
            .iter()
            .all(|message| message.read)
    );

    let cleared = mail(&mut users, BOB, "Bob", MailAction::Clear, 300, 2).unwrap();
    assert_eq!(cleared, MailOutcome::Cleared(2));
    assert!(users.get(BOB).unwrap().mail.is_empty());
    assert_eq!(clear_mail(&mut users, BOB).unwrap(), 0);

    assert!(matches!(
        send_mail(&mut users, ALICE, "Alice", "nobody", "x", 1, 10),
        Err(EssentialsError::PlayerNotFound(_))
    ));
    assert!(send_mail(&mut users, ALICE, "Alice", "alice", "x", 1, 10).is_err());
    assert!(send_mail(&mut users, ALICE, "  ", "bob", "x", 1, 10).is_err());
    assert!(send_mail(&mut users, ALICE, "Alice", "bob", "   ", 1, 10).is_err());
    assert!(send_mail(&mut users, ALICE, "Alice", "bob", "x", 1, 0).is_err());
}

#[test]
fn ignore_and_inventory_inspection_flows() {
    let mut users = store();
    assert!(set_ignore(&mut users, ALICE, "bob", true).unwrap());
    assert!(users.get(ALICE).unwrap().is_ignoring(BOB));
    assert_eq!(ignore_list(&users, ALICE).unwrap(), vec![BOB]);
    assert!(!set_ignore(&mut users, ALICE, "BOB", false).unwrap());
    assert!(ignore_list(&users, ALICE).unwrap().is_empty());
    assert!(set_ignore(&mut users, ALICE, "alice", true).is_err());
    assert!(ignore_list(&users, 123).is_err());

    let mut service = UtilityService::new();
    let admin = perms(&[
        "essentials.enderchest",
        "essentials.enderchest.others",
        "essentials.invsee",
    ]);
    let none = PermissionResolver::default();

    service.inventory_mut(ALICE).enderchest[0] = Some(ItemStack::new("diamond", 3));
    service.inventory_mut(BOB).slots[0] = Some(ItemStack::new("emerald", 7));

    let own = service.enderchest(ALICE, ALICE, &admin).unwrap();
    assert_eq!(own.kind, InventoryKind::EnderChest);
    assert_eq!(own.owner, ALICE);
    assert_eq!(
        own.slots.first().and_then(Option::as_ref),
        Some(&ItemStack::new("diamond", 3))
    );

    let other = service.enderchest(ADMIN, BOB, &admin).unwrap();
    assert_eq!(other.owner, BOB);
    let inventory = service.invsee(BOB, &admin).unwrap();
    assert_eq!(inventory.kind, InventoryKind::Inventory);
    assert_eq!(inventory.owner, BOB);
    assert_eq!(
        inventory.slots.first().and_then(Option::as_ref),
        Some(&ItemStack::new("emerald", 7))
    );

    assert!(matches!(
        service.invsee(BOB, &none),
        Err(EssentialsError::PermissionDenied(_))
    ));
    assert!(matches!(
        service.enderchest(ALICE, BOB, &none),
        Err(EssentialsError::PermissionDenied(_))
    ));
    let self_only = perms(&["essentials.enderchest"]);
    assert!(service.enderchest(ALICE, BOB, &self_only).is_err());
}
