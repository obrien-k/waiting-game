mod cycles;
pub mod grocery_line;
pub mod paint_dry;
pub mod plant_grow;
pub mod water_boil;

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

use crate::state::{ArtifactEntry, HubStateData};
use crate::timekeeping::{
    atomic_write_json, Clock, ElapsedKind, SystemClock, Timekeeper, OFFLINE_SIM_CAP_MS,
};
use grocery_line::GroceryLineState;
use paint_dry::PaintDryState;
use plant_grow::PlantGrowState;
use water_boil::WaterBoilState;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeGames {
    #[serde(default, rename = "water-boil")]
    pub water_boil: WaterBoilState,
    #[serde(default, rename = "paint-dry")]
    pub paint_dry: PaintDryState,
    #[serde(default, rename = "plant-grow")]
    pub plant_grow: PlantGrowState,
    #[serde(default, rename = "amusement-park")]
    pub amusement_park: GroceryLineState,
    #[serde(default, rename = "dev-instant")]
    pub dev_instant: Option<WaterBoilState>,
    #[serde(default, rename = "dev-paint")]
    pub dev_paint: Option<PaintDryState>,
    #[serde(default, rename = "dev-plant")]
    pub dev_plant: Option<PlantGrowState>,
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
            let count = &mut self.data.hub.crystals.count;
            *count = count.saturating_add(crystals);
            changed = true;
        }
        changed
    }

    fn credit_artifacts(&mut self, artifacts: &HashMap<String, u32>, now_wall_ms: u64) -> bool {
        if artifacts.is_empty() {
            return false;
        }
        let now = now_wall_ms as f64;
        for (id, count) in artifacts {
            let entry = self
                .data
                .hub
                .artifacts
                .entries
                .entry(id.clone())
                .or_insert_with(|| ArtifactEntry {
                    count: 0,
                    first_acquired_at: now,
                    last_acquired_at: now,
                });
            entry.count = entry.count.saturating_add(*count);
            entry.last_acquired_at = now;
        }
        true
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
                .advance(elapsed_ms, now_wall);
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

        if self.is_game_unlocked("paint-dry") {
            let res = self
                .data
                .games
                .paint_dry
                .advance(elapsed_ms, now_wall);
            if res.gold_earned > 0.0 || res.crystals_earned > 0 {
                self.credit_rewards(res.gold_earned, res.crystals_earned);
                summaries.push(OfflineSummary {
                    game_id: "paint-dry".to_string(),
                    gold_earned: res.gold_earned,
                    crystals_earned: res.crystals_earned,
                    artifacts: HashMap::new(),
                    elapsed_ms,
                });
            }
        }

        if self.is_game_unlocked("plant-grow") {
            let res = self
                .data
                .games
                .plant_grow
                .advance(elapsed_ms, now_wall);
            if res.gold_earned > 0.0 || res.crystals_earned > 0 || !res.artifacts.is_empty() {
                self.credit_rewards(res.gold_earned, res.crystals_earned);
                self.credit_artifacts(&res.artifacts, now_wall);
                summaries.push(OfflineSummary {
                    game_id: "plant-grow".to_string(),
                    gold_earned: res.gold_earned,
                    crystals_earned: res.crystals_earned,
                    artifacts: res.artifacts,
                    elapsed_ms,
                });
            }
        }

        if self.is_game_unlocked("amusement-park") {
            let res = self
                .data
                .games
                .amusement_park
                .simulate_offline(elapsed_ms, now_wall);
            if res.gold_earned > 0.0 {
                self.credit_rewards(res.gold_earned, 0);
                summaries.push(OfflineSummary {
                    game_id: "amusement-park".to_string(),
                    gold_earned: res.gold_earned,
                    crystals_earned: 0,
                    artifacts: HashMap::new(),
                    elapsed_ms,
                });
            }
        }

        #[cfg(debug_assertions)]
        if let Some(dev_wb) = self.data.games.dev_instant.as_mut() {
            dev_wb.heater_watts = 50_000.0;
            let res = dev_wb.advance(elapsed_ms, now_wall);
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
        let mut completed_cycle = false;
        let mut sleep_summaries = Vec::new();

        // Water boil automatically resets and preserves elapsed time across cycles,
        // whether its presentation window is open or not.
        if self.is_game_unlocked("water-boil") {
            let res = self.data.games.water_boil.advance(step.delta_ms, now_wall);
            completed_cycle |= res.completed;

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

        // paint-dry
        if self.is_game_unlocked("paint-dry") {
            let res = self.data.games.paint_dry.advance(step.delta_ms, now_wall);
            completed_cycle |= res.completed;
            if self.credit_rewards(res.gold_earned, res.crystals_earned) {
                hub_changed = true;
            }
            if is_sleep && (res.gold_earned > 0.0 || res.crystals_earned > 0) {
                sleep_summaries.push(OfflineSummary {
                    game_id: "paint-dry".to_string(),
                    gold_earned: res.gold_earned,
                    crystals_earned: res.crystals_earned,
                    artifacts: HashMap::new(),
                    elapsed_ms: step.delta_ms.min(OFFLINE_SIM_CAP_MS),
                });
            }
            changed_games.push("paint-dry".to_string());
        }

        // plant-grow
        if self.is_game_unlocked("plant-grow") {
            let res = self.data.games.plant_grow.advance(step.delta_ms, now_wall);
            completed_cycle |= res.completed;
            if self.credit_rewards(res.gold_earned, res.crystals_earned) {
                hub_changed = true;
            }
            if self.credit_artifacts(&res.artifacts, now_wall) {
                hub_changed = true;
            }
            if is_sleep && (res.gold_earned > 0.0 || res.crystals_earned > 0 || !res.artifacts.is_empty()) {
                sleep_summaries.push(OfflineSummary {
                    game_id: "plant-grow".to_string(),
                    gold_earned: res.gold_earned,
                    crystals_earned: res.crystals_earned,
                    artifacts: res.artifacts,
                    elapsed_ms: step.delta_ms.min(OFFLINE_SIM_CAP_MS),
                });
            }
            changed_games.push("plant-grow".to_string());
        }

        // amusement-park (Waiting in Line / grocery-line)
        if self.is_game_unlocked("amusement-park") {
            let res = if is_sleep {
                self.data
                    .games
                    .amusement_park
                    .simulate_offline(step.delta_ms, now_wall)
            } else {
                self.data.games.amusement_park.tick(step.delta_ms, now_wall)
            };
            if self.credit_rewards(res.gold_earned, 0) {
                hub_changed = true;
            }
            if is_sleep && res.gold_earned > 0.0 {
                sleep_summaries.push(OfflineSummary {
                    game_id: "amusement-park".to_string(),
                    gold_earned: res.gold_earned,
                    crystals_earned: 0,
                    artifacts: HashMap::new(),
                    elapsed_ms: step.delta_ms.min(OFFLINE_SIM_CAP_MS),
                });
            }
            changed_games.push("amusement-park".to_string());
        }

        // dev-instant (debug only)
        #[cfg(debug_assertions)]
        if let Some(dev_wb) = self.data.games.dev_instant.as_mut() {
            dev_wb.heater_watts = 50_000.0;
            let res = dev_wb.advance(step.delta_ms, now_wall);
            completed_cycle |= res.completed;
            if self.credit_rewards(res.gold_earned, res.crystals_earned) {
                hub_changed = true;
            }
            changed_games.push("dev-instant".to_string());
        }

        self.ticks_since_flush += 1;
        // The checkout lane earns fractional gold every tick. Include it in
        // the next unified checkpoint without forcing a disk sync per second.
        if completed_cycle || is_sleep || self.ticks_since_flush >= 10 {
            self.flush();
        }

        (changed_games, hub_changed, sleep_summaries)
    }

    pub fn game_state_json(&mut self, game_id: &str) -> Option<serde_json::Value> {
        match game_id {
            "water-boil" => serde_json::to_value(&self.data.games.water_boil).ok(),
            "paint-dry" => serde_json::to_value(&self.data.games.paint_dry).ok(),
            "plant-grow" => serde_json::to_value(&self.data.games.plant_grow).ok(),
            "amusement-park" => serde_json::to_value(&self.data.games.amusement_park).ok(),
            #[cfg(debug_assertions)]
            "dev-instant" => {
                let entry = self.data.games.dev_instant.get_or_insert_with(|| WaterBoilState {
                    heater_watts: 50_000.0,
                    ..Default::default()
                });
                entry.heater_watts = 50_000.0;
                serde_json::to_value(entry).ok()
            }
            #[cfg(debug_assertions)]
            "dev-paint" => {
                let entry = self.data.games.dev_paint.get_or_insert_with(|| PaintDryState {
                    air_velocity: 1000.0,
                    rel_humidity: 0.0,
                    film_temp_c: 95.0,
                    ..Default::default()
                });
                entry.air_velocity = 1000.0;
                entry.rel_humidity = 0.0;
                entry.film_temp_c = 95.0;
                serde_json::to_value(entry).ok()
            }
            #[cfg(debug_assertions)]
            "dev-plant" => {
                let entry = self.data.games.dev_plant.get_or_insert_with(|| PlantGrowState {
                    condition_multiplier: 100.0,
                    ..Default::default()
                });
                entry.condition_multiplier = 100.0;
                serde_json::to_value(entry).ok()
            }
            _ => None,
        }
    }
}

pub struct SimRuntime {
    pub inner: Arc<Mutex<RuntimeInner>>,
    pub clock: Arc<dyn Clock>,
    worker: Mutex<Option<SimWorker>>,
}

struct SimWorker {
    stop: mpsc::Sender<()>,
    thread: JoinHandle<()>,
}

impl SimWorker {
    fn start(mut tick: impl FnMut() + Send + 'static) -> Self {
        let (stop, receiver) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            while let Err(mpsc::RecvTimeoutError::Timeout) =
                receiver.recv_timeout(Duration::from_secs(1))
            {
                tick();
            }
        });
        Self { stop, thread }
    }

    fn stop(self) {
        let _ = self.stop.send(());
        if self.thread.join().is_err() {
            eprintln!("Simulation worker panicked");
        }
    }
}

