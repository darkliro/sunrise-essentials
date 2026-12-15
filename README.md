# sunrise-essentials

First-party, modular EssentialsX-parity plugin for Sunrise servers, built on
`sunrise-plugin-sdk` 8.1.2.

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

## Development

```bash
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
```
