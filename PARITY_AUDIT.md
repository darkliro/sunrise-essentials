# EssentialsX Parity Audit for `sunrise-essentials`

- **Date:** 2026-12-09
- **Oracle:** `/tmp/upstream-essentialsx` (`https://github.com/EssentialsX/Essentials`, shallow clone)
- **Ledger:** `PARITY_LEDGER.toml` — **191 topics** (`156` commands, `24` interactive signs, `11` core subsystems)
- **Current coverage:** `64 / 191` (`33.5%`) — `52 / 156` commands, `5 / 24` signs, `7 / 11` subsystems, verified by the integration tests listed in §4.

## 1. Upstream Module Scope

| Upstream Module | Commands | Role in `sunrise-essentials` |
|---|---:|---|
| `Essentials` | 153 | Core commands, homes, warps, TPA/teleport, economy, kits, moderation, chat/msg/mail/nick, items, signs, config/messages |
| `EssentialsSpawn` | 2 | `/spawn`, `/setspawn`, first-join newbie spawn & respawn hooks |
| `EssentialsChat` | 1 | `/toggleshout`, group/world chat formatting, local/shout radius, nickname/color permissions |
| `EssentialsProtect` / `AntiBuild` / `GeoIP` / `Discord` / `XMPP` | 0 (in scope) | Out of core parity scope (explicit non-goals or optional future crates) |

## 2. Core Subsystem Breakdown

| Category | Topics | Weight-3 Core Surface |
|---|---:|---|
| `config` | 4 | `config.yml` settings & reload, `messages` i18n catalog & color formatting, `userdata` persistence, permission resolver |
| `homes` | 3 | `/home`, `/sethome`, `/delhome` + multi-home permission limits (`essentials.sethome.multiple.<group>`) |
| `warps` | 4 | `/warp`, `/setwarp`, `/delwarp`, `/warpinfo` + per-warp permissions & hidden warps |
| `spawn` | 2 | `/spawn`, `/setspawn` + per-group spawns, newbie spawn, respawn priority |
| `teleport` | 21 | Shared teleport engine (warmup, cancel-on-move, cooldown, safe-tp, `/back`) + `/tp`, `/tpa`, `/tpahere`, `/tpaccept`, `/tpdeny`, `/tpacancel`, `/tpauto`, `/tphere`, `/tpall`, `/tpaall`, `/tpo`, `/tpohere`, `/tppos`, `/tpr`, `/tptoggle`, `/top`, `/bottom`, `/jump`, `/world` |
| `economy` | 11 | Currency ledger (atomic balances, min/max, starting balance, command costs), **Vault bridge** (`sunrise-vault` Economy trait adapter), `/balance`, `/balancetop`, `/eco`, `/pay`, `/paytoggle`, `/payconfirmtoggle`, `/worth`, `/setworth`, `/sell` |
| `kits` | 6 | Kit definitions, cooldown persistence, newbie kit, `/kit`, `/createkit`, `/delkit`, `/showkit`, `/kitreset` |
| `moderation` | 28 | Runtime enforcement (mute, jail, ban/tempban/banip/tempbanip, AFK, vanish), `/ban`, `/tempban`, `/unban`, `/banip`, `/tempbanip`, `/unbanip`, `/kick`, `/kickall`, `/mute`, `/togglejail`, `/setjail`, `/deljail`, `/jails`, `/seen`, `/whois`, `/sudo`, `/vanish`, `/invsee`, `/enderchest`, `/socialspy`, fun/punish commands |
| `chat` | 21 | Chat formatter (templates, local/shout radius, nick prefix, color perms), `/msg`, `/r`, `/mail`, `/nick`, `/realname`, `/ignore`, `/me`, `/broadcast`, `/broadcastworld`, `/helpop`, `/msgtoggle`, `/rtoggle`, `/toggleshout`, `/afk`, `/motd`, `/rules`, `/info`, `/help`, `/list`, `/customtext` |
| `signs` | 26 | Sign framework (`[Tag]` parsing, `SignProtection`, cost/trade execution), `/editsign`, and all 24 sign types (`anvil`, `balance`, `buy`, `cartography`, `disposal`, `enchant`, `free`, `gamemode`, `grindstone`, `heal`, `info`, `kit`, `loom`, `mail`, `randomteleport`, `repair`, `sell`, `smithing`, `spawnmob`, `time`, `trade`, `warp`, `weather`, `workbench`) |
| `player` | 20 | `/gamemode`, `/fly`, `/god`, `/heal`, `/feed`, `/speed`, `/exp`, `/ext`, `/suicide`, `/hat`, `/getpos`, `/compass`, `/depth`, `/near`, `/ping`, `/playtime`, `/ptime`, `/pweather`, `/rest`, `/ice` |
| `items` | 21 | `/give`, `/item`, `/more`, `/repair`, `/enchant`, `/itemdb`, `/itemlore`, `/itemname`, `/clearinventory`, `/clearinventoryconfirmtoggle`, `/condense`, `/disposal`, `/firework`, `/book`, `/skull`, `/unlimited`, `/powertool*`, `/potion`, `/recipe` |
| `workstations` | 7 | `/workbench`, `/anvil`, `/cartographytable`, `/grindstone`, `/loom`, `/smithingtable`, `/stonecutter` |
| `world` | 10 | `/time`, `/weather`, `/thunder`, `/tree`, `/bigtree`, `/break`, `/spawnmob`, `/spawner`, `/fireball`, `/remove`, `/butcher`, `/killall` |
| `admin` / `misc` | 7 | `/essentials`, `/gc`, `/backup`, plus remaining utility commands |

