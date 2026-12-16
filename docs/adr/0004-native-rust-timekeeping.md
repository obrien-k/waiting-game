# ADR 0004: Native Rust Timekeeping & Simulation for Built-in Games

- **Status:** Accepted (v0.4.0)
- **Date:** 2026-12-15
- **Deciders:** @obrien-k
- **Related:** [ADR 0002](./0002-two-tier-plugin-sandbox.md)

## Context

In v0.3.3, game progression was driven by a 250 ms `setInterval` (`GameTicker` in `src/engine/ticker.ts`) inside each game window's WebView, with wake-up catch-up routed through `plugin.hydrateState()`. This architecture had three structural defects:

1. **WebView timer throttling and suspension:** OS power management (macOS App Nap / WKWebView background throttling, Windows WebView2 Efficiency Mode, Linux WebKitGTK) throttles or suspends `setInterval` when windows are minimized, occluded, or unfocused. Closed/unfocused games had no running ticker at all.
2. **Double-counted wake progression (150s vs. 90s):** `usePluginTicker` discarded `elapsedMs` from `GameTicker.onWake(elapsedMs)` and passed in-memory `stateRef.current` to `hydrateState()`. Because `water-boil`, `paint-dry`, and `plant-grow` only updated `lastSaveAt` on completion (and `saveGame()` only stamped `lastSaveAt` on disk), `calculateOfflineProgress` re-simulated active time since the last completion/hydrate on top of already-simulated state.
3. **Split-brain persistence and non-atomic crediting:** Game state lived in `saves/<gameId>.json` (written by WebViews) while currencies lived in `hub.json` (written by Rust). Rewards crossed `GameWindow -> Tauri event -> HubApp -> invoke("add_gold")`. Crashes or unmounted listeners could drop or duplicate rewards.

## Decision

We adopt **Option 2: Rust-owned timekeeping and native simulation for all built-in games**, while preserving the React `MiniGamePlugin` / `Component` presentation interface and keeping Tier-2 third-party plugins sandboxed in `IframeGameShell`.

### 1. Crash-Consistent Persistence Across Game State and Currency

Independent atomic file renames of `saves/<gameId>.json` and `hub.json` are **insufficient**: a crash between renaming `hub.json` (gold credited) and renaming `saves/<gameId>.json` (`last_accounted_wall_ms` updated) would either double-credit gold on restart or permanently lose earned gold.

- **Single unified state file:** All authoritative hub ledgers (`gold`, `crystals`, `artifacts`, `installed_game_ids`, `unlocked_game_ids`) and all built-in game states (`games: HashMap<String, GameSaveState>`) are persisted together in a single file: `AppData/runtime_state.json`.
- **Atomic write-and-rename:** Every persistence flush writes serialized JSON to a sibling temporary file (`runtime_state.json.tmp`), calls `File::sync_all()`, and atomically renames it over `runtime_state.json`.
- **Migration from v0.3.3:** On first startup when `runtime_state.json` does not exist, Rust imports `hub.json` and any existing `saves/<gameId>.json` files, backfilling `last_accounted_wall_ms` from `lastSaveAt`, and writes `runtime_state.json` atomically. Legacy files are left intact on disk as a rollback safety net.

### 2. Cross-Platform Sleep Detection & Wall-Clock Manipulation

Monotonic clocks behave differently across platforms during system sleep:
- **macOS (`mach_absolute_time` via `std::time::Instant`)**: Pauses during system sleep.
- **Linux (`CLOCK_MONOTONIC` via `std::time::Instant`)**: Pauses during system sleep.
- **Windows (`QueryPerformanceCounter` via `std::time::Instant`)**: Typically advances during sleep/standby, though behavior can vary on virtualized/legacy hardware.

`SystemTime::now()` advances across sleep on all platforms, but can be adjusted backward or forward by the user or NTP.

We inject a `Clock` trait (`now_mono_ms()`, `now_wall_ms()`) and apply the following reconciliation rules on each 1 Hz runtime tick:

1. **Normal awake tick** (`mono_delta <= 5_000 ms` and `wall_delta <= mono_delta + 5_000 ms`):
   - Advance simulation by `mono_delta`. Immune to small NTP slews/steps and backward clock adjustments.
