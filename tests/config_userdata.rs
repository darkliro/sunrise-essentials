use std::collections::BTreeMap;

use sunrise_essentials::config::{ConfigStore, EssentialsConfig};
use sunrise_essentials::messages::{MessageCatalog, interpolate};
use sunrise_essentials::permissions::{Limit, PermissionResolver};
use sunrise_essentials::userdata::{UserStore, encode_player_id, parse_player_id};
use sunrise_essentials::{EssentialsError, Location};

#[test]
fn config_defaults_reload_and_validation() {
    let defaults = EssentialsConfig::default();
    defaults.validate().expect("defaults are valid");
    assert_eq!(defaults.locale, "en");
    assert_eq!(defaults.userdata.default_homes, 1);
    assert_eq!(defaults.permissions.default_group, "default");

    let store = ConfigStore::new(defaults).expect("store accepts valid config");
    store
        .reload_from_str(
            r#"
            locale = "fr"
            debug = true

            [messages]
            prefix = "&a> "

            [userdata]
            max_mail = 25
            default_homes = 4

            [permissions]
            default_group = "vip"
            "#,
        )
        .expect("reload succeeds");
    let snapshot = store.snapshot();
    assert_eq!(snapshot.locale, "fr");
    assert!(snapshot.debug);
    assert_eq!(snapshot.messages.prefix, "&a> ");
    assert_eq!(snapshot.userdata.max_mail, 25);
    assert_eq!(snapshot.userdata.default_homes, 4);
    assert_eq!(snapshot.permissions.default_group, "vip");

    let error = store
        .reload_from_str("locale = \"\"")
        .expect_err("empty locale is rejected");
    assert!(matches!(error, EssentialsError::InvalidArgument(_)));
    assert_eq!(
        store.snapshot().locale,
        "fr",
        "failed reload keeps old config"
    );

    let error = store
        .reload_from_str("save_interval_secs = 0")
        .expect_err("zero save interval is rejected");
    assert!(matches!(error, EssentialsError::InvalidArgument(_)));

    let round_trip = EssentialsConfig::from_toml(
        &store
            .snapshot()
            .to_toml()
            .expect("config serializes to toml"),
    )
    .expect("serialized config parses again");
    assert_eq!(round_trip, store.snapshot());
}

#[test]
fn message_catalog_interpolation_and_color_codes() {
    let catalog = MessageCatalog::defaults();
    assert_eq!(
        catalog
            .render("player-not-found", &["Alice"])
            .expect("default message renders"),
        "\u{00a7}cPlayer \u{00a7}fAlice\u{00a7}c was not found."
    );
    assert_eq!(
        catalog
            .render_plain("player-not-found", &["Alice"])
            .expect("plain message renders"),
        "Player Alice was not found."
    );

    let mut custom = MessageCatalog::defaults();
    custom.insert("greeting", "&aHi &f{0}, &6{1}!");
    assert_eq!(
        custom
            .render("greeting", &["Alice", "Bob"])
            .expect("custom message renders"),
        "\u{00a7}aHi \u{00a7}fAlice, \u{00a7}6Bob!"
    );
    custom.color_codes = false;
    assert_eq!(
        custom
            .render("greeting", &["Alice", "Bob"])
            .expect("uncolored message renders"),
        "&aHi &fAlice, &6Bob!"
    );

    assert!(matches!(
        custom.render("missing-key", &[]),
        Err(EssentialsError::InvalidArgument(_))
    ));
    assert!(matches!(
        custom.render("greeting", &["Alice"]),
        Err(EssentialsError::InvalidArgument(_))
    ));

    assert_eq!(
        interpolate("{{0}} {0} {1}", &["zero", "one"]).expect("braces escape"),
        "{0} zero one"
    );
    assert_eq!(
        interpolate("no placeholders", &[]).expect("no placeholders"),
        "no placeholders"
    );
    let record = "&aHello {0}";
    assert_eq!(
        MessageCatalog::defaults()
            .render_template(record, &["world"])
            .expect("template renders"),
        "\u{00a7}aHello world"
    );
}

