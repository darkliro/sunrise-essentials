use sunrise_essentials::chat::{
    ChatService, format_chat_message, strip_color_codes, translate_color_codes,
};
use sunrise_essentials::moderation::{ModerationService, PlayerVitals};
use sunrise_essentials::signs::{
    ParsedSign, SignKind, dispatch_sign, parse_price, parse_sign, validate_sign_creation,
};
use sunrise_essentials::{EssentialsError, Location};

const ALICE: u128 = 1;
const BOB: u128 = 2;
const ADMIN: u128 = 99;

#[test]
fn mute_jail_tempban_and_kick_lifecycle() {
    let mut svc = ModerationService::new();

    let mute = svc
        .mute(ALICE, Some(ADMIN), Some(60), "spamming", 1_000)
        .unwrap();
    assert_eq!(mute.remaining_secs(1_020), Some(40));
    assert!(svc.is_muted(ALICE, 1_059));
    assert!(!svc.is_muted(ALICE, 1_060));

    svc.mute(ALICE, Some(ADMIN), None, "", 2_000).unwrap();
    assert!(svc.is_muted(ALICE, 9_999));
    assert!(svc.unmute(ALICE));
    assert!(!svc.is_muted(ALICE, 9_999));

    let cell = Location::new("world", 10.0, 64.0, -5.0);
    svc.set_jail("cell1", cell.clone()).unwrap();
    assert!(
        svc.jail(ALICE, "missing", Some(ADMIN), None, "x", 100)
            .is_err()
    );

    let (loc, sentence) = svc
        .jail(ALICE, "CELL1", Some(ADMIN), Some(120), "griefing", 500)
        .unwrap();
    assert_eq!(loc, &cell);
    assert_eq!(sentence.jail_name, "cell1");
    assert!(svc.is_jailed(ALICE, 619));
    assert!(!svc.is_jailed(ALICE, 620));

    assert!(svc.tempban(BOB, Some(ADMIN), 0, "bad", 100).is_err());
    svc.tempban(BOB, Some(ADMIN), 300, "hacking", 1_000)
        .unwrap();
    assert!(svc.is_banned(BOB, 1_299));
    assert!(!svc.is_banned(BOB, 1_300));
    svc.tempban(BOB, Some(ADMIN), 300, "again", 2_000).unwrap();
    assert!(svc.unban(BOB));
    assert!(!svc.is_banned(BOB, 2_001));

    let kick = svc.kick(BOB, Some(ADMIN), "", 2_500);
    assert_eq!(kick.target, BOB);
    assert_eq!(kick.reason, "Kicked from the server.");
    assert_eq!(svc.kick_history().len(), 1);
}

#[test]
fn vanish_god_fly_heal_and_feed_states() {
    let mut svc = ModerationService::new();

    assert!(svc.toggle_vanish(ADMIN));
    assert!(svc.is_vanished(ADMIN));
    assert!(!svc.can_see(ALICE, ADMIN, false));
    assert!(svc.can_see(ALICE, ADMIN, true));
    assert!(svc.can_see(ADMIN, ADMIN, false));
    assert!(!svc.toggle_vanish(ADMIN));

    assert!(svc.toggle_god(ALICE));
    assert!(svc.is_god(ALICE));
    assert!(!svc.set_god(ALICE, false));

    assert!(svc.toggle_fly(ALICE));
    assert!(svc.is_flying(ALICE));
    assert!(!svc.toggle_fly(ALICE));

    svc.set_vitals(
        ALICE,
        PlayerVitals {
            health: 4.0,
            max_health: 20.0,
            food_level: 3,
            saturation: 0.0,
            fire_ticks: 80,
        },
    );
    let fed = svc.feed(ALICE);
    assert_eq!(fed.food_level, 20);
    assert_eq!(fed.health, 4.0);
    assert_eq!(fed.fire_ticks, 80);

    let healed = svc.heal(ALICE);
    assert_eq!(healed.health, 20.0);
    assert_eq!(healed.food_level, 20);
    assert_eq!(healed.fire_ticks, 0);
}

