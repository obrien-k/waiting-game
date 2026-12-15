use serde::{Deserialize, Serialize};
use crate::sim::water_boil::SimStepResult;

const MW_WATER: f64 = 0.018;
const R_GAS: f64 = 8.314;
const AMBIENT_C: f64 = 20.0;
const SOLVENT_DENSITY: f64 = 1000.0;
const H0: f64 = 0.0015;
const K_CONV: f64 = 0.004795;

struct PaintVariantDef {
    id: &'static str,
    base_duration_seconds: f64,
    gold_per_completion: f64,
    is_hard_mode: bool,
    wet_thickness_microns: f64,
    solvent_volume_fraction: f64,
    volatility: f64,
}

const VARIANTS: &[PaintVariantDef] = &[
    PaintVariantDef {
        id: "emulsion",
        base_duration_seconds: 2400.0,
        gold_per_completion: 8.0,
        is_hard_mode: false,
        wet_thickness_microns: 100.0,
        solvent_volume_fraction: 0.5,
        volatility: 1.0,
    },
    PaintVariantDef {
        id: "matte",
        base_duration_seconds: 5280.0,
        gold_per_completion: 18.0,
        is_hard_mode: false,
        wet_thickness_microns: 110.0,
        solvent_volume_fraction: 0.5,
        volatility: 0.5,
    },
    PaintVariantDef {
        id: "gloss",
        base_duration_seconds: 19800.0,
        gold_per_completion: 60.0,
        is_hard_mode: false,
        wet_thickness_microns: 150.0,
        solvent_volume_fraction: 0.55,
        volatility: 0.2,
    },
    PaintVariantDef {
        id: "enamel",
        base_duration_seconds: 432_000.0,
        gold_per_completion: 500.0,
        is_hard_mode: true,
        wet_thickness_microns: 300.0,
        solvent_volume_fraction: 0.45,
        volatility: 0.05,
    },
];