2. **OS sleep detected while open** (`wall_delta > mono_delta + 5_000 ms`, e.g. macOS/Linux sleep):
   - Advance via offline/sleep reconciliation using `min(wall_delta, OFFLINE_SIM_CAP_MS)` (8 hours = `28_800_000 ms`).
3. **Large monotonic gap while open** (`mono_delta > 5_000 ms`, e.g. Windows QPC advancing across sleep or severe process suspension):
   - On macOS, when both clocks continue advancing together for less than eight hours, use the active calculation. App Nap can delay a tick by several seconds while the system is awake. Calling the offline checkout model on each delay rounds away fractional service. Wall-only sleep gaps still follow rule 2.
   - **Ambiguous case:** Without OS power-broadcast hooks (`WM_POWERBROADCAST`), Windows QPC advancing by 2 hours with `wall_delta ≈ 2 hours` is indistinguishable from a 2-hour thread stall.
   - **Fallback behavior:** Conservatively treat any single tick gap `> 5_000 ms` as sleep/suspension reconciliation, advancing by `min(min(wall_delta, mono_delta), OFFLINE_SIM_CAP_MS)` (or `min(mono_delta, OFFLINE_SIM_CAP_MS)` if `wall_delta == 0` due to backward clock adjustment).
4. **Backward wall-clock adjustment (`now_wall < prev_wall`)**:
   - `wall_delta` saturates to `0`. While the app is running, `mono_delta` continues advancing normally with zero lost or negative progression.
   - Across app restart (`now_wall < last_accounted_wall_ms`): `offline_elapsed = 0`. `last_accounted_wall_ms` is reset to `now_wall` after startup reconciliation so subsequent real time is not blocked waiting for the wall clock to catch up.
5. **Forward wall-clock manipulation while open**:
   - **Ambiguous case:** On macOS/Linux, a manual +2 hour system clock jump while the app is open produces `wall_delta = 2h, mono_delta = 1s`, which is indistinguishable from a 2-hour sleep without native OS sleep/wake notifications.
   - **Fallback behavior:** Bounded by `OFFLINE_SIM_CAP_MS` (8 hours) per gap, and `last_accounted_wall_ms` is stamped to `now_wall` so the jump cannot be replayed.
6. **App closed (offline) vs. open in background**:
   - **App closed:** On startup, `offline_elapsed = clamp(now_wall - last_accounted_wall_ms, 0, OFFLINE_SIM_CAP_MS)`.
   - **App open, OS awake:** Driven by `mono_delta` at 1 Hz; **not** subject to the 8-hour offline cap.

### 3. Progression, windows and shutdown

Rust advances every unlocked Wait regardless of focus or visibility. Water, paint and plants automatically restart on completion. Rust calculates the number of whole cycles and carries the remainder into the next cycle, including during capped catch-up. Locked Waits earn nothing.

Each visible WebView shares one native game subscription among its views. Hidden WebViews unsubscribe from game and balance updates and fetch fresh snapshots when shown. Closing a pop-out leaves simulation running while another window remains open. Closing the hub first also leaves any pop-outs running.

The checkout lane credits fractional gold in memory on every tick. The lane and ledger share the next unified checkpoint, at most ten simulation ticks apart. Discrete completions, player mutations and sleep reconciliation still flush immediately. An abrupt process loss can leave up to one checkpoint interval for startup reconciliation under the existing offline rules.

Closing the final window or explicitly quitting exits the app. On normal exit Rust wakes and joins the single simulation worker before writing the final unified checkpoint. No resident simulation is intended after exit. Startup applies the existing eight-hour offline cap.

### 4. Third-Party (Tier-2) Plugins

Tier-2 plugins (`IframeGameShell`) remain sandboxed in `<iframe sandbox="allow-scripts">` with no Rust simulation. Rust exposes `get_monotonic_ms` / host-reconciled elapsed deltas so `IframeGameShell` can notify sandboxed plugins of wake gaps without redesigning the Tier-2 plugin API.

## Consequences

- Built-in games progress reliably when minimized, occluded, unfocused, or in the Hub.
- Currency, crystals, artifacts, and game progression are updated in a single atomic transaction.
- `GameTicker` is no longer authoritative for simulation; shells render Rust state snapshots (with optional 250 ms UI interpolation) and forward user actions via Tauri commands.
