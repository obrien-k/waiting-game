/// Split elapsed work into complete cycles and the fraction already spent
/// on the next one. Rates are constant between player actions.
pub(super) fn advance_cycles(progress: f64, rate: f64, delta_ms: u64) -> Option<(u32, f64)> {
    if !(0.0..=1.0).contains(&progress) || !rate.is_finite() || rate <= 0.0 {
        return None;
    }
    let total = progress + rate * (delta_ms as f64 / 1_000.0);
    // Allow for roundoff at an exact boundary. Invalid saved rates must
    // never overflow the per-step artifact and crystal counts.
    let completed = (total + 1e-12).floor();
    if completed > u32::MAX as f64 {
        return None;
    }
    Some((completed as u32, (total - completed).max(0.0)))
}
