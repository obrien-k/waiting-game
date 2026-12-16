use serde::{Deserialize, Serialize};
use crate::grocery_line::calculate_grocery_line_offline;
use crate::sim::water_boil::SimStepResult;

const BAGGER_SPEEDUP: f64 = 0.85;
const WEEKLY_AD_BOOST: f64 = 1.3;
// Both stackable upgrades have three levels in groceryLineEngine.ts.
const MAX_UPGRADE_LEVEL: usize = 3;

struct LaneDef {
    arrival_rate: f64,
    pareto_scale: f64,
    pareto_alpha: f64,
    gold_per_shopper: f64,
}

fn lane_def(id: &str) -> LaneDef {
    match id {
        "express" => LaneDef {
            arrival_rate: 1.0 / 30.0,
            pareto_scale: 6.0,
            pareto_alpha: 4.0,
            gold_per_shopper: 1.2,
        },
        "self" => LaneDef {
            arrival_rate: 1.0 / 20.0,
            pareto_scale: 4.0,
            pareto_alpha: 2.2,
            gold_per_shopper: 1.0,
        },
        _ => LaneDef {
            arrival_rate: 1.0 / 60.0,
            pareto_scale: 20.0,
            pareto_alpha: 3.0,
            gold_per_shopper: 2.0,
        },
    }
}

fn default_queue() -> f64 {
    3.0
}
fn default_lane() -> String {
    "regular".to_string()
}
fn default_upgrades() -> Vec<String> {
    vec!["lane-regular".to_string()]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroceryLineState {
    #[serde(default = "default_queue")]
    pub queue_length: f64,
    #[serde(default)]
    pub total_served: f64,
    #[serde(default)]
    pub abandoned: f64,
    #[serde(default)]
    pub last_save_at: u64,
    #[serde(default = "default_upgrades")]
    pub owned_upgrade_ids: Vec<String>,
    #[serde(default = "default_lane")]
    pub active_lane_id: String,
}

impl Default for GroceryLineState {
    fn default() -> Self {
        Self {
            queue_length: 3.0,
            total_served: 0.0,
            abandoned: 0.0,
            last_save_at: 0,
            owned_upgrade_ids: default_upgrades(),
            active_lane_id: default_lane(),
        }
    }
}

impl GroceryLineState {
    fn upgrade_level(&self, id: &str) -> i32 {
        self.owned_upgrade_ids
            .iter()
            .filter(|x| x.as_str() == id)
            .take(MAX_UPGRADE_LEVEL)
            .count() as i32
    }

    fn params(&self) -> (f64, f64, f64, f64, f64) {
        let lane = lane_def(&self.active_lane_id);
        let arrival_rate =
            lane.arrival_rate * WEEKLY_AD_BOOST.powi(self.upgrade_level("weekly-ad"));
        let pareto_scale =
            (lane.pareto_scale * BAGGER_SPEEDUP.powi(self.upgrade_level("bagger"))).max(0.5);
        let pareto_alpha = lane.pareto_alpha.max(2.01);
        let expected_service_time = (pareto_alpha * pareto_scale) / (pareto_alpha - 1.0);
        let service_rate = 1.0 / expected_service_time;
        (
            arrival_rate,
            pareto_scale,
            pareto_alpha,
            service_rate,
            lane.gold_per_shopper,
        )
    }

    pub fn tick(&mut self, delta_ms: u64, now_wall_ms: u64) -> SimStepResult {
        if delta_ms == 0 {
            return SimStepResult::default();
        }
        let delta_s = delta_ms as f64 / 1000.0;
        let (arrival_rate, _, _, service_rate, gold_per_shopper) = self.params();
        let arrivals = arrival_rate * delta_s;
        let served = (self.queue_length + arrivals).min(service_rate * delta_s);

        self.queue_length = (self.queue_length + arrivals - served).clamp(0.0, 1_000_000.0);
        self.total_served += served;
        self.last_save_at = now_wall_ms;

        SimStepResult {
            gold_earned: served * gold_per_shopper,
            crystals_earned: 0,
            completed: false,
        }
    }

    pub fn simulate_offline(&mut self, elapsed_ms: u64, now_wall_ms: u64) -> SimStepResult {
        if elapsed_ms <= 5_000 {
            return self.tick(elapsed_ms, now_wall_ms);
        }
        let elapsed_s = elapsed_ms as f64 / 1000.0;
        let (arrival_rate, pareto_scale, pareto_alpha, _, gold_per_shopper) = self.params();
        let current_queue = self.queue_length.clamp(0.0, 1_000_000.0).floor() as u32;
        let r = calculate_grocery_line_offline(
            elapsed_s,
            arrival_rate,
            pareto_scale,
            pareto_alpha,
            current_queue,
            gold_per_shopper,
        );
        self.total_served += r.shoppers_served as f64;
        self.abandoned += r.shoppers_abandoned as f64;
        self.queue_length = (r.new_queue_length as f64).clamp(0.0, 1_000_000.0);
        self.last_save_at = now_wall_ms;

        SimStepResult {
            gold_earned: r.gold_earned.max(0.0),
            crystals_earned: 0,
            completed: false,
        }
    }

    pub fn reset(&mut self, now_wall_ms: u64) {
        self.queue_length = 3.0;
        self.total_served = 0.0;
        self.abandoned = 0.0;
        self.last_save_at = now_wall_ms;
    }

    pub fn apply_upgrade(&mut self, upgrade_id: &str) -> bool {
        match upgrade_id {
            "lane-regular" => {
                self.active_lane_id = "regular".to_string();
                self.queue_length = 3.0;
                true
            }
            "lane-express" => {
                self.active_lane_id = "express".to_string();
                self.queue_length = 3.0;
                true
            }
            "lane-self" => {
                self.active_lane_id = "self".to_string();
                self.queue_length = 3.0;
                true
            }
            "bagger" | "weekly-ad" => true,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grocery_line_active_tick_earns_expected_throughput() {
        let mut s = GroceryLineState::default();
        let res = s.tick(60_000, 1000);
        // E[S] = 30s -> 2 shoppers/min * 2 gold = 4 gold
        assert!((res.gold_earned - 4.0).abs() < 1e-9);
    }

    #[test]
    fn malformed_lane_save_cannot_overflow_offline_arrivals() {
        let mut lane = GroceryLineState {
            owned_upgrade_ids: vec!["weekly-ad".into(); 4096],
            queue_length: 1e100,
            ..Default::default()
        };
        let result = lane.simulate_offline(28_800_000, 28_800_000);
        assert!(result.gold_earned.is_finite());
        assert!(lane.queue_length <= 1_000_000.0);
        assert_eq!(lane.upgrade_level("weekly-ad"), 3);
    }
}
