pub mod water_boil;

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

use crate::state::HubStateData;
use crate::timekeeping::{
    atomic_write_json, Clock, ElapsedKind, SystemClock, Timekeeper, OFFLINE_SIM_CAP_MS,
};
use water_boil::WaterBoilState;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeGames {
    #[serde(default, rename = "water-boil")]
    pub water_boil: WaterBoilState,
    #[serde(default, rename = "dev-instant")]
    pub dev_instant: Option<WaterBoilState>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeData {
    #[serde(default)]
    pub hub: HubStateData,
    #[serde(default)]
    pub games: RuntimeGames,
    #[serde(default)]
    pub last_accounted_wall_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfflineSummary {
    pub game_id: String,
    pub gold_earned: f64,
    pub crystals_earned: u32,
    pub artifacts: HashMap<String, u32>,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameStateEvent {
    pub game_id: String,
    pub state: serde_json::Value,
}

pub struct RuntimeInner {
    pub data: RuntimeData,
    pub timekeeper: Timekeeper,
    pub open_game_windows: HashSet<String>,
    pub pending_offline_summaries: Vec<OfflineSummary>,
    pub state_path: Option<PathBuf>,
    ticks_since_flush: u32,
}

impl RuntimeInner {
    pub fn new(clock: &dyn Clock, state_path: Option<PathBuf>) -> Self {
        Self {
            data: RuntimeData {
                last_accounted_wall_ms: clock.now_wall_ms(),
                ..Default::default()
            },
            timekeeper: Timekeeper::new(clock),
            open_game_windows: HashSet::new(),
            pending_offline_summaries: Vec::new(),
            state_path,
            ticks_since_flush: 0,
        }
    }

    pub fn is_game_unlocked(&self, game_id: &str) -> bool {
        matches!(
            game_id,
            "water-boil" | "dev-instant" | "dev-paint" | "dev-plant" | "dev-sandbox"
        ) || self.data.hub.unlocked_game_ids.iter().any(|id| id == game_id)
    }

    pub fn flush(&mut self) {
        if let Some(path) = &self.state_path {
            if let Err(e) = atomic_write_json(path, &self.data) {
                eprintln!("Failed to persist runtime_state.json: {e}");
            }
        }
        self.ticks_since_flush = 0;
    }

    fn credit_rewards(&mut self, gold: f64, crystals: u32) -> bool {
        let mut changed = false;
        if gold > 0.0 {
            self.data.hub.gold.balance += gold;
            self.data.hub.gold.lifetime_earned += gold;
            changed = true;
        }
        if crystals > 0 {
            self.data.hub.crystals.count += crystals;
            changed = true;
        }
        changed
    }

    /// Reconciles offline time from `last_accounted_wall_ms` to `now_wall_ms` (capped at 8h).
    pub fn reconcile_offline(&mut self, clock: &dyn Clock) -> Vec<OfflineSummary> {
        let now_wall = clock.now_wall_ms();
        let elapsed_ms = Timekeeper::offline_elapsed_ms(self.data.last_accounted_wall_ms, now_wall);
        self.data.last_accounted_wall_ms = now_wall;

        if elapsed_ms <= 5_000 {
            self.flush();
            return Vec::new();
        }

        let mut summaries = Vec::new();
        if self.is_game_unlocked("water-boil") {
            let res = self
                .data
                .games
                .water_boil
                .simulate_auto_reset(elapsed_ms, now_wall);
            if res.gold_earned > 0.0 || res.crystals_earned > 0 {
                self.credit_rewards(res.gold_earned, res.crystals_earned);
                summaries.push(OfflineSummary {
                    game_id: "water-boil".to_string(),
                    gold_earned: res.gold_earned,
                    crystals_earned: res.crystals_earned,
                    artifacts: HashMap::new(),
                    elapsed_ms,
                });
            }
        }

        #[cfg(debug_assertions)]
        if let Some(dev_wb) = self.data.games.dev_instant.as_mut() {
            dev_wb.heater_watts = 50_000.0;
            let res = dev_wb.simulate_auto_reset(elapsed_ms, now_wall);
            if res.gold_earned > 0.0 {
                self.credit_rewards(res.gold_earned, res.crystals_earned);
            }
        }

        self.flush();
        summaries
    }

    /// Advances all unlocked built-in games by one `Timekeeper` step.
    /// Returns `(changed_game_ids, hub_changed, sleep_summaries)`.
    pub fn step_all(
        &mut self,
        clock: &dyn Clock,
    ) -> (Vec<String>, bool, Vec<OfflineSummary>) {
        let step = self.timekeeper.step(clock);
        let now_wall = clock.now_wall_ms();
        self.data.last_accounted_wall_ms = now_wall;

        if step.delta_ms == 0 {
            return (Vec::new(), false, Vec::new());
        }

        let is_sleep = step.kind == ElapsedKind::SleepOrOffline;
        let mut changed_games = Vec::new();
        let mut hub_changed = false;
        let mut sleep_summaries = Vec::new();

        // water-boil
        if self.is_game_unlocked("water-boil") {
            let auto_reset = is_sleep || !self.open_game_windows.contains("water-boil");
            let res = if auto_reset && (is_sleep || self.data.games.water_boil.is_boiling) {
                self.data
                    .games
                    .water_boil
                    .simulate_auto_reset(step.delta_ms, now_wall)
            } else {
                let r = self.data.games.water_boil.tick(step.delta_ms, now_wall);
                if !self.open_game_windows.contains("water-boil")
                    && self.data.games.water_boil.is_boiling
                {
                    self.data.games.water_boil.reset(now_wall);
                }
                r
            };

            if self.credit_rewards(res.gold_earned, res.crystals_earned) {
                hub_changed = true;
            }
            if is_sleep && (res.gold_earned > 0.0 || res.crystals_earned > 0) {
                sleep_summaries.push(OfflineSummary {
                    game_id: "water-boil".to_string(),
                    gold_earned: res.gold_earned,
                    crystals_earned: res.crystals_earned,
                    artifacts: HashMap::new(),
                    elapsed_ms: step.delta_ms.min(OFFLINE_SIM_CAP_MS),
                });
            }
            changed_games.push("water-boil".to_string());
        }

        // dev-instant (debug only)
        #[cfg(debug_assertions)]
        if let Some(dev_wb) = self.data.games.dev_instant.as_mut() {
            dev_wb.heater_watts = 50_000.0;
            let auto_reset = is_sleep || !self.open_game_windows.contains("dev-instant");
            let res = if auto_reset && (is_sleep || dev_wb.is_boiling) {
                dev_wb.simulate_auto_reset(step.delta_ms, now_wall)
            } else {
                let r = dev_wb.tick(step.delta_ms, now_wall);
                if !self.open_game_windows.contains("dev-instant") && dev_wb.is_boiling {
                    dev_wb.reset(now_wall);
                }
                r
            };
            if self.credit_rewards(res.gold_earned, res.crystals_earned) {
                hub_changed = true;
            }
            changed_games.push("dev-instant".to_string());
        }

        self.ticks_since_flush += 1;
        if hub_changed || is_sleep || self.ticks_since_flush >= 10 {
            self.flush();
        }

        (changed_games, hub_changed, sleep_summaries)
    }

    pub fn game_state_json(&mut self, game_id: &str) -> Option<serde_json::Value> {
        match game_id {
            "water-boil" => serde_json::to_value(&self.data.games.water_boil).ok(),
            #[cfg(debug_assertions)]
            "dev-instant" => {
                let entry = self.data.games.dev_instant.get_or_insert_with(|| WaterBoilState {
                    heater_watts: 50_000.0,
                    ..Default::default()
                });
                entry.heater_watts = 50_000.0;
                serde_json::to_value(entry).ok()
            }
            _ => None,
        }
    }
}

pub struct SimRuntime {
    pub inner: Arc<Mutex<RuntimeInner>>,
    pub clock: Arc<dyn Clock>,
    shutdown: Arc<AtomicBool>,
}

impl SimRuntime {
    pub fn new() -> Self {
        let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
        let inner = Arc::new(Mutex::new(RuntimeInner::new(clock.as_ref(), None)));
        Self {
            inner,
            clock,
            shutdown: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Loads `runtime_state.json` (or migrates from v0.3.3 `hub.json` + `saves/*.json`),
    /// reconciles offline progress, and starts the 1 Hz background simulation thread.
    pub fn start(&self, app: &AppHandle) {
        if let Ok(data_dir) = app.path().app_data_dir() {
            let state_path = data_dir.join("runtime_state.json");
            let loaded_data = load_or_migrate(&data_dir, &state_path, self.clock.now_wall_ms());

            let summaries = {
                let mut guard = self.inner.lock().unwrap();
                guard.state_path = Some(state_path);
                guard.data = loaded_data;
                guard.timekeeper = Timekeeper::new(self.clock.as_ref());
                let summaries = guard.reconcile_offline(self.clock.as_ref());
                guard.pending_offline_summaries.extend(summaries.clone());
                summaries
            };

            for s in summaries {
                let _ = app.emit("offline-summary", &s);
            }
        }

        let inner = Arc::clone(&self.inner);
        let clock = Arc::clone(&self.clock);
        let shutdown = Arc::clone(&self.shutdown);
        let handle = app.clone();

        std::thread::spawn(move || {
            while !shutdown.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_secs(1));
                if shutdown.load(Ordering::Relaxed) {
                    break;
                }

                let (events, hub_snapshot, sleep_summaries) = {
                    let mut guard = inner.lock().unwrap();
                    let (changed_games, hub_changed, summaries) = guard.step_all(clock.as_ref());
                    let mut events = Vec::new();
                    for id in changed_games {
                        if let Some(state) = guard.game_state_json(&id) {
                            events.push(GameStateEvent { game_id: id, state });
                        }
                    }
                    let hub_snapshot = if hub_changed {
                        Some(guard.data.hub.clone())
                    } else {
                        None
                    };
                    (events, hub_snapshot, summaries)
                };

                for ev in events {
                    let _ = handle.emit("game-state-updated", &ev);
                }
                if let Some(hub) = hub_snapshot {
                    let _ = handle.emit("hub-state-updated", &hub);
                }
                for s in sleep_summaries {
                    let _ = handle.emit("offline-summary", &s);
                }
            }
        });
    }

    pub fn stop_and_flush(&self) {
        self.shutdown.store(true, Ordering::Relaxed);
        let mut guard = self.inner.lock().unwrap();
        guard.flush();
    }
}

impl Default for SimRuntime {
    fn default() -> Self {
        Self::new()
    }
}

fn load_or_migrate(data_dir: &PathBuf, state_path: &PathBuf, now_wall_ms: u64) -> RuntimeData {
    if let Ok(contents) = fs::read_to_string(state_path) {
        if let Ok(data) = serde_json::from_str::<RuntimeData>(&contents) {
            return data;
        }
    }

    // One-time migration from v0.3.3 `hub.json` and `saves/*.json`
    let mut data = RuntimeData {
        last_accounted_wall_ms: now_wall_ms,
        ..Default::default()
    };

    if let Ok(hub_str) = fs::read_to_string(data_dir.join("hub.json")) {
        if let Ok(hub) = serde_json::from_str::<HubStateData>(&hub_str) {
            data.hub = hub;
        }
    }

    if let Ok(wb_str) = fs::read_to_string(data_dir.join("saves").join("water-boil.json")) {
        if let Ok(wb) = serde_json::from_str::<WaterBoilState>(&wb_str) {
            if wb.last_save_at > 0 {
                data.last_accounted_wall_ms = wb.last_save_at;
            }
            data.games.water_boil = wb;
        }
    }

    data
}

// ─── Tauri Commands ──────────────────────────────────────────────────────────

#[tauri::command]
pub fn get_game_state(app: AppHandle, game_id: String) -> Result<serde_json::Value, String> {
    let rt = app.state::<SimRuntime>();
    let mut guard = rt.inner.lock().unwrap();
    guard
        .game_state_json(&game_id)
        .ok_or_else(|| format!("Game '{game_id}' is not managed by native simulation"))
}

#[tauri::command]
pub fn game_reset(app: AppHandle, game_id: String) -> Result<serde_json::Value, String> {
    let rt = app.state::<SimRuntime>();
    let now_wall = rt.clock.now_wall_ms();
    let state = {
        let mut guard = rt.inner.lock().unwrap();
        match game_id.as_str() {
            "water-boil" => guard.data.games.water_boil.reset(now_wall),
            #[cfg(debug_assertions)]
            "dev-instant" => {
                if let Some(dev_wb) = guard.data.games.dev_instant.as_mut() {
                    dev_wb.reset(now_wall);
                    dev_wb.heater_watts = 50_000.0;
                }
            }
            _ => return Err(format!("Unsupported game '{game_id}'")),
        }
        guard.flush();
        guard
            .game_state_json(&game_id)
            .ok_or_else(|| "Failed to serialize state".to_string())?
    };

    let _ = app.emit(
        "game-state-updated",
        &GameStateEvent {
            game_id,
            state: state.clone(),
        },
    );
    Ok(state)
}

#[tauri::command]
pub fn game_select_upgrade(
    app: AppHandle,
    game_id: String,
    upgrade_id: String,
) -> Result<serde_json::Value, String> {
    let rt = app.state::<SimRuntime>();
    let state = {
        let mut guard = rt.inner.lock().unwrap();
        match game_id.as_str() {
            "water-boil" => {
                if !guard
                    .data
                    .games
                    .water_boil
                    .owned_upgrade_ids
                    .contains(&upgrade_id)
                {
                    return Err("Upgrade not owned".to_string());
                }
                guard.data.games.water_boil.apply_upgrade(&upgrade_id);
            }
            #[cfg(debug_assertions)]
            "dev-instant" => {
                if let Some(dev_wb) = guard.data.games.dev_instant.as_mut() {
                    if !dev_wb.owned_upgrade_ids.contains(&upgrade_id) {
                        return Err("Upgrade not owned".to_string());
                    }
                    dev_wb.apply_upgrade(&upgrade_id);
                    dev_wb.heater_watts = 50_000.0;
                }
            }
            _ => return Err(format!("Unsupported game '{game_id}'")),
        }
        guard.flush();
        guard
            .game_state_json(&game_id)
            .ok_or_else(|| "Failed to serialize state".to_string())?
    };

    let _ = app.emit(
        "game-state-updated",
        &GameStateEvent {
            game_id,
            state: state.clone(),
        },
    );
    Ok(state)
}

#[tauri::command]
pub fn game_purchase_upgrade(
    app: AppHandle,
    game_id: String,
    upgrade_id: String,
    cost: f64,
) -> Result<serde_json::Value, String> {
    let rt = app.state::<SimRuntime>();
    let (state, hub) = {
        let mut guard = rt.inner.lock().unwrap();
        if guard.data.hub.gold.balance < cost {
            return Err("Insufficient gold".to_string());
        }
        match game_id.as_str() {
            "water-boil" => {
                if !guard
                    .data
                    .games
                    .water_boil
                    .owned_upgrade_ids
                    .contains(&upgrade_id)
                {
                    guard.data.hub.gold.balance -= cost;
                    guard
                        .data
                        .games
                        .water_boil
                        .owned_upgrade_ids
                        .push(upgrade_id.clone());
                }
                guard.data.games.water_boil.apply_upgrade(&upgrade_id);
            }
            #[cfg(debug_assertions)]
            "dev-instant" => {
                let data = &mut guard.data;
                let dev_wb = data.games.dev_instant.get_or_insert_with(|| WaterBoilState {
                    heater_watts: 50_000.0,
                    ..Default::default()
                });
                if !dev_wb.owned_upgrade_ids.contains(&upgrade_id) {
                    data.hub.gold.balance -= cost;
                    dev_wb.owned_upgrade_ids.push(upgrade_id.clone());
                }
                dev_wb.apply_upgrade(&upgrade_id);
                dev_wb.heater_watts = 50_000.0;
            }
            _ => return Err(format!("Unsupported game '{game_id}'")),
        }
        guard.flush();
        let st = guard
            .game_state_json(&game_id)
            .ok_or_else(|| "Failed to serialize state".to_string())?;
        (st, guard.data.hub.clone())
    };

    let _ = app.emit("hub-state-updated", &hub);
    let _ = app.emit(
        "game-state-updated",
        &GameStateEvent {
            game_id,
            state: state.clone(),
        },
    );
    Ok(state)
}

#[tauri::command]
pub fn set_game_window_open(app: AppHandle, game_id: String, open: bool) {
    let rt = app.state::<SimRuntime>();
    let mut guard = rt.inner.lock().unwrap();
    if open {
        guard.open_game_windows.insert(game_id);
    } else {
        guard.open_game_windows.remove(&game_id);
    }
}

#[tauri::command]
pub fn take_offline_summaries(app: AppHandle) -> Vec<OfflineSummary> {
    let rt = app.state::<SimRuntime>();
    let mut guard = rt.inner.lock().unwrap();
    std::mem::take(&mut guard.pending_offline_summaries)
}

#[tauri::command]
pub fn get_monotonic_ms(app: AppHandle) -> u64 {
    let rt = app.state::<SimRuntime>();
    rt.clock.now_mono_ms()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timekeeping::MockClock;

    #[test]
    fn runtime_60s_active_plus_30s_sleep_equals_90s_and_no_double_reward() {
        let dir = std::env::temp_dir().join(format!("wg_sim_test_{}", std::process::id()));
        let path = dir.join("runtime_state.json");
        let _ = fs::remove_dir_all(&dir);

        let clock = MockClock::new(0, 1_700_000_000_000);
        let mut rt = RuntimeInner::new(&clock, Some(path.clone()));
        rt.open_game_windows.insert("water-boil".to_string());

        // 60s active
        for _ in 0..60 {
            clock.advance_both(1_000);
            rt.step_all(&clock);
        }
        // 30s sleep
        clock.advance_wall_only(30_000);
        rt.step_all(&clock);

        let expected_temp = 20.0 + (50.0 * 90.0) / (0.5 * 4182.0);
        assert!((rt.data.games.water_boil.current_temp - expected_temp).abs() < 1e-9);
        assert_eq!(rt.data.last_accounted_wall_ms, 1_700_000_090_000);

        // Reload from disk at the same wall timestamp -> 0 offline progress, no duplicate gold
        let reloaded_data: RuntimeData =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let mut rt2 = RuntimeInner::new(&clock, Some(path.clone()));
        rt2.data = reloaded_data;
        let summaries = rt2.reconcile_offline(&clock);
        assert!(summaries.is_empty());
        assert!((rt2.data.games.water_boil.current_temp - expected_temp).abs() < 1e-9);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn locked_game_is_ineligible_for_progression() {
        let clock = MockClock::new(0, 1_700_000_000_000);
        let rt = RuntimeInner::new(&clock, None);
        assert!(!rt.is_game_unlocked("plant-grow"));
        assert!(!rt.is_game_unlocked("paint-dry"));
        assert!(rt.is_game_unlocked("water-boil"));
    }

    #[test]
    fn background_auto_resets_while_open_window_waits_for_reset() {
        let clock = MockClock::new(0, 1_700_000_000_000);
        let mut rt = RuntimeInner::new(&clock, None);
        rt.data.games.water_boil.heater_watts = 50_000.0;
        rt.open_game_windows.insert("water-boil".to_string());

        // Open window: boils in 4s, stops at is_boiling = true
        for _ in 0..10 {
            clock.advance_both(1_000);
            rt.step_all(&clock);
        }
        assert!(rt.data.games.water_boil.is_boiling);
        assert_eq!(rt.data.games.water_boil.total_boils, 1);
        assert_eq!(rt.data.hub.gold.balance, 5.0);

        // Close window: background ticks reset & continue boiling
        rt.open_game_windows.remove("water-boil");
        for _ in 0..10 {
            clock.advance_both(1_000);
            rt.step_all(&clock);
        }
        assert!(rt.data.games.water_boil.total_boils >= 3);
        assert!(rt.data.hub.gold.balance >= 15.0);
    }
}
