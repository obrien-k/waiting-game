use serde::Serialize;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
#[cfg(test)]
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// 8-hour ceiling on offline and sleep reconciliation (matches TS `OFFLINE_SIM_CAP_MS`).
pub const OFFLINE_SIM_CAP_MS: u64 = 8 * 60 * 60 * 1000;

/// Threshold above which a single tick gap is treated as OS sleep/suspension.
pub const SLEEP_THRESHOLD_MS: u64 = 5_000;

/// Injectable dual-clock source (monotonic + wall clock) for deterministic testing.
pub trait Clock: Send + Sync {
    fn now_mono_ms(&self) -> u64;
    fn now_wall_ms(&self) -> u64;
}

pub struct SystemClock {
    epoch: Instant,
}

impl SystemClock {
    pub fn new() -> Self {
        Self {
            epoch: Instant::now(),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn now_mono_ms(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64
    }

    fn now_wall_ms(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }
}

/// Deterministic mock clock for unit and regression tests.
#[cfg(test)]
pub struct MockClock {
    mono_ms: AtomicU64,
    wall_ms: AtomicU64,
}

#[cfg(test)]
impl MockClock {
    pub fn new(initial_mono_ms: u64, initial_wall_ms: u64) -> Self {
        Self {
            mono_ms: AtomicU64::new(initial_mono_ms),
            wall_ms: AtomicU64::new(initial_wall_ms),
        }
    }

    /// Advance both monotonic and wall clocks (normal awake time or Windows QPC sleep).
    pub fn advance_both(&self, delta_ms: u64) {
        self.mono_ms.fetch_add(delta_ms, Ordering::SeqCst);
        self.wall_ms.fetch_add(delta_ms, Ordering::SeqCst);
    }

    /// Advance only wall clock (simulates macOS/Linux OS sleep where Instant pauses).
    pub fn advance_wall_only(&self, delta_ms: u64) {
        self.wall_ms.fetch_add(delta_ms, Ordering::SeqCst);
    }

    /// Advance only monotonic clock (simulates awake time while wall clock is frozen/skewed).
    pub fn advance_mono_only(&self, delta_ms: u64) {
        self.mono_ms.fetch_add(delta_ms, Ordering::SeqCst);
    }

    /// Set wall clock directly (simulates backward or forward NTP/manual clock jump).
    pub fn set_wall_ms(&self, wall_ms: u64) {
        self.wall_ms.store(wall_ms, Ordering::SeqCst);
    }
}

#[cfg(test)]
impl Clock for MockClock {
    fn now_mono_ms(&self) -> u64 {
        self.mono_ms.load(Ordering::SeqCst)
    }

    fn now_wall_ms(&self) -> u64 {
        self.wall_ms.load(Ordering::SeqCst)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElapsedKind {
    /// Normal active/background progression while OS is awake (uncapped).
    Active,
    /// System sleep or long process suspension (reconciled with 8h cap).
    SleepOrOffline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ElapsedStep {
    pub delta_ms: u64,
    pub kind: ElapsedKind,
}

/// Tracks monotonic and wall-clock progression across ticks, sleep, and clock jumps.
pub struct Timekeeper {
    last_mono_ms: u64,
    last_wall_ms: u64,
}

impl Timekeeper {
    pub fn new(clock: &dyn Clock) -> Self {
        Self {
            last_mono_ms: clock.now_mono_ms(),
            last_wall_ms: clock.now_wall_ms(),
        }
    }

    /// Computes offline elapsed time across app restart, clamped to `[0, OFFLINE_SIM_CAP_MS]`.
    pub fn offline_elapsed_ms(last_accounted_wall_ms: u64, now_wall_ms: u64) -> u64 {
        if last_accounted_wall_ms == 0 {
            return 0;
        }
        now_wall_ms
            .saturating_sub(last_accounted_wall_ms)
            .min(OFFLINE_SIM_CAP_MS)
    }

    /// Advances timekeeper state and classifies the elapsed interval.
    pub fn step(&mut self, clock: &dyn Clock) -> ElapsedStep {
        let now_mono = clock.now_mono_ms();
        let now_wall = clock.now_wall_ms();

        let mono_delta = now_mono.saturating_sub(self.last_mono_ms);
        let wall_delta = now_wall.saturating_sub(self.last_wall_ms);

        self.last_mono_ms = now_mono;
        self.last_wall_ms = now_wall;

        // Case 1: OS sleep on macOS/Linux (monotonic paused while wall clock advanced)
        // or large forward wall-clock jump.
        if wall_delta > mono_delta.saturating_add(SLEEP_THRESHOLD_MS) {
            return ElapsedStep {
                delta_ms: wall_delta.min(OFFLINE_SIM_CAP_MS),
                kind: ElapsedKind::SleepOrOffline,
            };
        }

        // macOS App Nap can coalesce the one-second wakeups for many seconds
        // while both clocks keep running. Sleep pauses Instant (case 1).
        // Keep awake checkout progress fractional across these delayed ticks.
        let delayed_awake = cfg!(target_os = "macos") && mono_delta < OFFLINE_SIM_CAP_MS;
        // Preserve the conservative cap for long gaps and Windows QPC sleep.
        if mono_delta > SLEEP_THRESHOLD_MS && !delayed_awake {
            let gap = if wall_delta > 0 {
                mono_delta.min(wall_delta)
            } else {
                mono_delta
            };
            return ElapsedStep {
                delta_ms: gap.min(OFFLINE_SIM_CAP_MS),
                kind: ElapsedKind::SleepOrOffline,
            };
        }

        // Case 3: Normal awake tick. Uses monotonic delta, immune to wall-clock adjustments.
        ElapsedStep {
            delta_ms: mono_delta,
            kind: ElapsedKind::Active,
        }
    }
}

/// Crash-consistent JSON write: write to `.tmp`, `sync_all()`, then atomic rename.
pub fn atomic_write_json<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_path = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec(value)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp_path)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }
    fs::rename(&tmp_path, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_60s_plus_sleep_30s_equals_90s_macos_linux_sleep() {
        let clock = MockClock::new(0, 1_700_000_000_000);
        let mut tk = Timekeeper::new(&clock);
        let mut total_ms = 0u64;

        // 60 seconds of 1s active ticks
        for _ in 0..60 {
            clock.advance_both(1_000);
            let step = tk.step(&clock);
            assert_eq!(step.kind, ElapsedKind::Active);
            assert_eq!(step.delta_ms, 1_000);
            total_ms += step.delta_ms;
        }
        assert_eq!(total_ms, 60_000);

        // 30 seconds of macOS/Linux sleep (wall advances, mono pauses)
        clock.advance_wall_only(30_000);
        let wake_step = tk.step(&clock);
        assert_eq!(wake_step.kind, ElapsedKind::SleepOrOffline);
        assert_eq!(wake_step.delta_ms, 30_000);
        total_ms += wake_step.delta_ms;

        assert_eq!(total_ms, 90_000);
    }

    #[test]
    fn repeated_sleep_and_resume_cycles() {
        let clock = MockClock::new(0, 1_700_000_000_000);
        let mut tk = Timekeeper::new(&clock);
        let mut total_ms = 0u64;

        for _ in 0..5 {
            for _ in 0..10 {
                clock.advance_both(1_000);
                total_ms += tk.step(&clock).delta_ms;
            }
            clock.advance_wall_only(20_000);
            let s = tk.step(&clock);
            assert_eq!(s.kind, ElapsedKind::SleepOrOffline);
            total_ms += s.delta_ms;
        }

        assert_eq!(total_ms, 5 * (10_000 + 20_000));
    }

    #[test]
    fn windows_qpc_sleep_is_detected_and_capped() {
        let clock = MockClock::new(0, 1_700_000_000_000);
        let mut tk = Timekeeper::new(&clock);

        // Simulate 10 hours of Windows sleep where both QPC and wall clock advance
        clock.advance_both(10 * 60 * 60 * 1000);
        let step = tk.step(&clock);
        assert_eq!(step.kind, ElapsedKind::SleepOrOffline);
        assert_eq!(step.delta_ms, OFFLINE_SIM_CAP_MS);
    }

    #[test]
    fn extended_awake_background_is_not_capped_at_8h() {
        let clock = MockClock::new(0, 1_700_000_000_000);
        let mut tk = Timekeeper::new(&clock);
        let mut total_ms = 0u64;

        // 10 hours of 1s active ticks while OS is awake
        for _ in 0..(10 * 3600) {
            clock.advance_both(1_000);
            let step = tk.step(&clock);
            assert_eq!(step.kind, ElapsedKind::Active);
            total_ms += step.delta_ms;
        }
        assert_eq!(total_ms, 10 * 3600 * 1000);
    }

    #[test]
    fn backward_wall_clock_jump_does_not_stall_or_regress_active_ticks() {
        let clock = MockClock::new(0, 1_700_000_000_000);
        let mut tk = Timekeeper::new(&clock);

        // User sets system clock backward by 1 hour while app is running
        clock.set_wall_ms(1_700_000_000_000 - 3_600_000);
        clock.advance_mono_only(1_000);
        let step = tk.step(&clock);
        assert_eq!(step.kind, ElapsedKind::Active);
        assert_eq!(step.delta_ms, 1_000);

        // Offline restart with backward wall clock yields 0 (never negative)
        assert_eq!(
            Timekeeper::offline_elapsed_ms(1_700_000_000_000, 1_700_000_000_000 - 3_600_000),
            0
        );
    }

    #[test]
    fn forward_wall_clock_jump_is_bounded_by_offline_cap() {
        let clock = MockClock::new(0, 1_700_000_000_000);
        let mut tk = Timekeeper::new(&clock);

        // User jumps wall clock forward by 24 hours
        clock.set_wall_ms(1_700_000_000_000 + 24 * 3_600_000);
        clock.advance_mono_only(1_000);
        let step = tk.step(&clock);
        assert_eq!(step.kind, ElapsedKind::SleepOrOffline);
        assert_eq!(step.delta_ms, OFFLINE_SIM_CAP_MS);

        // Next tick cannot replay the jump
        clock.advance_both(1_000);
        let next = tk.step(&clock);
        assert_eq!(next.kind, ElapsedKind::Active);
        assert_eq!(next.delta_ms, 1_000);
    }

    #[test]
    fn atomic_write_json_persists_cleanly_without_leaving_tmp() {
        let dir = std::env::temp_dir().join(format!("wg_test_{}", std::process::id()));
        let target = dir.join("runtime_state.json");
        let payload = serde_json::json!({ "gold": 42, "boils": 3 });
        atomic_write_json(&target, &payload).unwrap();

        let read_back: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&target).unwrap()).unwrap();
        assert_eq!(read_back["gold"], 42);
        assert!(!target.with_extension("json.tmp").exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
