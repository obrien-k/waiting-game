use serde::{Deserialize, Serialize};

const SPECIFIC_HEAT: f64 = 4182.0; // J/(kg·°C)
const BOIL_TEMP: f64 = 100.0;
const START_TEMP: f64 = 20.0;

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
    /// Advances the kettle by `delta_ms`, automatically starting the next boil
    /// on completion and preserving any excess elapsed time across cycle boundaries.
    pub fn advance(&mut self, delta_ms: u64, now_wall_ms: u64) -> SimStepResult {
        if delta_ms == 0 {
            return SimStepResult::default();
        }
        if self.is_boiling {
            self.current_temp = START_TEMP;
            self.is_boiling = false;
        }

        let mass_kg = self.pot_volume_liters.max(0.1);
        let rate_c_per_s = self.heater_watts / (mass_kg * SPECIFIC_HEAT);
        if rate_c_per_s <= 0.0 {
            return SimStepResult::default();
        }

        let mut remaining_s = delta_ms as f64 / 1000.0;
        let mut total_gold = 0.0;
        let mut any_completed = false;
        let boil_gold = gold_per_boil(self.pot_volume_liters);

        while remaining_s > 0.0 {
            let temp_needed = (BOIL_TEMP - self.current_temp).max(0.0);
            let time_to_boil_s = temp_needed / rate_c_per_s;

            if remaining_s + 1e-12 >= time_to_boil_s {
                self.total_boils += 1;
                total_gold += boil_gold;
                any_completed = true;
                self.current_temp = START_TEMP;
                self.is_boiling = false;
                self.last_save_at = now_wall_ms;
                remaining_s = (remaining_s - time_to_boil_s).max(0.0);
            } else {
                self.current_temp += rate_c_per_s * remaining_s;
                remaining_s = 0.0;
            }
        }

        self.last_save_at = now_wall_ms;
        SimStepResult {
            gold_earned: total_gold,
            crystals_earned: 0,
            completed: any_completed,
        }
    }

    pub fn reset(&mut self, now_wall_ms: u64) {
        self.current_temp = START_TEMP;
        self.is_boiling = false;
        self.last_save_at = now_wall_ms;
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

        for i in 1..=60 {
            let res = state.advance(1_000, now + i * 1_000);
            assert_eq!(res.gold_earned, 0.0);
        }

        let sleep_res = state.advance(30_000, now + 90_000);
        assert_eq!(sleep_res.gold_earned, 0.0);

        let expected_temp = 20.0 + (50.0 * 90.0) / (0.5 * 4182.0);
        assert!((state.current_temp - expected_temp).abs() < 1e-9);
        assert_eq!(state.total_boils, 0);
    }

    #[test]
    fn water_boil_preserves_excess_time_across_consecutive_completions() {
        // 0.5L, 50,000W -> boil time = (80 * 0.5 * 4182) / 50000 = 3.3456s.
        let mut step_by_step = WaterBoilState {
            heater_watts: 50_000.0,
            ..Default::default()
        };
        let mut step_gold = 0.0;
        for i in 1..=10 {
            let res = step_by_step.advance(1_000, i * 1_000);
            step_gold += res.gold_earned;
        }

        let mut single_jump = WaterBoilState {
            heater_watts: 50_000.0,
            ..Default::default()
        };
        let jump_res = single_jump.advance(10_000, 10_000);

        // 10s / 3.3456s = 2 boils (at 3.3456s and 6.6912s), with 3.3088s into boil #3.
        assert_eq!(step_by_step.total_boils, 2);
        assert_eq!(single_jump.total_boils, 2);
        assert_eq!(step_gold, 10.0);
        assert_eq!(jump_res.gold_earned, 10.0);
        assert!((step_by_step.current_temp - single_jump.current_temp).abs() < 1e-9);
        assert!(!step_by_step.is_boiling);
    }

    #[test]
    fn water_boil_8h_offline_matches_1s_ticks_over_8h() {
        let eight_hours_ms = 8 * 60 * 60 * 1000u64;

        let mut offline = WaterBoilState::default();
        let off_res = offline.advance(eight_hours_ms, eight_hours_ms);

        let mut active = WaterBoilState::default();
        let mut active_gold = 0.0;
        for s in 1..=(8 * 3600) {
            active_gold += active.advance(1_000, s * 1_000).gold_earned;
        }

        assert_eq!(offline.total_boils, active.total_boils);
        assert_eq!(off_res.gold_earned, active_gold);
        assert!((offline.current_temp - active.current_temp).abs() < 1e-6);
    }
}
