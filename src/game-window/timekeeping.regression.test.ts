// Regression tests for the confirmed v0.3.3 wake/suspension double-counting bug:
// 60s active gameplay + 30s simulated suspension produced 150s of progression
// instead of 90s because usePluginTicker's onWake discarded `elapsedMs` and
// called plugin.hydrateState(stateRef.current) with a stale `lastSaveAt`.
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { renderHook, act } from "@testing-library/react";

vi.mock("@/engine/eventBus", () => ({
  broadcastTick: vi.fn(),
  emitGoldEarned: vi.fn(),
  emitCrystalEarned: vi.fn(),
  emitArtifactEarned: vi.fn(),
  emitOfflineMessage: vi.fn(),
}));
vi.mock("@/store/hubStore", () => ({
  useHubStore: Object.assign(
    (sel: (s: unknown) => unknown) => sel({ gold: { balance: 0 } }),
    { getState: () => ({ gold: { balance: 0 } }) }
  ),
}));

import { usePluginTicker } from "./usePluginTicker";
import waterBoilPlugin from "@/games/water-boil";
import paintDryPlugin from "@/games/paint-dry";
import plantGrowPlugin from "@/games/plant-grow";
import type { WaterBoilState } from "@/games/water-boil/waterBoilEngine";
import type { PaintDryState } from "@/games/paint-dry/paintDryEngine";
import type { PlantGrowState } from "@/games/plant-grow/plantGrowEngine";

describe("v0.3.3 timekeeping regression — 60s active + 30s suspended", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-01-01T00:00:00.000Z"));
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("water-boil: advances by 90s total (not 150s) after 60s active + 30s suspended", async () => {
    const initial = waterBoilPlugin.getInitialState() as WaterBoilState;
    const stateRef = { current: initial as unknown };
    const setState = vi.fn((next: unknown) => {
      stateRef.current = next;
    });

    renderHook(() => usePluginTicker(waterBoilPlugin, true, stateRef, setState));

    // 60s active gameplay (240 ticks of 250ms)
    for (let i = 0; i < 240; i++) {
      vi.advanceTimersByTime(250);
    }

    // Simulate 30s WebView suspension (clock jumps 30s, then next 250ms tick fires)
    vi.setSystemTime(Date.now() + 30_000);
    await act(async () => {
      vi.advanceTimersByTime(250);
      await Promise.resolve();
      await Promise.resolve();
    });

    const finalState = stateRef.current as WaterBoilState;
    // Expected: 20°C + (50W * 90.25s) / (0.5kg * 4182 J/kg°C) ≈ 22.158°C
    const expectedTemp90s = 20 + (50 * 90.25) / (0.5 * 4182);
    expect(finalState.currentTemp).toBeCloseTo(expectedTemp90s, 2);
  });

  it("paint-dry: advances by 90s total (not 150s) after 60s active + 30s suspended", async () => {
    const initial = paintDryPlugin.getInitialState() as PaintDryState;
    const stateRef = { current: initial as unknown };
    const setState = vi.fn((next: unknown) => {
      stateRef.current = next;
    });

    renderHook(() => usePluginTicker(paintDryPlugin, true, stateRef, setState));

    for (let i = 0; i < 240; i++) {
      vi.advanceTimersByTime(250);
    }

    vi.setSystemTime(Date.now() + 30_000);
    await act(async () => {
      vi.advanceTimersByTime(250);
      await Promise.resolve();
      await Promise.resolve();
    });

    const finalState = stateRef.current as PaintDryState;
    const expected90s = paintDryPlugin.tick(initial, 90_250).next as PaintDryState;
    expect(finalState.progress).toBeCloseTo(expected90s.progress, 3);
  });

  it("plant-grow: advances by 90s total (not 150s) after 60s active + 30s suspended", async () => {
    // Use sunflower (900s base) so 90s doesn't complete a 90s ryegrass cycle
    const initial: PlantGrowState = {
      ...(plantGrowPlugin.getInitialState() as PlantGrowState),
      activeVariantId: "sunflower",
    };
    const stateRef = { current: initial as unknown };
    const setState = vi.fn((next: unknown) => {
      stateRef.current = next;
    });

    renderHook(() => usePluginTicker(plantGrowPlugin, true, stateRef, setState));

    for (let i = 0; i < 240; i++) {
      vi.advanceTimersByTime(250);
    }

    vi.setSystemTime(Date.now() + 30_000);
    await act(async () => {
      vi.advanceTimersByTime(250);
      await Promise.resolve();
      await Promise.resolve();
    });

    const finalState = stateRef.current as PlantGrowState;
    const expectedProgress90s = 90.25 / 900;
    expect(finalState.progress).toBeCloseTo(expectedProgress90s, 3);
  });
});
