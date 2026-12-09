# Masterplan: EssentialsX Parity for `sunrise-essentials`

- **Date:** 2026-12-09
- **Target:** 100% of `PARITY_LEDGER.toml` (**191 topics**: 156 commands, 24 signs, 11 subsystems)
- **Parallelism Rule:** Every wave assigns **disjoint file ownership** per slice so parallel Flash workers never collide on the same file. `src/lib.rs` re-exports are updated only at wave boundaries (or by the lead).

---

## Wave 0 — Core Seams & Shared Contracts (Lead / Already Scaffolded)

**Owned files:** `Cargo.toml`, `src/lib.rs`

Establishes crate metadata, core ID/location/currency/error types, and clean `cargo check`.

---

## Wave 1 — Foundation Subsystems (Parallelizable, 6 Disjoint Slices)

All 6 slices are **100% disjoint** and ready to launch in parallel:

| Slice | Worker Role | Owned Files | Scope & Ledger Topics |
|---|---|---|---|
| **W1-A: Config & Messages** | `implementer` | `src/config.rs`, `src/messages.rs`, `tests/config_messages.rs` | `sys.core.config`, `sys.core.messages` — `EssentialsConfig`, defaults, hot-reload, `MessageCatalog`, `{0}` placeholder interpolation, `&` / `&#RRGGBB` color formatting |
| **W1-B: UserData & Permissions** | `implementer` | `src/userdata.rs`, `src/permissions.rs`, `tests/userdata_permissions.rs` | `sys.core.userdata`, `sys.core.permissions` — `UserData` (homes, money, mute, jail, mail, ignore, nick, timestamps), `UserStore` (UUID/name lookup, persistence), `PermissionResolver` (wildcards, numeric limits) |
| **W1-C: Economy & Vault Bridge** | `implementer` | `src/economy.rs`, `src/vault_bridge.rs`, `tests/economy_vault.rs` | `sys.economy.ledger`, `sys.economy.vault_bridge`, `cmd.economy.*` — fixed-point decimal currency ledger (`i128` minor units), starting/min/max balance, `baltop` ranking, `worth`/`sell` price table, `VaultEconomyBridge` trait adapter, `/balance`, `/balancetop`, `/eco`, `/pay`, `/paytoggle`, `/payconfirmtoggle`, `/worth`, `/setworth`, `/sell` |
| **W1-D: Homes, Warps, Spawn & Teleport Engine** | `implementer` | `src/teleport.rs`, `src/homes.rs`, `src/warps.rs`, `src/spawn.rs`, `tests/teleport_locations.rs` | `sys.teleport.engine`, `cmd.homes.*`, `cmd.warps.*`, `cmd.spawn.*`, `cmd.teleport.*` — warmup/cooldown/cancel-on-move/safe-tp/`/back`, `/home`/`/sethome`/`/delhome`, `/warp`/`/setwarp`/`/delwarp`/`/warpinfo`, `/spawn`/`/setspawn`, TPA request queue (`/tpa`, `/tpahere`, `/tpaccept`, `/tpdeny`, `/tpacancel`, `/tpauto`, `/tptoggle`, `/tp`, `/tphere`, `/tpall`, `/tppos`, `/tpr`, `/top`, `/bottom`, `/jump`, `/world`) |
| **W1-E: Kits & Moderation** | `implementer` | `src/kits.rs`, `src/moderation.rs`, `tests/kits_moderation.rs` | `sys.kits.cooldowns`, `cmd.kits.*`, `sys.moderation.enforcement`, `cmd.moderation.*` — kit definitions/cooldowns/newbie kit (`/kit`, `/createkit`, `/delkit`, `/showkit`, `/kitreset`), ban/tempban/banip/unban/kick/mute/jail/vanish/socialspy/whois/seen enforcement & commands |
| **W1-F: Chat, Messaging & Signs** | `implementer` | `src/chat.rs`, `src/signs.rs`, `tests/chat_signs.rs` | `sys.chat.formatter`, `cmd.chat.*`, `sys.signs.framework`, `sign.*`, `cmd.signs.editsign` — `EssentialsChat` templates/radius/colors, `/msg`, `/r`, `/mail`, `/nick`, `/realname`, `/ignore`, `/me`, `/broadcast`, `/afk`, `/motd`, `/rules`, `/info`, `/list`, `SignRegistry` + all 24 interactive sign handlers |

---

## Wave 2 — Player, Items, Workstations, World & Admin Commands (Parallelizable, 4 Disjoint Slices)

| Slice | Worker Role | Owned Files | Scope & Ledger Topics |
|---|---|---|---|
| **W2-A: Player State** | `implementer` | `src/player_cmds.rs`, `tests/player_cmds.rs` | `cmd.player.*` (`/gamemode`, `/fly`, `/god`, `/heal`, `/feed`, `/speed`, `/exp`, `/ext`, `/suicide`, `/hat`, `/getpos`, `/compass`, `/depth`, `/near`, `/ping`, `/playtime`, `/ptime`, `/pweather`, `/rest`, `/ice`) |
| **W2-B: Items & Powertools** | `implementer` | `src/item_cmds.rs`, `tests/item_cmds.rs` | `cmd.items.*` (`/give`, `/item`, `/more`, `/repair`, `/enchant`, `/itemdb`, `/itemlore`, `/itemname`, `/clearinventory*`, `/condense`, `/disposal`, `/firework`, `/book`, `/skull`, `/unlimited`, `/powertool*`, `/potion`, `/recipe`) |
| **W2-C: Workstations & World** | `implementer` | `src/world_cmds.rs`, `tests/world_cmds.rs` | `cmd.workstations.*` (7 portable tables) + `cmd.world.*` (`/time`, `/weather`, `/thunder`, `/tree`, `/bigtree`, `/break`, `/spawnmob`, `/spawner`, `/fireball`, `/remove`, `/butcher`, `/killall`) |
| **W2-D: Command Router & Admin** | `implementer` | `src/router.rs`, `src/admin_cmds.rs`, `tests/router_admin.rs` | Unified command dispatch, alias table (all 156 commands + `e`-prefixed aliases), command cost/cooldown middleware, `/essentials`, `/gc`, `/backup` |

---

## Wave 3 — Integration, Parity Verification & Ledger Closure

- Wire all modules in `src/lib.rs` and `src/router.rs`.
- Add `tools/parity_check.py` verifying 191/191 topics in `PARITY_LEDGER.toml` have handlers and automated tests.
- Run `CARGO_TARGET_DIR=/srv/build/t3-target/essentials cargo test` and `cargo clippy`.