#[test]
fn nick_msg_reply_ignore_and_afk_flows() {
    let mut chat = ChatService::new(16);

    let formatted = chat.set_nick(ALICE, "&a&#12abefHero").unwrap();
    assert_eq!(formatted, "§a§x§1§2§a§b§e§fHero");
    assert_eq!(strip_color_codes(&formatted), "Hero");
    assert_eq!(chat.display_name(ALICE, "alice_raw"), formatted);
    assert_eq!(chat.find_by_nick("her"), vec![ALICE]);

    assert!(chat.set_nick(ALICE, "12345678901234567").is_err());
    assert!(chat.set_nick(ALICE, "&a&l").is_err());

    let msg = chat.send_msg(ALICE, BOB, "hello there", 100).unwrap();
    assert_eq!(msg.from, ALICE);
    assert_eq!(msg.to, BOB);
    assert_eq!(msg.body, "hello there");

    let reply = chat.reply(BOB, "hey back!", 105).unwrap();
    assert_eq!(reply.from, BOB);
    assert_eq!(reply.to, ALICE);

    chat.set_ignore(BOB, ALICE, true);
    let denied = chat.send_msg(ALICE, BOB, "ping", 110);
    assert!(matches!(denied, Err(EssentialsError::PermissionDenied(_))));

    let afk = chat.toggle_afk(ALICE, Some("getting coffee"), 200).unwrap();
    assert_eq!(afk.reason.as_deref(), Some("getting coffee"));
    assert!(chat.is_afk(ALICE));
    assert!(chat.record_activity(ALICE, 250));
    assert!(!chat.is_afk(ALICE));

    assert!(!chat.check_auto_afk(ALICE, 500, 300));
    assert!(chat.check_auto_afk(ALICE, 550, 300));
    assert!(chat.is_afk(ALICE));

    let rendered = format_chat_message(
        "&7[{PREFIX}] {DISPLAYNAME}&f: {MESSAGE}",
        "&cVIP",
        "Hero",
        "",
        "hi",
    );
    assert_eq!(rendered, translate_color_codes("&7[&cVIP] Hero&f: hi"));
}

#[test]
fn interactive_sign_parsing_and_dispatch() {
    assert_eq!(parse_price("$12.50").unwrap(), 1250);
    assert_eq!(parse_price("5.5").unwrap(), 550);
    assert_eq!(parse_price("10").unwrap(), 1000);
    assert!(parse_price("-1").is_err());
    assert!(parse_price("1.234").is_err());

    let buy_lines = ["&1[Buy]", "16", "diamond", "$25.50"];
    let parsed = parse_sign(&buy_lines).unwrap();
    assert_eq!(
        parsed,
        ParsedSign::Buy {
            quantity: 16,
            item: "diamond".into(),
            price: 2550,
        }
    );
    assert_eq!(parsed.kind(), SignKind::Buy);

    let created = validate_sign_creation(&buy_lines, |p| p == "essentials.signs.create.buy");
    assert!(created.is_ok());
    let denied_create = validate_sign_creation(&buy_lines, |_| false);
    assert!(matches!(
        denied_create,
        Err(EssentialsError::PermissionDenied(_))
    ));

    let no_funds = dispatch_sign(&buy_lines, ALICE, 1000, |_| true);
    assert!(matches!(
        no_funds,
        Err(EssentialsError::InsufficientFunds {
            required: 2550,
            available: 1000
        })
    ));

    let ok = dispatch_sign(&buy_lines, ALICE, 5000, |p| p == "essentials.signs.use.buy").unwrap();
    assert_eq!(ok.player, ALICE);
    assert_eq!(ok.charged, 2550);

    let warp_lines = ["[Warp]", "spawn", "", "$1.00"];
    let warp = dispatch_sign(&warp_lines, ALICE, 100, |_| true).unwrap();
    assert_eq!(
        warp.sign,
        ParsedSign::Warp {
            name: "spawn".into(),
            cost: 100,
        }
    );

    let kit_lines = ["[Kit]", "starter", "", ""];
    assert_eq!(
        parse_sign(&kit_lines).unwrap(),
        ParsedSign::Kit {
            name: "starter".into(),
            cost: 0,
        }
    );

    let heal_lines = ["[Heal]", "$5", "", ""];
    assert_eq!(
        parse_sign(&heal_lines).unwrap(),
        ParsedSign::Heal { cost: 500 }
    );

    let repair_lines = ["[Repair]", "all", "$10", ""];
    assert_eq!(
        parse_sign(&repair_lines).unwrap(),
        ParsedSign::Repair {
            target: "all".into(),
            cost: 1000,
        }
    );

    assert!(parse_sign(&["[Unknown]", "", "", ""]).is_err());
    assert!(parse_sign(&["Buy", "1", "stone", "$1"]).is_err());
}
