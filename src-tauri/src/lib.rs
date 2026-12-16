use tauri::http::{header::CONTENT_TYPE, Response};
use tauri::{Manager, RunEvent};
mod grocery_line;
mod plugin_protocol;
mod sim;
mod state;
mod timekeeping;
use state::{add_artifact, add_crystal, add_gold, get_hub_state, hydrate_hub_state, reset_hub_state, set_installed_games, spend_gold, unlock_game};
use grocery_line::calculate_grocery_line_offline;
use sim::{
    game_purchase_upgrade, game_reset, game_select_upgrade, get_game_state, get_monotonic_ms,
    set_game_window_open, take_offline_summaries, SimRuntime,
};

#[tauri::command]
fn get_open_game_windows(app: tauri::AppHandle) -> Vec<String> {
    app.webview_windows()
        .keys()
        .filter(|label| label.starts_with("game-"))
        .cloned()
        .collect()
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_dialog::init())
        // Tier-2 asset protocol (ADR 0002): serves AppData/plugins/<id>/… scoped
        // strictly to each plugin's own directory. See `plugin_protocol::serve`.
        .register_uri_scheme_protocol("plugin", |ctx, request| {
            let app = ctx.app_handle();
            let path = request.uri().path().to_string();
            match plugin_protocol::serve(app, &path) {
                Ok((mime, bytes)) => Response::builder()
                    .status(200)
                    .header(CONTENT_TYPE, mime)
                    .header("Content-Security-Policy", plugin_protocol::PLUGIN_CONTENT_CSP)
                    .header("X-Content-Type-Options", "nosniff")
                    .body(bytes)
                    .unwrap(),
                Err(code) => Response::builder()
                    .status(code)
                    .body(Vec::new())
                    .unwrap(),
            }
        })
        .manage(SimRuntime::new())
        .setup(|app| {
            app.state::<SimRuntime>().start(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_open_game_windows,
            get_hub_state,
            add_gold,
            spend_gold,
            add_crystal,
            add_artifact,
            unlock_game,
            reset_hub_state,
            set_installed_games,
            hydrate_hub_state,
            calculate_grocery_line_offline,
            get_game_state,
            game_reset,
            game_select_upgrade,
            game_purchase_upgrade,
            set_game_window_open,
            take_offline_summaries,
            get_monotonic_ms
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            // Tauri exits when the final window is destroyed or the user
            // quits. Closing one of several windows keeps simulation alive.
            if let RunEvent::Exit = event {
                app.state::<SimRuntime>().stop_and_flush();
            }
        });
}