fn default_variant() -> String {
    "emulsion".to_string()
}
fn default_air_velocity() -> f64 {
    0.1
}
fn default_rel_humidity() -> f64 {
    0.6
}
fn default_film_temp() -> f64 {
    20.0
}
fn default_upgrades() -> Vec<String> {
    vec!["what-emulsion".to_string(), "how-still".to_string()]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaintDryState {
    #[serde(default = "default_variant")]
    pub active_variant_id: String,
    #[serde(default = "default_air_velocity")]
    pub air_velocity: f64,
    #[serde(default = "default_rel_humidity")]
    pub rel_humidity: f64,
    #[serde(default = "default_film_temp")]
    pub film_temp_c: f64,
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

impl Default for PaintDryState {
    fn default() -> Self {
        Self {
            active_variant_id: default_variant(),
            air_velocity: 0.1,
            rel_humidity: 0.6,
            film_temp_c: 20.0,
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

fn psat_kpa(temp_c: f64) -> f64 {
    0.6108 * ((17.27 * temp_c) / (temp_c + 237.3)).exp()
}

fn vapour_conc(temp_c: f64, rel_humidity: f64) -> f64 {
    let p_pa = rel_humidity * psat_kpa(temp_c) * 1000.0;
    (p_pa * MW_WATER) / (R_GAS * (temp_c + 273.15))
}

impl PaintDryState {
    fn variant(&self) -> &'static PaintVariantDef {
        VARIANTS
            .iter()
            .find(|v| v.id == self.active_variant_id)
            .unwrap_or(&VARIANTS[0])
    }

    pub fn rate_per_second(&self) -> f64 {
        let v = self.variant();
        if v.is_hard_mode {
            return 1.0 / v.base_duration_seconds;
        }
        let h_m = H0 + K_CONV * self.air_velocity.max(0.0).sqrt();
        let c_surface = vapour_conc(self.film_temp_c, 1.0);
        let c_air = vapour_conc(AMBIENT_C, self.rel_humidity);
        let flux = h_m * v.volatility * (c_surface - c_air).max(0.0);
        let mass_per_area =
            SOLVENT_DENSITY * v.wet_thickness_microns * 1e-6 * v.solvent_volume_fraction;
        flux / mass_per_area
    }

    /// Advances drying by `delta_ms`, automatically starting the next coat on
    /// completion and preserving excess elapsed time across cycle boundaries.
    pub fn advance(&mut self, delta_ms: u64, now_wall_ms: u64) -> SimStepResult {
        if delta_ms == 0 {
            return SimStepResult::default();
        }
        if self.is_complete {
            self.progress = 0.0;
            self.is_complete = false;
        }

        let rate = self.rate_per_second();
        if rate <= 0.0 {
            return SimStepResult::default();
        }

        let v = self.variant();
        let crystals_per_completion = if v.is_hard_mode { 1 } else { 0 };
        let mut remaining_s = delta_ms as f64 / 1000.0;
        let mut total_gold = 0.0;
        let mut total_crystals = 0;
        let mut any_completed = false;

        while remaining_s > 0.0 {
            let time_to_complete_s = (1.0 - self.progress).max(0.0) / rate;
            if remaining_s + 1e-12 >= time_to_complete_s {
                self.total_completions += 1;
                if v.is_hard_mode {
                    self.hard_mode_completions += 1;
                }
                self.lifetime_gold += v.gold_per_completion;
                total_gold += v.gold_per_completion;
                total_crystals += crystals_per_completion;
                any_completed = true;
                self.progress = 0.0;
                self.is_complete = false;
                remaining_s = (remaining_s - time_to_complete_s).max(0.0);
            } else {
                self.progress += rate * remaining_s;
                remaining_s = 0.0;
            }
        }

        self.last_save_at = now_wall_ms;
        SimStepResult {
            gold_earned: total_gold,
            crystals_earned: total_crystals,
            completed: any_completed,
        }
    }

    pub fn reset(&mut self, now_wall_ms: u64) {
        self.progress = 0.0;
        self.is_complete = false;
        self.last_save_at = now_wall_ms;
    }

    pub fn apply_upgrade(&mut self, upgrade_id: &str) -> bool {
        match upgrade_id {
            "what-emulsion" => {
                self.active_variant_id = "emulsion".to_string();
                self.progress = 0.0;
                self.is_complete = false;
                true
            }
            "what-matte" => {
                self.active_variant_id = "matte".to_string();
                self.progress = 0.0;
                self.is_complete = false;
                true
            }
            "what-gloss" => {
                self.active_variant_id = "gloss".to_string();
                self.progress = 0.0;
                self.is_complete = false;
                true
            }
            "what-enamel" => {
                self.active_variant_id = "enamel".to_string();
                self.progress = 0.0;
                self.is_complete = false;
                true
            }
            "how-still" => {
                self.air_velocity = 0.1;
                self.rel_humidity = 0.6;
                self.film_temp_c = 20.0;
                true
            }
            "how-fan" => {
                self.air_velocity = 2.5;
                self.rel_humidity = 0.6;
                self.film_temp_c = 20.0;
                true
            }
            "how-dehumidifier" => {
                self.air_velocity = 2.5;
                self.rel_humidity = 0.2;
                self.film_temp_c = 20.0;
                true
            }
            "how-heatlamp" => {
                self.air_velocity = 2.5;
                self.rel_humidity = 0.2;
                self.film_temp_c = 48.0;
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
    fn paint_dry_60s_active_plus_30s_sleep_equals_90s() {
        let mut s1 = PaintDryState::default();
        let now = 1_700_000_000_000u64;
        for i in 1..=60 {
            s1.advance(1_000, now + i * 1_000);
        }
        s1.advance(30_000, now + 90_000);

        let mut s2 = PaintDryState::default();
        s2.advance(90_000, now + 90_000);
        assert!((s1.progress - s2.progress).abs() < 1e-12);
    }

    #[test]
    fn hard_mode_enamel_ignores_heatlamp_and_awards_crystal() {
        let mut s = PaintDryState::default();
        s.apply_upgrade("how-heatlamp");
        s.apply_upgrade("what-enamel");
        assert!((s.rate_per_second() - 1.0 / 432_000.0).abs() < 1e-12);

        let res = s.advance(432_000 * 1_000, 1000);
        assert!(res.completed);
        assert_eq!(res.crystals_earned, 1);
        assert_eq!(res.gold_earned, 500.0);
        assert_eq!(s.total_completions, 1);
        assert!(!s.is_complete);
    }

    #[test]
    fn paint_dry_preserves_excess_time_across_consecutive_completions() {
        let mut s_step = PaintDryState {
            air_velocity: 1000.0,
            rel_humidity: 0.0,
            film_temp_c: 95.0,
            ..Default::default()
        };
        let mut step_gold = 0.0;
        for i in 1..=10 {
            step_gold += s_step.advance(1_000, i * 1_000).gold_earned;
        }

        let mut s_jump = PaintDryState {
            air_velocity: 1000.0,
            rel_humidity: 0.0,
            film_temp_c: 95.0,
            ..Default::default()
        };
        let jump_res = s_jump.advance(10_000, 10_000);

        assert!(s_step.total_completions > 1);
        assert_eq!(s_step.total_completions, s_jump.total_completions);
        assert_eq!(step_gold, jump_res.gold_earned);
        assert!((s_step.progress - s_jump.progress).abs() < 1e-9);
    }
}
