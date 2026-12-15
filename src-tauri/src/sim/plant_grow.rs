use serde::{Deserialize, Serialize};
use std::collections::HashMap;


struct PlantVariantDef {
    id: &'static str,
    base_duration_seconds: f64,
    gold_per_completion: f64,
    is_hard_mode: bool,
}

const VARIANTS: &[PlantVariantDef] = &[
    PlantVariantDef {
        id: "ryegrass",
        base_duration_seconds: 90.0,
        gold_per_completion: 6.0,
        is_hard_mode: false,
    },
    PlantVariantDef {
        id: "sunflower",
        base_duration_seconds: 900.0,
        gold_per_completion: 22.0,
        is_hard_mode: false,
    },
    PlantVariantDef {
        id: "rose",
        base_duration_seconds: 7200.0,
        gold_per_completion: 75.0,
        is_hard_mode: false,
    },
    PlantVariantDef {
        id: "oak",
        base_duration_seconds: 172_800.0,
        gold_per_completion: 500.0,
        is_hard_mode: true,
    },
];

fn default_variant() -> String {
    "ryegrass".to_string()
}
fn default_multiplier() -> f64 {
    1.0
}
fn default_upgrades() -> Vec<String> {
    vec!["what-ryegrass".to_string(), "how-windowsill".to_string()]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlantGrowState {
    #[serde(default = "default_variant")]
    pub active_variant_id: String,
    #[serde(default = "default_multiplier")]
    pub condition_multiplier: f64,
    #[serde(default)]
    pub progress: f64,
    #[serde(default)]
    pub is_complete: bool,
    #[serde(default)]
    pub total_completions: u64,
    #[serde(default)]
    pub hard_mode_completions: u64,
    #[serde(default)]
    pub lifetime_gold: f64,
    #[serde(default = "default_upgrades")]
    pub owned_upgrade_ids: Vec<String>,
    #[serde(default)]
    pub last_save_at: u64,
}

impl Default for PlantGrowState {
    fn default() -> Self {
        Self {
            active_variant_id: default_variant(),
            condition_multiplier: 1.0,
            progress: 0.0,
            is_complete: false,
            total_completions: 0,
            hard_mode_completions: 0,
            lifetime_gold: 0.0,
            owned_upgrade_ids: default_upgrades(),
            last_save_at: 0,
        }
    }
}

#[derive(Debug, Default)]
pub struct PlantStepResult {
    pub gold_earned: f64,
    pub crystals_earned: u32,
    pub artifacts: HashMap<String, u32>,
    pub completed: bool,
}

impl PlantGrowState {
    fn variant(&self) -> &'static PlantVariantDef {
        VARIANTS
            .iter()
            .find(|v| v.id == self.active_variant_id)
            .unwrap_or(&VARIANTS[0])
    }

    pub fn rate_per_second(&self) -> f64 {
        let v = self.variant();
        if v.is_hard_mode {
            1.0 / v.base_duration_seconds
        } else {
            (1.0 / v.base_duration_seconds) * self.condition_multiplier
        }
    }

    /// Advances growth by `delta_ms`, automatically planting the next cycle on
    /// completion and preserving excess elapsed time across cycle boundaries.
    pub fn advance(&mut self, delta_ms: u64, now_wall_ms: u64) -> PlantStepResult {
        if delta_ms == 0 {
            return PlantStepResult::default();
        }
        if self.is_complete {
            self.progress = 0.0;
            self.is_complete = false;
        }

        let rate = self.rate_per_second();
        if rate <= 0.0 {
            return PlantStepResult::default();
        }

        let v = self.variant();
        let crystals_per_completion = if v.is_hard_mode { 1 } else { 0 };
        let mut remaining_s = delta_ms as f64 / 1000.0;
        let mut out = PlantStepResult::default();

        while remaining_s > 0.0 {
            let time_to_complete_s = (1.0 - self.progress).max(0.0) / rate;
            if remaining_s + 1e-12 >= time_to_complete_s {
                self.total_completions += 1;
                if v.is_hard_mode {
                    self.hard_mode_completions += 1;
                }
                self.lifetime_gold += v.gold_per_completion;
                out.gold_earned += v.gold_per_completion;
                out.crystals_earned += crystals_per_completion;
                *out.artifacts
                    .entry(format!("plant-grow:{}", v.id))
                    .or_insert(0) += 1;
                out.completed = true;
                self.progress = 0.0;
                self.is_complete = false;
                remaining_s = (remaining_s - time_to_complete_s).max(0.0);
            } else {
                self.progress += rate * remaining_s;
                remaining_s = 0.0;
            }
        }

        self.last_save_at = now_wall_ms;
        out
    }

    pub fn reset(&mut self, now_wall_ms: u64) {
        self.progress = 0.0;
        self.is_complete = false;
        self.last_save_at = now_wall_ms;
    }

    pub fn apply_upgrade(&mut self, upgrade_id: &str) -> bool {
        match upgrade_id {
            "what-ryegrass" => {
                self.active_variant_id = "ryegrass".to_string();
                self.progress = 0.0;
                self.is_complete = false;
                true
            }
            "what-sunflower" => {
                self.active_variant_id = "sunflower".to_string();
                self.progress = 0.0;
                self.is_complete = false;
                true
            }
            "what-rose" => {
                self.active_variant_id = "rose".to_string();
                self.progress = 0.0;
                self.is_complete = false;
                true
            }
            "what-oak" => {
                self.active_variant_id = "oak".to_string();
                self.progress = 0.0;
                self.is_complete = false;
                true
            }
            "how-windowsill" => {
                self.condition_multiplier = 1.0;
                true
            }
            "how-watering" => {
                self.condition_multiplier = 3.0;
                true
            }
            "how-fertilizer" => {
                self.condition_multiplier = 8.0;
                true
            }
            "how-greenhouse" => {
                self.condition_multiplier = 20.0;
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
    fn plant_grow_60s_active_plus_30s_sleep_equals_90s() {
        let mut s = PlantGrowState::default();
        s.apply_upgrade("what-sunflower");
        let now = 1_700_000_000_000u64;

        for i in 1..=60 {
            s.advance(1_000, now + i * 1_000);
        }
        s.advance(30_000, now + 90_000);

        assert!((s.progress - 90.0 / 900.0).abs() < 1e-12);
    }

    #[test]
    fn plant_grow_mints_namespaced_artifact_on_completion() {
        let mut s = PlantGrowState::default();
        let res = s.advance(90_000, 1000);
        assert!(res.completed);
        assert_eq!(res.gold_earned, 6.0);
        assert_eq!(res.artifacts.get("plant-grow:ryegrass"), Some(&1));
        assert_eq!(s.total_completions, 1);
        assert!(!s.is_complete);
    }

    #[test]
    fn plant_grow_preserves_excess_time_across_consecutive_completions() {
        // Ryegrass = 90s base -> 200s = 2 completions + 20s into 3rd (20/90 progress)
        let mut s_step = PlantGrowState::default();
        let mut step_gold = 0.0;
        for i in 1..=200 {
            step_gold += s_step.advance(1_000, i * 1_000).gold_earned;
        }

        let mut s_jump = PlantGrowState::default();
        let jump_res = s_jump.advance(200_000, 200_000);

        assert_eq!(s_step.total_completions, 2);
        assert_eq!(s_jump.total_completions, 2);
        assert_eq!(step_gold, 12.0);
        assert_eq!(jump_res.gold_earned, 12.0);
        assert_eq!(jump_res.artifacts.get("plant-grow:ryegrass"), Some(&2));
        assert!((s_step.progress - 20.0 / 90.0).abs() < 1e-9);
        assert!((s_jump.progress - 20.0 / 90.0).abs() < 1e-9);
    }
}
