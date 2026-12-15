# AGENTS.md — The Waiting Game

## Contributor Rules
- Use a single agent only. Do NOT spawn parallel subagents.
- Read only the files directly relevant to the current task.
- Make minimal, scoped edits. Do not refactor unrelated code.
- Always run the relevant test/build command before finishing a task.

## Stack & Structure
- **Frontend:** React 18, TypeScript, Vite 5, Tailwind CSS v4, Zustand 5 (`src/`)
- **Backend:** Tauri v2, Rust 2021 (`src-tauri/`)
- **Windows:** `main` (hub in `src/hub/`) and `game-<id>` (frameless always-on-top pop-outs in `src/game-window/`).
- **State:** Rust (`src-tauri/src/sim/mod.rs` and `src-tauri/src/state.rs`) is the authoritative timekeeper, simulator for built-in games, and single writer for `runtime_state.json` (gold/crystals/artifacts/game state). `BroadcastChannel` and Tauri events (`game-state-updated`, `hub-state-updated`) sync presentation to open windows.
- **Timers:** Built-in game simulation runs in Rust (`SimRuntime` at 1 Hz using `Instant` + persisted `SystemTime`); do **not** rely on WebView `setInterval` or `requestAnimationFrame` for background progression, as OS power management throttles/suspends WebView timers.

## Commands
- Dev: `npm run tauri dev`
- Frontend tests: `npm test` (Vitest)
- Rust tests: `cd src-tauri && cargo test`
- Build: `npm run tauri build`

## Target Platform Priorities
1. **macOS Tahoe (macOS 26, Apple Silicon):**
   - Keep `tauri`, `tao`, and `wry` updated to the latest v2 patch releases in `Cargo.lock` to avoid macOS 26 `did_finish_launching` startup panics and AMFI codesign issues.
   - Verify frameless always-on-top pop-out windows and `plugin://` custom protocol assets in both dev and release builds.
2. **Windows 11:**
   - Target the MSVC Rust toolchain (`stable-msvc`) and WebView2.
   - Ensure all file paths, `AppData` save paths, and scripts are cross-platform (no bash-only assumptions or hardcoded `/` separators).
   - Verify `plugin://` custom protocol URLs (WebView2 maps custom schemes differently than WebKit on macOS).

## Product Language & IDs
- The product is **The Waiting Game**. Player-facing copy calls each mini-game a **Wait** and uses **Pop out** for opening its floating window.
- Game titles use the “Waiting …” frame (for example, Waiting for Water to Boil and Waiting in Line). Keep the boredom idiom in the card description.
- Plugin/game IDs are stable persistence and unlock keys. In particular, Waiting in Line keeps the historical ID `amusement-park`.
- Collection shelves are Garden, Menagerie, Cabinet, and Trophy Shelf for flora, fauna, relics, and trophies. They stay hidden until non-empty. “Artifact” is an API term, not player-facing copy.

## Frontend & Window Architecture
- `main` renders `HubApp`; `game-<id>` renders `GameWindowApp` and its game shell. `main.tsx` selects the entry point from the Tauri window label.
- `MiniGamePlugin` is the presentation and fallback interface in `src/engine/types.ts`. Built-in games managed by Rust hydrate from `SimRuntime`; the JavaScript ticker and legacy save files are fallback paths only. Do not reintroduce WebView timers as authoritative progression.
- `BroadcastChannel` (`waiting-game-ticks`) carries presentation snapshots for hub previews. Tauri events carry native state, hub updates, offline summaries, and window lifecycle changes. Native Rust rewards update the same `runtime_state.json` transaction as game state; do not route them through a second authoritative ledger.
- Tier-2 plugins remain sandboxed in `IframeGameShell`. They do not get native Tauri or filesystem access. Use the host broker for allowed privileged actions.

