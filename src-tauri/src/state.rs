use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};

use crate::sim::SimRuntime;

// Milliseconds since the Unix epoch as f64, matching JS `Date.now()` so
// artifact timestamps line up with the frontend's `acquiredAt` convention.
fn js_now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as f64)
        .unwrap_or(0.0)
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoldLedger {
    pub balance: f64,
    pub lifetime_earned: f64,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrystalLedger {
    pub count: u32,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactEntry {
    pub count: u32,
    pub first_acquired_at: f64,
    pub last_acquired_at: f64,
}

// Hoard model: one artifact per completion, aggregated to a count per type so
// hub.json stays small even after thousands of fast completions. Keyed by
// fully-qualified artifact type id (e.g. "plant-grow:oak"). Display metadata
// (name/emoji/buff) lives in the TS catalog, not here.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactLedger {
    pub entries: HashMap<String, ArtifactEntry>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HubStateData {
    pub gold: GoldLedger,
    pub crystals: CrystalLedger,
    pub artifacts: ArtifactLedger,
    pub installed_game_ids: Vec<String>,
    pub unlocked_game_ids: Vec<String>,
}

// Commands — all hub mutations operate on SimRuntime's unified Mutex and
// flush atomically to `runtime_state.json` alongside game states.

#[tauri::command]
pub fn get_hub_state(app: AppHandle) -> HubStateData {
    let rt = app.state::<SimRuntime>();
    let guard = rt.inner.lock().unwrap();
    guard.data.hub.clone()
}

#[tauri::command]
pub fn add_gold(app: AppHandle, amount: f64) -> HubStateData {
    let state_res = {
        let rt = app.state::<SimRuntime>();
        let mut guard = rt.inner.lock().unwrap();
        guard.data.hub.gold.balance += amount;
        guard.data.hub.gold.lifetime_earned += amount;
        guard.flush();
        guard.data.hub.clone()
    };
    let _ = app.emit("hub-state-updated", &state_res);
    state_res
}

#[tauri::command]
pub fn spend_gold(app: AppHandle, amount: f64) -> Result<HubStateData, String> {
    let state_res = {
        let rt = app.state::<SimRuntime>();
        let mut guard = rt.inner.lock().unwrap();
        if guard.data.hub.gold.balance < amount {
            return Err("Insufficient gold".to_string());
        }
        guard.data.hub.gold.balance -= amount;
        guard.flush();
        guard.data.hub.clone()
    };
    let _ = app.emit("hub-state-updated", &state_res);
    Ok(state_res)
}

#[tauri::command]
pub fn unlock_game(app: AppHandle, game_id: String, cost: f64) -> Result<HubStateData, String> {
    let state_res = {
        let rt = app.state::<SimRuntime>();
        let mut guard = rt.inner.lock().unwrap();
        if guard.data.hub.unlocked_game_ids.contains(&game_id) {
            return Ok(guard.data.hub.clone());
        }
        if guard.data.hub.gold.balance < cost {
            return Err("Insufficient gold".to_string());
        }
        guard.data.hub.gold.balance -= cost;
        guard.data.hub.unlocked_game_ids.push(game_id);
        guard.flush();
        guard.data.hub.clone()
    };
    let _ = app.emit("hub-state-updated", &state_res);
    Ok(state_res)
}

#[tauri::command]
pub fn reset_hub_state(app: AppHandle) -> HubStateData {
    let state_res = {
        let rt = app.state::<SimRuntime>();
        let now_wall = rt.clock.now_wall_ms();
        let mut guard = rt.inner.lock().unwrap();
        guard.data.hub = HubStateData::default();
        guard.data.games = Default::default();
        guard.data.last_accounted_wall_ms = now_wall;
        guard.flush();
        guard.data.hub.clone()
    };
    let _ = app.emit("hub-state-updated", &state_res);
    state_res
}

#[tauri::command]
pub fn add_crystal(app: AppHandle) -> HubStateData {
    let state_res = {
        let rt = app.state::<SimRuntime>();
        let mut guard = rt.inner.lock().unwrap();
        guard.data.hub.crystals.count += 1;
        guard.flush();
        guard.data.hub.clone()
    };
    let _ = app.emit("hub-state-updated", &state_res);
    state_res
}

#[tauri::command]
pub fn add_artifact(app: AppHandle, artifact_id: String, count: u32) -> HubStateData {
    let state_res = {
        let rt = app.state::<SimRuntime>();
        let mut guard = rt.inner.lock().unwrap();
        let now = js_now_ms();
        let entry = guard
            .data
            .hub
            .artifacts
            .entries
            .entry(artifact_id)
            .or_insert_with(|| ArtifactEntry {
                count: 0,
                first_acquired_at: now,
                last_acquired_at: now,
            });
        entry.count += count;
        entry.last_acquired_at = now;
        guard.flush();
        guard.data.hub.clone()
    };
    let _ = app.emit("hub-state-updated", &state_res);
    state_res
}

#[tauri::command]
pub fn set_installed_games(app: AppHandle, game_ids: Vec<String>) -> HubStateData {
    let state_res = {
        let rt = app.state::<SimRuntime>();
        let mut guard = rt.inner.lock().unwrap();
        guard.data.hub.installed_game_ids = game_ids;
        guard.flush();
        guard.data.hub.clone()
    };
    let _ = app.emit("hub-state-updated", &state_res);
    state_res
}

#[tauri::command]
pub fn hydrate_hub_state(app: AppHandle) -> HubStateData {
    let rt = app.state::<SimRuntime>();
    let guard = rt.inner.lock().unwrap();
    guard.data.hub.clone()
}
