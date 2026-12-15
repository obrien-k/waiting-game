# AGENTS.md — The Waiting Game

## Agent & Quota Rules
- Use a single agent only. Do NOT spawn parallel subagents.
- Read only the files directly relevant to the current task. Check `CLAUDE.md` only when you need deeper architectural context or hit a non-obvious gotcha.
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