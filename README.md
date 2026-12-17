# sunrise-essentials

A clean-room, modular EssentialsX-compatible plugin for [Sunrise](https://github.com/sunrise-org/sunrise) servers, built on [`sunrise-plugin-sdk`](https://github.com/darkliro/sunrise-plugin-sdk) 8.1.2.

This is a clean-room implementation compatible with EssentialsX. It contains zero upstream Java code.

## Plugin integration

`EssentialsPlugin` implements the SDK `Plugin` lifecycle and registers
`EssentialsService` in the server service registry. It exposes the essentials
command set through the SDK command dispatcher, uses the SDK `EffectHost` and
generation-owned effect tokens for teleport particles/sounds, and unregisters
its Vault economy provider and owned effect/autosave state on disable.

## Persistence

All plugin state under the plugin data directory is persisted as JSON:

- `config.json` — plugin configuration
- `economy.json` — balances and economy state
- `homes.json` — player homes
- `warps.json` — warp definitions
- `spawns.json` — spawn points
- `moderation.json` — mutes, bans, jails, kick records, moderation flags and vitals
- `kits.json` — kit definitions and player claim cooldowns

State is written atomically (temporary file + rename). Mutating commands and
moderation/kit mutations save immediately, a `PlayerQuitEvent` flushes pending
state, and a global-region fixed-rate autosave runs every 6000 ticks (5 minutes)
to persist dirty state. The autosave task is canceled on disable, which also
performs a final save. Writes are skipped when state is clean.

## Building

Requires Rust 1.95 and edition 2024. `sunrise-plugin-sdk` is fetched from GitHub
at tag `v8.1.2` and `sunrise-vault` is fetched from its pinned GitHub revision;
no local sibling checkout is required.

```bash
cargo test --locked --all-targets
cargo clippy --locked --all-targets -- -D warnings
```

## License

PolyForm Shield License 1.0.0, as declared in `Cargo.toml`. This is a
source-available license, not an OSI open-source license.