impl SimRuntime {
    pub fn new() -> Self {
        let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
        let inner = Arc::new(Mutex::new(RuntimeInner::new(clock.as_ref(), None)));
        Self {
            inner,
            clock,
            worker: Mutex::new(None),
        }
    }

    /// Loads `runtime_state.json` (or migrates from v0.3.3 `hub.json` + `saves/*.json`),
    /// reconciles offline progress, and starts the 1 Hz background simulation thread.
    pub fn start(&self, app: &AppHandle) {
        let mut worker = self.worker.lock().unwrap();
        if worker.is_some() {
            return;
        }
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
        let handle = app.clone();

        *worker = Some(SimWorker::start(move || {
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
        }));
    }

    pub fn stop_and_flush(&self) {
        // Wake the worker immediately and let any in-flight tick finish
        // before taking the state lock for the final unified checkpoint.
        if let Some(worker) = self.worker.lock().unwrap().take() {
            worker.stop();
        }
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

    let saves_dir = data_dir.join("saves");
    let mut oldest_save: Option<u64> = None;
    let mut record_ts = |ts: u64| {
        if ts > 0 {
            oldest_save = Some(oldest_save.map_or(ts, |m| m.min(ts)));
        }
    };

    if let Ok(s) = fs::read_to_string(saves_dir.join("water-boil.json")) {
        if let Ok(wb) = serde_json::from_str::<WaterBoilState>(&s) {
            record_ts(wb.last_save_at);
            data.games.water_boil = wb;
        }
    }
    if let Ok(s) = fs::read_to_string(saves_dir.join("paint-dry.json")) {
        if let Ok(pd) = serde_json::from_str::<PaintDryState>(&s) {
            record_ts(pd.last_save_at);
            data.games.paint_dry = pd;
        }
    }
    if let Ok(s) = fs::read_to_string(saves_dir.join("plant-grow.json")) {
        if let Ok(pg) = serde_json::from_str::<PlantGrowState>(&s) {
            record_ts(pg.last_save_at);
            data.games.plant_grow = pg;
        }
    }
    if let Ok(s) = fs::read_to_string(saves_dir.join("amusement-park.json")) {
        if let Ok(gl) = serde_json::from_str::<GroceryLineState>(&s) {
            record_ts(gl.last_save_at);
            data.games.amusement_park = gl;
        }
    }

    if let Some(ts) = oldest_save {
        data.last_accounted_wall_ms = ts;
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
            "paint-dry" => guard.data.games.paint_dry.reset(now_wall),
            "plant-grow" => guard.data.games.plant_grow.reset(now_wall),
            "amusement-park" => guard.data.games.amusement_park.reset(now_wall),
            #[cfg(debug_assertions)]
            "dev-instant" => {
                if let Some(dev_wb) = guard.data.games.dev_instant.as_mut() {
                    dev_wb.reset(now_wall);
                    dev_wb.heater_watts = 50_000.0;
                }
            }
            #[cfg(debug_assertions)]
            "dev-paint" => {
                if let Some(dev_pd) = guard.data.games.dev_paint.as_mut() {
                    dev_pd.reset(now_wall);
                    dev_pd.air_velocity = 1000.0;
                    dev_pd.rel_humidity = 0.0;
                    dev_pd.film_temp_c = 95.0;
                }
            }
            #[cfg(debug_assertions)]
            "dev-plant" => {
                if let Some(dev_pg) = guard.data.games.dev_plant.as_mut() {
                    dev_pg.reset(now_wall);
                    dev_pg.condition_multiplier = 100.0;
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
                if !guard.data.games.water_boil.owned_upgrade_ids.contains(&upgrade_id) {
                    return Err("Upgrade not owned".to_string());
                }
                guard.data.games.water_boil.apply_upgrade(&upgrade_id);
            }
            "paint-dry" => {
                if !guard.data.games.paint_dry.owned_upgrade_ids.contains(&upgrade_id) {
                    return Err("Upgrade not owned".to_string());
                }
                guard.data.games.paint_dry.apply_upgrade(&upgrade_id);
            }
            "plant-grow" => {
                if !guard.data.games.plant_grow.owned_upgrade_ids.contains(&upgrade_id) {
                    return Err("Upgrade not owned".to_string());
                }
                guard.data.games.plant_grow.apply_upgrade(&upgrade_id);
            }
            "amusement-park" => {
                if !guard.data.games.amusement_park.owned_upgrade_ids.contains(&upgrade_id) {
                    return Err("Upgrade not owned".to_string());
                }
                guard.data.games.amusement_park.apply_upgrade(&upgrade_id);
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
            #[cfg(debug_assertions)]
            "dev-paint" => {
                if let Some(dev_pd) = guard.data.games.dev_paint.as_mut() {
                    if !dev_pd.owned_upgrade_ids.contains(&upgrade_id) {
                        return Err("Upgrade not owned".to_string());
                    }
                    dev_pd.apply_upgrade(&upgrade_id);
                    dev_pd.air_velocity = 1000.0;
                    dev_pd.rel_humidity = 0.0;
                    dev_pd.film_temp_c = 95.0;
                }
            }
            #[cfg(debug_assertions)]
            "dev-plant" => {
                if let Some(dev_pg) = guard.data.games.dev_plant.as_mut() {
                    if !dev_pg.owned_upgrade_ids.contains(&upgrade_id) {
                        return Err("Upgrade not owned".to_string());
                    }
                    dev_pg.apply_upgrade(&upgrade_id);
                    dev_pg.condition_multiplier = 100.0;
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
                if !guard.data.games.water_boil.owned_upgrade_ids.contains(&upgrade_id) {
                    guard.data.hub.gold.balance -= cost;
                    guard.data.games.water_boil.owned_upgrade_ids.push(upgrade_id.clone());
                }
                guard.data.games.water_boil.apply_upgrade(&upgrade_id);
            }
            "paint-dry" => {
                if !guard.data.games.paint_dry.owned_upgrade_ids.contains(&upgrade_id) {
                    guard.data.hub.gold.balance -= cost;
                    guard.data.games.paint_dry.owned_upgrade_ids.push(upgrade_id.clone());
                }
                guard.data.games.paint_dry.apply_upgrade(&upgrade_id);
            }
            "plant-grow" => {
                if !guard.data.games.plant_grow.owned_upgrade_ids.contains(&upgrade_id) {
                    guard.data.hub.gold.balance -= cost;
                    guard.data.games.plant_grow.owned_upgrade_ids.push(upgrade_id.clone());
                }
                guard.data.games.plant_grow.apply_upgrade(&upgrade_id);
            }
            "amusement-park" => {
                let is_repeatable = matches!(upgrade_id.as_str(), "bagger" | "weekly-ad");
                if is_repeatable || !guard.data.games.amusement_park.owned_upgrade_ids.contains(&upgrade_id) {
                    guard.data.hub.gold.balance -= cost;
                    guard.data.games.amusement_park.owned_upgrade_ids.push(upgrade_id.clone());
                }
                guard.data.games.amusement_park.apply_upgrade(&upgrade_id);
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
            #[cfg(debug_assertions)]
            "dev-paint" => {
                let data = &mut guard.data;
                let dev_pd = data.games.dev_paint.get_or_insert_with(|| PaintDryState {
                    air_velocity: 1000.0,
                    rel_humidity: 0.0,
                    film_temp_c: 95.0,
                    ..Default::default()
                });
                if !dev_pd.owned_upgrade_ids.contains(&upgrade_id) {
                    data.hub.gold.balance -= cost;
                    dev_pd.owned_upgrade_ids.push(upgrade_id.clone());
                }
                dev_pd.apply_upgrade(&upgrade_id);
                dev_pd.air_velocity = 1000.0;
                dev_pd.rel_humidity = 0.0;
                dev_pd.film_temp_c = 95.0;
            }
            #[cfg(debug_assertions)]
            "dev-plant" => {
                let data = &mut guard.data;
                let dev_pg = data.games.dev_plant.get_or_insert_with(|| PlantGrowState {
                    condition_multiplier: 100.0,
                    ..Default::default()
                });
                if !dev_pg.owned_upgrade_ids.contains(&upgrade_id) {
                    data.hub.gold.balance -= cost;
                    dev_pg.owned_upgrade_ids.push(upgrade_id.clone());
                }
                dev_pg.apply_upgrade(&upgrade_id);
                dev_pg.condition_multiplier = 100.0;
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
    fn checkout_credits_each_tick_but_checkpoints_with_the_other_games() {
        let clock = MockClock::new(0, 1_700_000_000_000);
        let mut rt = RuntimeInner::new(&clock, None);
        rt.data.hub.unlocked_game_ids.push("amusement-park".into());
        for tick in 1..=10 {
            clock.advance_both(1_000);
            assert!(rt.step_all(&clock).1);
            assert_eq!(rt.ticks_since_flush, tick % 10);
            assert!((rt.data.hub.gold.balance - tick as f64 / 15.0).abs() < 1e-10);
        }
        rt.data.games.water_boil.current_temp = 99.99;
        clock.advance_both(1_000);
        rt.step_all(&clock);
        assert_eq!(rt.ticks_since_flush, 0, "boil must checkpoint the entire ledger");
        assert!((rt.data.hub.gold.balance - (5.0 + 11.0 / 15.0)).abs() < 1e-10);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn throttled_awake_ticks_give_the_same_rewards_as_focused_ticks() {
        fn simulate(step_ms: u64) -> RuntimeData {
            let clock = MockClock::new(0, 1_700_000_000_000);
            let mut rt = RuntimeInner::new(&clock, None);
            rt.data.hub.unlocked_game_ids.extend([
                "amusement-park".into(),
                "plant-grow".into(),
                "paint-dry".into(),
            ]);
            for _ in 0..600_000 / step_ms {
                clock.advance_both(step_ms);
                rt.step_all(&clock);
            }
            rt.data
        }
        let focused = simulate(1_000);
        let hidden = simulate(10_000);
        let served = |data: &RuntimeData| data.games.amusement_park.total_served;
        assert!((served(&hidden) - served(&focused)).abs() < 1e-9);
        assert!((hidden.hub.gold.balance - focused.hub.gold.balance).abs() < 1e-9);
        assert_eq!(hidden.games.plant_grow.total_completions, 6);
        assert_eq!(hidden.hub.artifacts.entries["plant-grow:ryegrass"].count, 6);
    }

    #[test]
    fn eight_hour_catch_up_counts_every_plant_at_an_exact_boundary() {
        let mut plant = PlantGrowState {
            condition_multiplier: 100.0,
            ..Default::default()
        };
        let res = plant.advance(OFFLINE_SIM_CAP_MS, OFFLINE_SIM_CAP_MS);
        assert_eq!(plant.total_completions, 32_000);
        assert_eq!(res.artifacts["plant-grow:ryegrass"], 32_000);
        assert_eq!(res.gold_earned, 192_000.0);
        assert!(plant.progress.abs() < 1e-9);
    }

    #[test]
    fn quit_joins_the_worker_and_saves_unflushed_checkout_credit_once() {
        let dir = std::env::temp_dir().join(format!("wg_quit_{}", std::process::id()));
        let path = dir.join("runtime_state.json");
        let clock = Arc::new(MockClock::new(0, 1_700_000_000_000));
        let rt = SimRuntime::new();
        let mut initial = RuntimeInner::new(clock.as_ref(), Some(path.clone()));
        initial.data.hub.unlocked_game_ids.push("amusement-park".into());
        *rt.inner.lock().unwrap() = initial;
        let (done, tick) = mpsc::channel();
        let inner = Arc::clone(&rt.inner);
        let worker_clock = Arc::clone(&clock);
        *rt.worker.lock().unwrap() = Some(SimWorker::start(move || {
            worker_clock.advance_both(1_000);
            inner.lock().unwrap().step_all(worker_clock.as_ref());
            done.send(()).unwrap();
        }));
        tick.recv_timeout(Duration::from_secs(5)).unwrap();
        rt.stop_and_flush();
        assert_eq!(tick.try_recv(), Err(mpsc::TryRecvError::Disconnected));

        let mut restored = RuntimeInner::new(clock.as_ref(), None);
        restored.data = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(restored.reconcile_offline(clock.as_ref()).is_empty());
        assert_eq!(restored.data.hub.gold.balance, 2.0 / 30.0);
        assert_eq!(restored.data.games.amusement_park.total_served, 1.0 / 30.0);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn capped_sleep_persists_a_single_reward_for_each_completion() {
        let clock = MockClock::new(0, 1_700_000_000_000);
        let mut rt = RuntimeInner::new(&clock, None);
        rt.data.hub.unlocked_game_ids.extend(["plant-grow".into(), "paint-dry".into()]);
        rt.data.games.plant_grow.apply_upgrade("what-oak");
        rt.data.games.plant_grow.progress = 0.9;
        rt.data.games.paint_dry.apply_upgrade("what-enamel");
        rt.data.games.paint_dry.progress = 0.99;
        clock.advance_wall_only(2 * OFFLINE_SIM_CAP_MS);
        let (_, _, summaries) = rt.step_all(&clock);
        assert_eq!(summaries.len(), 3);
        assert!(summaries.iter().all(|s| s.elapsed_ms == OFFLINE_SIM_CAP_MS));
        let data = serde_json::to_vec(&rt.data).unwrap();
        let mut restored = RuntimeInner::new(&clock, None);
        restored.data = serde_json::from_slice(&data).unwrap();
        assert!(restored.reconcile_offline(&clock).is_empty());
        assert_eq!(restored.data.games.water_boil.total_boils, 8);
        assert_eq!(restored.data.hub.gold.balance, 1040.0);
        assert_eq!(restored.data.hub.crystals.count, 2);
        assert_eq!(restored.data.hub.artifacts.entries["plant-grow:oak"].count, 1);
    }

    #[test]
    fn full_saved_ledgers_cannot_wrap_during_reconciliation() {
        let clock = MockClock::new(0, 1_700_000_000_000);
        let mut rt = RuntimeInner::new(&clock, None);
        rt.data.hub.crystals.count = u32::MAX;
        rt.credit_rewards(1.0, 1);
        rt.credit_artifacts(&HashMap::from([("plant-grow:oak".into(), u32::MAX)]), 1);
        rt.credit_artifacts(&HashMap::from([("plant-grow:oak".into(), 1)]), 2);
        assert_eq!(rt.data.hub.crystals.count, u32::MAX);
        assert_eq!(rt.data.hub.artifacts.entries["plant-grow:oak"].count, u32::MAX);
    }

    #[test]
    fn invalid_saved_rates_cannot_spin_or_mint_rewards() {
        for rate in [0.0, -1.0, f64::INFINITY, f64::NAN, 1e100] {
            assert!(cycles::advance_cycles(0.5, rate, OFFLINE_SIM_CAP_MS).is_none());
        }
        let mut games = RuntimeGames::default();
        games.water_boil.heater_watts = 1e100;
        games.paint_dry.air_velocity = 1e100;
        games.plant_grow.condition_multiplier = 1e100;
        assert!(!games.water_boil.advance(1_000, 1_000).completed);
        assert!(!games.paint_dry.advance(1_000, 1_000).completed);
        assert!(!games.plant_grow.advance(1_000, 1_000).completed);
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
    fn continuous_simulation_auto_resets_regardless_of_window_visibility() {
        let clock = MockClock::new(0, 1_700_000_000_000);
        let mut rt = RuntimeInner::new(&clock, None);
        rt.data.games.water_boil.heater_watts = 50_000.0;
        rt.open_game_windows.insert("water-boil".to_string());

        // The window is open, but Rust simulation keeps cycling automatically.
        for _ in 0..10 {
            clock.advance_both(1_000);
            rt.step_all(&clock);
        }
        assert_eq!(rt.data.games.water_boil.total_boils, 2);
        assert_eq!(rt.data.hub.gold.balance, 10.0);

        // Closing the window does not stop continuous Rust simulation.
        rt.open_game_windows.remove("water-boil");
        for _ in 0..10 {
            clock.advance_both(1_000);
            rt.step_all(&clock);
        }
        let closed_boils = rt.data.games.water_boil.total_boils;
        let closed_gold = rt.data.hub.gold.balance;

        // Reopening the window does not alter authoritative timekeeping.
        rt.open_game_windows.insert("water-boil".to_string());
        for _ in 0..10 {
            clock.advance_both(1_000);
            rt.step_all(&clock);
        }
        assert!(rt.data.games.water_boil.total_boils > closed_boils);
        assert!(rt.data.hub.gold.balance > closed_gold);
    }
}