## 3. Sunrise Platform Mapping

| EssentialsX / Bukkit Concept | `sunrise-essentials` Equivalent |
|---|---|
| `Bukkit` / `Player` / `Server` | `ServerHost` trait (platform-agnostic adapter boundary; unit-tested with `MockHost`) |
| `Vault` `Economy` API | `VaultEconomyBridge` implementing `sunrise-vault` economy trait (and standalone `EconomyService`) |
| YAML (`config.yml`, `userdata/*.yml`, `warps/*.yml`, `kits.yml`) | Serde-backed TOML/JSON/YAML-compatible persistence in `src/storage.rs` |
| `messages_en.properties` | `MessageCatalog` in `src/messages.rs` with `{0}`/`{1}` placeholders & legacy `&`/`&#RRGGBB` formatting |
| Bukkit Scheduler | Deterministic tick/clock trait (`Clock` + `TeleportScheduler`) for zero-sleep unit tests |

## 4. Implementation Status (verified by integration tests)

Every topic below is `status = "done"` in `PARITY_LEDGER.toml` and carries the
named test in its `tests` field. Rows without a test remain `todo`.

| Test file | Test | Topics |
|---|---|---|
| `tests/teleport_locations.rs` | `homes_crud_limits_and_bed_fallback` | `cmd.homes.home`, `cmd.homes.sethome`, `cmd.homes.delhome` |
| `tests/teleport_locations.rs` | `warps_crud_info_permissions_and_cost` | `cmd.warps.warp`, `cmd.warps.setwarp`, `cmd.warps.delwarp`, `cmd.warps.warpinfo` |
| `tests/teleport_locations.rs` | `spawn_groups_and_default_fallback` | `cmd.spawn.spawn`, `cmd.spawn.setspawn` |
| `tests/teleport_locations.rs` | `teleport_warmup_cancel_on_move_and_cooldown` | `sys.teleport.engine` |
| `tests/teleport_locations.rs` | `tpa_tpahere_tpaccept_tpdeny_tpacancel_tpauto_tptoggle_and_expiry` | `cmd.teleport.tpa`, `cmd.teleport.tpahere`, `cmd.teleport.tpaccept`, `cmd.teleport.tpdeny`, `cmd.teleport.tpacancel`, `cmd.teleport.tpauto`, `cmd.teleport.tptoggle`, `cmd.teleport.tpaall`, `cmd.teleport.tp`, `cmd.teleport.tpo` |
| `tests/teleport_locations.rs` | `back_safe_tp_and_direct_navigation_commands` | `cmd.teleport.back`, `cmd.teleport.top`, `cmd.teleport.bottom`, `cmd.teleport.jump`, `cmd.teleport.tppos`, `cmd.teleport.world`, `cmd.teleport.tpr`, `cmd.teleport.tpall`, `sys.teleport.engine` |
| `tests/economy_kits.rs` | `economy_ledger_and_vault_bridge_registration` | `sys.economy.ledger`, `sys.economy.vault_bridge` |
| `tests/economy_kits.rs` | `vault_backed_bal_pay_eco_and_baltop` | `sys.economy.ledger`, `sys.economy.vault_bridge`, `cmd.economy.balance`, `cmd.economy.pay`, `cmd.economy.paytoggle`, `cmd.economy.eco`, `cmd.economy.balancetop` |
| `tests/economy_kits.rs` | `kits_create_claim_cooldowns_and_onetime` | `cmd.kits.kit`, `cmd.kits.createkit`, `cmd.kits.delkit`, `cmd.kits.kitreset`, `sys.kits.cooldowns` |
| `tests/moderation_chat_signs.rs` | `mute_jail_tempban_and_kick_lifecycle` | `cmd.moderation.mute`, `cmd.moderation.togglejail`, `cmd.moderation.setjail`, `cmd.moderation.tempban`, `cmd.moderation.unban`, `cmd.moderation.kick`, `sys.moderation.enforcement` |
| `tests/moderation_chat_signs.rs` | `vanish_god_fly_heal_and_feed_states` | `cmd.moderation.vanish`, `cmd.player.god`, `cmd.player.fly`, `cmd.player.heal`, `cmd.player.feed` |
| `tests/moderation_chat_signs.rs` | `nick_msg_reply_ignore_and_afk_flows` | `cmd.chat.nick`, `cmd.chat.msg`, `cmd.chat.r`, `cmd.chat.ignore`, `cmd.chat.afk`, `sys.chat.formatter` |
| `tests/moderation_chat_signs.rs` | `interactive_sign_parsing_and_dispatch` | `sign.buy`, `sign.warp`, `sign.kit`, `sign.heal`, `sign.repair`, `sys.signs.framework` |

Not yet covered and therefore still `todo`: the remaining commands, 19 signs,
the message catalog, config reload/validation, userdata persistence, the
permission resolver, and `sys.core.messages` / `sys.core.config` /
`sys.core.permissions` / `sys.core.userdata`.
