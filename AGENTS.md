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
- **State:** Rust (`src-tauri/src/state.rs`) is the single writer for gold/crystals/artifacts. `BroadcastChannel` syncs high-frequency UI ticks; Tauri events handle crediting/lifecycle.
- **Timers:** Game loops must use `setInterval` (250 ms), never `requestAnimationFrame` (windows tick while unfocused).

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