#[test]
fn userdata_store_persistence_and_offline_lookup() {
    let directory = tempfile::tempdir().expect("temp dir");
    let path = directory.path().join("nested/userdata.toml");
    let alice = 0xabcdu128;
    let bob = 0x1234u128;

    let mut store = UserStore::default();
    {
        let user = store
            .load_or_create(alice, "Alice", 100)
            .expect("creates alice");
        user.money = 12_345;
        user.set_home("base", Location::new("world", 1.5, 64.0, -2.5));
        user.set_nick(Some("&aAli"));
        user.set_muted(true, Some("spam"));
        user.jail("jail-1", None);
        user.send_mail(bob, "Bob", "hello there", 150);
        user.set_ignored(bob, true);
        user.last_seen_at = 200;
    }
    assert_eq!(store.len(), 1);
    assert_eq!(store.find_by_name("aLiCe").map(|u| u.uuid), Some(alice));
    assert_eq!(store.resolve_name("ALICE"), Some(alice));
    assert!(store.resolve_name("").is_none());
    assert!(store.resolve_name("Bob").is_none());

    store.save_to_path(&path).expect("store saves");
    let loaded = UserStore::load_from_path(&path).expect("store loads");
    let user = loaded.find_by_name("Alice").expect("alice is present");
    assert_eq!(user.uuid, alice);
    assert_eq!(user.money, 12_345);
    assert_eq!(user.nick.as_deref(), Some("&aAli"));
    assert!(user.muted);
    assert_eq!(user.mute_reason.as_deref(), Some("spam"));
    assert_eq!(
        user.jail.as_ref().map(|jail| jail.jail.as_str()),
        Some("jail-1")
    );
    assert_eq!(user.mail.len(), 1);
    assert_eq!(user.mail[0].from, bob);
    assert_eq!(user.unread_mail().count(), 1);
    assert!(user.is_ignoring(bob));
    assert_eq!(
        user.home("base").map(|home| home.world.as_str()),
        Some("world")
    );
    assert_eq!(user.first_joined_at, 100);
    assert_eq!(user.last_seen_at, 200);

    let missing = UserStore::load_from_path(&directory.path().join("absent.toml"))
        .expect("missing file is an empty store");
    assert!(missing.is_empty());

    assert_eq!(
        parse_player_id(&encode_player_id(alice)).expect("round trip id"),
        alice
    );
    assert!(parse_player_id("not-a-uuid").is_err());

    let mut renamed = loaded;
    renamed
        .load_or_create(alice, "Alicia", 300)
        .expect("rename updates");
    assert_eq!(renamed.resolve_name("Alicia"), Some(alice));
    assert!(renamed.resolve_name("Alice").is_none());
    assert!(renamed.remove(alice).is_some());
    assert!(renamed.is_empty());
    assert!(renamed.resolve_name("Alicia").is_none());
}

#[test]
fn permission_wildcards_and_numeric_limits() {
    let resolver = PermissionResolver::from_nodes(["essentials.*", "-essentials.pay"]);
    assert!(resolver.has("essentials.sethome"));
    assert!(resolver.has("essentials.sethome.multiple.5"));
    assert!(!resolver.has("essentials.pay"));
    assert!(!resolver.has("other.permission"));
    assert!(resolver.has_all(["essentials.warp", "essentials.home"]));
    assert!(!resolver.has_all(["essentials.warp", "other.permission"]));
    assert!(resolver.has_any(["other.permission", "essentials.warp"]));
    assert!(resolver.is_set("essentials.pay"));
    assert_eq!(resolver.decision("essentials.pay"), Some(false));
    assert_eq!(resolver.decision("other.permission"), None);

    let mut nested = PermissionResolver::from_nodes(["essentials.*"]);
    nested.deny("essentials.sethome.*");
    assert!(nested.has("essentials.warp"));
    assert!(!nested.has("essentials.sethome.home"));
    assert!(!nested.has("essentials.sethome.multiple.5"));

    let mut explicit = PermissionResolver::from_nodes(["*", "-essentials.pay"]);
    assert!(explicit.has("anything.at.all"));
    assert!(!explicit.has("essentials.pay"));
    explicit.grant("essentials.pay");
    assert!(explicit.has("essentials.pay"));

    let numeric = PermissionResolver::from_nodes([
        "essentials.sethome.multiple.3",
        "essentials.sethome.multiple.5",
        "essentials.kits.standard.2",
    ]);
    assert_eq!(
        numeric.limit("essentials.sethome.multiple"),
        Some(Limit::Amount(5))
    );
    assert_eq!(
        numeric.limit("essentials.kits.standard"),
        Some(Limit::Amount(2))
    );
    assert_eq!(numeric.limit("essentials.warps"), None);

    let unlimited = PermissionResolver::from_nodes([
        "essentials.sethome.multiple.5",
        "essentials.sethome.multiple.unlimited",
    ]);
    assert_eq!(
        unlimited.limit("essentials.sethome.multiple"),
        Some(Limit::Unlimited)
    );

    let mut grouped = PermissionResolver::default();
    grouped.add_group("default");
    grouped.add_group("vip");
    let limits = BTreeMap::from([("default".to_string(), 1), ("vip".to_string(), 10)]);
    assert_eq!(
        grouped.group_limit("essentials.sethome.multiple", &limits),
        Limit::Amount(10)
    );
    assert!(grouped.in_group("vip"));
    assert!(grouped.remove_group("vip"));
    assert_eq!(
        grouped.group_limit("essentials.sethome.multiple", &limits),
        Limit::Amount(1)
    );
    grouped.grant("essentials.sethome.multiple.unlimited");
    assert_eq!(
        grouped.group_limit("essentials.sethome.multiple", &limits),
        Limit::Unlimited
    );
    assert!(Limit::Unlimited.is_unlimited());
    assert_eq!(Limit::Amount(3).amount(), Some(3));
}
