# ReproSwitch

A **test plugin** to reproduce two Pumpkin fixes in game. **Never put it on a live server.** MIT, not a port.

Ops only: `/repro` (permission node `ReproSwitch:repro`). Both switches start off and are not saved.

- `/repro` shows both states.
- `/repro keepinv on|off`: sets `keep_inventory` on every player death.
- `/repro orb on|off`: cancels experience orb pickups.

Needs the v0.2 plugin API and `[plugins.overrides.ReproSwitch] allow_unsigned = true` in `pumpkin.toml`.
