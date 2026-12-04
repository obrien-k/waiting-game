import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { GameTicker, MAX_DELTA_MS } from "./ticker";

describe("GameTicker", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-01-01T00:00:00.000Z"));
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("clamps elapsed time to MAX_DELTA_MS when no onWake handler is provided", () => {
    const onTick = vi.fn();
    const ticker = new GameTicker(onTick);
    ticker.start();

    // Simulate OS sleep: jump system clock forward 10 minutes without firing intervals,
    // then let the next 250 ms interval fire.
    vi.setSystemTime(Date.now() + 10 * 60_000);
    vi.advanceTimersByTime(250);

    expect(onTick).toHaveBeenCalledTimes(1);
    expect(onTick).toHaveBeenCalledWith(MAX_DELTA_MS);
    ticker.stop();
  });

  it("invokes onWake instead of onTick when elapsed exceeds MAX_DELTA_MS", async () => {
    const onTick = vi.fn();
    const onWake = vi.fn().mockResolvedValue(undefined);
    const ticker = new GameTicker(onTick, onWake);
    ticker.start();

    // Normal 250 ms tick runs onTick
    vi.advanceTimersByTime(250);
    expect(onTick).toHaveBeenCalledTimes(1);
    expect(onWake).not.toHaveBeenCalled();

    // Simulate 10 minutes of OS sleep
    vi.setSystemTime(Date.now() + 10 * 60_000);
    vi.advanceTimersByTime(250);

    expect(onWake).toHaveBeenCalledTimes(1);
    expect(onWake.mock.calls[0][0]).toBeGreaterThan(MAX_DELTA_MS);
    expect(onTick).toHaveBeenCalledTimes(1);

    // After async onWake settles, normal ticking resumes
    await vi.runAllTicks();
    await Promise.resolve();
    vi.advanceTimersByTime(250);
    expect(onTick).toHaveBeenCalledTimes(2);
    ticker.stop();
  });

  it("skips overlapping ticks while an async onWake is still pending", async () => {
    let resolveWake!: () => void;
    const wakePromise = new Promise<void>((r) => { resolveWake = r; });
    const onTick = vi.fn();
    const onWake = vi.fn(() => wakePromise);

    const ticker = new GameTicker(onTick, onWake);
    ticker.start();

    vi.setSystemTime(Date.now() + 60_000);
    vi.advanceTimersByTime(250);
    expect(onWake).toHaveBeenCalledTimes(1);

    // Additional intervals fire before wakePromise resolves — should not tick or re-wake
    vi.advanceTimersByTime(500);
    expect(onTick).not.toHaveBeenCalled();
    expect(onWake).toHaveBeenCalledTimes(1);

    resolveWake();
    await Promise.resolve();
    await Promise.resolve();

    vi.advanceTimersByTime(250);
    expect(onTick).toHaveBeenCalledTimes(1);
    ticker.stop();
  });
});

