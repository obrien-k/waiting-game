use serde::{Deserialize, Serialize};

const SPECIFIC_HEAT: f64 = 4182.0; // J/(kg·°C)
const BOIL_TEMP: f64 = 100.0;
const START_TEMP: f64 = 20.0;
const CHUNK_MS: u64 = 60_000;

pub fn gold_per_boil(volume_liters: f64) -> f64 {
    volume_liters * volume_liters * 20.0
}

fn default_temp() -> f64 {
    START_TEMP
}
fn default_volume() -> f64 {
    0.5
}
fn default_watts() -> f64 {
    50.0
}
fn default_upgrades() -> Vec<String> {
    vec!["pot-small".to_string(), "heat-candle".to_string()]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaterBoilState {
    #[serde(default = "default_temp")]
    pub current_temp: f64,
    #[serde(default)]
    pub is_boiling: bool,
    #[serde(default)]
    pub total_boils: u64,
    #[serde(default = "default_volume")]
    pub pot_volume_liters: f64,
    #[serde(default = "default_watts")]
    pub heater_watts: f64,
    #[serde(default = "default_upgrades")]
    pub owned_upgrade_ids: Vec<String>,
    #[serde(default)]
    pub last_save_at: u64,
}

impl Default for WaterBoilState {
    fn default() -> Self {
        Self {
            current_temp: START_TEMP,
            is_boiling: false,
            total_boils: 0,
            pot_volume_liters: 0.5,
            heater_watts: 50.0,
            owned_upgrade_ids: default_upgrades(),
            last_save_at: 0,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct SimStepResult {
    pub gold_earned: f64,
    pub crystals_earned: u32,
    pub completed: bool,
}

impl WaterBoilState {
    pub fn tick(&mut self, delta_ms: u64, now_wall_ms: u64) -> SimStepResult {
        if self.is_boiling || delta_ms == 0 {
            return SimStepResult::default();
        }
        let delta_seconds = delta_ms as f64 / 1000.0;
        let mass_kg = self.pot_volume_liters.max(0.1);
        let delta_temp = (self.heater_watts * delta_seconds) / (mass_kg * SPECIFIC_HEAT);
        let new_temp = (self.current_temp + delta_temp).min(BOIL_TEMP);

        if new_temp >= BOIL_TEMP {
            let gold = gold_per_boil(self.pot_volume_liters);
            self.current_temp = BOIL_TEMP;
            self.is_boiling = true;
            self.total_boils += 1;
            self.last_save_at = now_wall_ms;
            SimStepResult {
                gold_earned: gold,
                crystals_earned: 0,
                completed: true,
            }
        } else {
            self.current_temp = new_temp;
            SimStepResult::default()
        }
    }

    pub fn reset(&mut self, now_wall_ms: u64) {
        self.current_temp = START_TEMP;
        self.is_boiling = false;
        self.last_save_at = now_wall_ms;
    }

    /// Simulates an offline or sleep/background window with auto-reset between boils,
    /// matching `calculateOfflineProgress` in `waterBoilEngine.ts`.
    pub fn simulate_auto_reset(&mut self, elapsed_ms: u64, now_wall_ms: u64) -> SimStepResult {
        if elapsed_ms == 0 {
            return SimStepResult::default();
        }
        let mut remaining = elapsed_ms;
        let mut total_gold = 0.0;
        let mut any_completed = false;

        while remaining > 0 {
            let delta = remaining.min(CHUNK_MS);
            let res = self.tick(delta, now_wall_ms);
            total_gold += res.gold_earned;
            if res.completed {
                any_completed = true;
            }
            if self.is_boiling {
                self.reset(now_wall_ms);
            }
            remaining -= delta;
        }
        self.last_save_at = now_wall_ms;

        SimStepResult {
            gold_earned: total_gold,
            crystals_earned: 0,
            completed: any_completed,
        }
    }

    pub fn apply_upgrade(&mut self, upgrade_id: &str) -> bool {
        match upgrade_id {
            "pot-small" => {
                self.pot_volume_liters = 0.5;
                self.current_temp = START_TEMP;
                self.is_boiling = false;
                true
            }
            "pot-medium" => {
                self.pot_volume_liters = 1.0;
                self.current_temp = START_TEMP;
                self.is_boiling = false;
                true
            }
            "pot-large" => {
                self.pot_volume_liters = 2.0;
                self.current_temp = START_TEMP;
                self.is_boiling = false;
                true
            }
            "heat-candle" => {
                self.heater_watts = 50.0;
                true
            }
            "heat-hotplate" => {
                self.heater_watts = 500.0;
                true
            }
            "heat-electric" => {
                self.heater_watts = 1000.0;
                true
            }
            "heat-induction" => {
                self.heater_watts = 3000.0;
                true
            }
            "heat-gas" => {
                self.heater_watts = 3500.0;
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn water_boil_60s_active_plus_30s_sleep_equals_90s() {
        let mut state = WaterBoilState::default();
        let now = 1_700_000_000_000u64;

        // 60s active ticks (1s each)
        for i in 1..=60 {
            let res = state.tick(1_000, now + i * 1_000);
            assert_eq!(res.gold_earned, 0.0);
        }

        // 30s sleep reconciliation
        let sleep_res = state.simulate_auto_reset(30_000, now + 90_000);
        assert_eq!(sleep_res.gold_earned, 0.0);

        let expected_temp = 20.0 + (50.0 * 90.0) / (0.5 * 4182.0);
        assert!((state.current_temp - expected_temp).abs() < 1e-9);
        assert_eq!(state.total_boils, 0);
    }

    #[test]
    fn water_boil_8h_offline_auto_resets_and_awards_exact_gold() {
        let mut state = WaterBoilState::default();
        // 8 hours = 28,800s. Starter pot (0.5L, 50W) boils in (80 * 0.5 * 4182) / 50 = 3345.6s.
        // Note: 60s chunks mean each boil completes at 3360s and resets, so floor(28800/3360) = 8 boils.
        let eight_hours_ms = 8 * 60 * 60 * 1000;
        let res = state.simulate_auto_reset(eight_hours_ms, 1_700_000_000_000);
        assert_eq!(state.total_boils, 8);
        assert_eq!(res.gold_earned, 8.0 * 5.0);
    }

    #[test]
    fn water_boil_active_tick_stops_at_boil_until_reset() {
        let mut state = WaterBoilState {
            heater_watts: 50_000.0,
            ..Default::default()
        };
        let res1 = state.tick(5_000, 1000);
        assert!(state.is_boiling);
        assert_eq!(res1.gold_earned, 5.0);
        assert_eq!(state.total_boils, 1);

        // Further active ticks do not earn gold until reset
        let res2 = state.tick(5_000, 6000);
        assert_eq!(res2.gold_earned, 0.0);
        assert_eq!(state.total_boils, 1);

        state.reset(7000);
        assert!(!state.is_boiling);
        assert_eq!(state.current_temp, 20.0);
    }
}
