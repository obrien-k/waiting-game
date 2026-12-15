use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const CHUNK_MS: u64 = 60_000;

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

    pub fn tick(&mut self, delta_ms: u64, now_wall_ms: u64) -> PlantStepResult {
        if self.is_complete || delta_ms == 0 {
            return PlantStepResult::default();
        }
        let rate = self.rate_per_second();
        let new_progress = (self.progress + rate * (delta_ms as f64 / 1000.0)).min(1.0);

        if new_progress >= 1.0 {
            let v = self.variant();
            let crystals = if v.is_hard_mode { 1 } else { 0 };
            self.progress = 1.0;
            self.is_complete = true;
            self.total_completions += 1;
            if v.is_hard_mode {
                self.hard_mode_completions += 1;
            }
            self.lifetime_gold += v.gold_per_completion;
            self.last_save_at = now_wall_ms;

            let mut artifacts = HashMap::new();
            artifacts.insert(format!("plant-grow:{}", v.id), 1);

            PlantStepResult {
                gold_earned: v.gold_per_completion,
                crystals_earned: crystals,
                artifacts,
                completed: true,
            }
        } else {
            self.progress = new_progress;
            PlantStepResult::default()
        }
    }

    pub fn reset(&mut self, now_wall_ms: u64) {
        self.progress = 0.0;
        self.is_complete = false;
        self.last_save_at = now_wall_ms;
    }

    pub fn simulate_auto_reset(&mut self, elapsed_ms: u64, now_wall_ms: u64) -> PlantStepResult {
        if elapsed_ms == 0 {
            return PlantStepResult::default();
        }
        let mut remaining = elapsed_ms;
        let mut out = PlantStepResult::default();

        while remaining > 0 {
            let delta = remaining.min(CHUNK_MS);
            let res = self.tick(delta, now_wall_ms);
            out.gold_earned += res.gold_earned;
            out.crystals_earned += res.crystals_earned;
            for (k, v) in res.artifacts {
                *out.artifacts.entry(k).or_insert(0) += v;
            }
            if res.completed {
                out.completed = true;
            }
            if self.is_complete {
                self.reset(now_wall_ms);
            }
            remaining -= delta;
        }
        self.last_save_at = now_wall_ms;
        out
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
            s.tick(1_000, now + i * 1_000);
        }
        s.simulate_auto_reset(30_000, now + 90_000);

        assert!((s.progress - 90.0 / 900.0).abs() < 1e-12);
    }

    #[test]
    fn plant_grow_mints_namespaced_artifact_on_completion() {
        let mut s = PlantGrowState::default();
        let res = s.tick(90_000, 1000);
        assert!(res.completed);
        assert_eq!(res.gold_earned, 6.0);
        assert_eq!(res.artifacts.get("plant-grow:ryegrass"), Some(&1));
    }
}