## Window Behavior & Tauri Capabilities
- When dismissing a game window, emit the window-closed notification and call `destroy()`. Do not call `close()` from the close handler: that can retrigger `tauri://close-requested` and cause a double-save/close loop.
- OS close requests and the close button must both update window-open state and emit the close notification before destroying the window.
- Do not put `data-tauri-drag-region` on a container that includes buttons. Start dragging from the title text with `getCurrentWindow().startDragging()` and keep `core:window:allow-start-dragging` in `src-tauri/capabilities/game-window.json`.
- If a Tauri API silently fails in a game window, check `src-tauri/capabilities/game-window.json` for the required permission.

## Game Registration & Simulation
- Native games are registered in `src/store/gameRegistry.ts`; keep the registry and `DEFAULT_INSTALLED_GAME_IDS` in `src/store/hubStore.ts` aligned. The `[DEV]` fixtures must be gated in both places so they do not ship in production.
- Adding a built-in game requires more than a React plugin: add its state and simulation to Rust `RuntimeGames`/`SimRuntime`, reward crediting, persistence, and commands/events as needed, then connect its presentation plugin. Rust remains authoritative for progression and rewards.
- Keep engine calculations pure where practical. `assertPlugin` validates frontend plugin definitions from `src/engine/pluginValidation.ts`; adjust shared limits there rather than per-game.
- The two upgrade axes are independent: **What** selects the active variant or physical object; **How** changes speed/conditions. Buying unlocks an upgrade; owned grouped upgrades can be reselected without another charge. Variant/object changes start a fresh cycle; speed/condition changes preserve progress.
- Model rates according to the game: plant growth uses a duration and condition multiplier; paint drying uses its evaporation model and physical condition fields; water boiling uses energy, volume, and heater watts. Water boil rewards scale as `volume² × 20`.
- Hard modes require at least 172,800 seconds (two days), award exactly one crystal per completion, and ignore speed/condition multipliers. Keep their prerequisites in the upgrade tree. Crystals are lifetime prestige records and are never spent.

## Plugin Security (ADR 0002)
- Only IDs in `TRUSTED_PLUGIN_IDS` may run as native Tier 1 plugins. Everything loaded dynamically is Tier 2, even if its manifest requests `trusted`.
- Authenticate iframe messages with `event.source === iframe.contentWindow`, never `event.origin`; sandbox origins are opaque (`"null"`). Keep validation and permission decisions pure in `src/engine/iframeBroker.ts` and the shell as thin wiring.
- Permissions are deny-by-default. Missing `needsGoldAPI` or `needsArtifactLedger` permission is a hard rejection. Clamp and validate broker inputs.
- The iframe sends a bare artifact ID; the host adds the plugin namespace. A plugin must not be able to mint another plugin’s artifact.
- `plugin://` is the Tier-2 asset channel. Resolve assets through `src-tauri/src/plugin_protocol.rs`, reject traversal and symlink escape, and build URLs with `pluginAssetUrl` in `src/engine/pluginProtocol.ts` for platform-specific hostnames.
- Keep `plugin:` limited to image, media, and frame sources in CSP. Do not allow it in `script-src` or `connect-src`, and do not loosen `script-src` beyond `'self'`.
- Manifests and the `_template` are intended to support future workshop loading. Do not change the manifest schema or trust boundary casually; dynamic content remains Tier 2 unless the host allowlist explicitly says otherwise.

## Game Template & Styling
- Start frontend game work from `src/games/_template/` and its README. It documents variants, upgrades, and frontend plugin structure; for a new built-in game, also complete the Rust simulation and persistence integration described above.
- Keep `index.ts`, `Game.tsx`, `CardThumbnail.tsx`, and engine/state naming consistent when copying the template. Match the plugin ID across its descriptor and manifest.
- Tailwind v4 styles use the `@theme` block in `src/styles/globals.css`. Prefer theme variables such as `var(--color-surface)` and `var(--color-gold)` over hardcoded colors. Use the display and mono font variables for UI text and numeric values.
