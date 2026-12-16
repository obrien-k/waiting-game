import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { CardThumbnail as Water } from "@/games/water-boil/CardThumbnail";
import { PaintDryCardThumbnail as Paint } from "@/games/paint-dry/CardThumbnail";
import { PlantGrowCardThumbnail as Plant } from "@/games/plant-grow/CardThumbnail";
import { GameCard } from "./GameCard";

const mocks = vi.hoisted(() => ({
  fetch: vi.fn(),
  listen: vi.fn(),
  broadcast: vi.fn(() => () => {}),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.fetch }));
vi.mock("@/engine/eventBus", () => ({
  onGameStateUpdated: mocks.listen,
  onTickBroadcast: mocks.broadcast,
}));
vi.mock("@/engine/windowManager", () => ({ openGameWindow: vi.fn() }));
vi.mock("@/store/hubStore", () => ({
  useHubStore: (select: (s: unknown) => unknown) =>
    select({ openWindowIds: new Set(), unlockedGameIds: new Set(), gold: { balance: 0 } }),
}));
vi.mock("@/store/gameRegistry", () => ({
  UNLOCK_COSTS: {},
  useGameRegistry: (select: (s: unknown) => unknown) => {
    const plugin = { name: "Wait", CardThumbnail: ({ state }: { state: string }) => <span>{state}</span> };
    return select({ plugins: { "water-boil": plugin, "plant-grow": plugin } });
  },
}));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

it("updates the three progress bars and kettle without animating each snapshot", () => {
  const { container } = render(<>
    <Water state={{ currentTemp: 60, heaterWatts: 50, potVolumeLiters: 0.5 }} />
    <Paint state={{ activeVariantId: "emulsion", progress: 0.5 }} />
    <Plant state={{ activeVariantId: "ryegrass", progress: 0.5 }} />
  </>);
  expect(container.querySelectorAll('[style*="width: 50%"]')).toHaveLength(3);
  expect(container.querySelector('svg g rect')?.getAttribute("height")).toBe("8");
  // Broad transitions on width and SVG geometry cause repeated WebKit paints.
  expect(container.querySelector('.transition-all, [style*="transition: all"]')).toBeNull();
});

it("shares a native listener, stops hidden previews and refetches on restore", async () => {
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(false);
  const unlisten = vi.fn();
  mocks.listen.mockResolvedValue(unlisten);
  mocks.fetch.mockResolvedValue("initial");
  const { unmount } = render(<>
    <GameCard gameId="water-boil" onFocus={vi.fn()} />
    <GameCard gameId="plant-grow" onFocus={vi.fn()} />
  </>);
  expect(await screen.findAllByText("initial")).toHaveLength(2);
  expect(mocks.listen).toHaveBeenCalledTimes(1);
  expect(mocks.broadcast).not.toHaveBeenCalled();
  const send = mocks.listen.mock.calls[0][0];
  act(() => send({ gameId: "water-boil", state: "hot" }));
  expect(screen.getByText("hot")).toBeTruthy();
  expect(screen.getByText("initial")).toBeTruthy();

  hidden.mockReturnValue(true);
  act(() => { document.dispatchEvent(new Event("visibilitychange")); });
  await waitFor(() => expect(unlisten).toHaveBeenCalledTimes(1));
  act(() => send({ gameId: "water-boil", state: "stale" }));
  expect(screen.queryByText("stale")).toBeNull();
  mocks.fetch.mockResolvedValue("resumed");
  hidden.mockReturnValue(false);
  act(() => { document.dispatchEvent(new Event("visibilitychange")); });
  expect(await screen.findAllByText("resumed")).toHaveLength(2);
  unmount();
  await waitFor(() => expect(unlisten).toHaveBeenCalledTimes(2));
});

it("ignores late snapshots and callbacks from a previous subscription", async () => {
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(false);
  const stop = vi.fn();
  mocks.listen.mockResolvedValue(stop);
  let finish!: (state: string) => void;
  mocks.fetch.mockImplementationOnce(() => new Promise<string>((resolve) => {
    finish = resolve;
  })).mockResolvedValue("fresh");
  render(<GameCard gameId="water-boil" onFocus={vi.fn()} />);
  await waitFor(() => expect(mocks.fetch).toHaveBeenCalledTimes(1));
  const oldListener = mocks.listen.mock.calls[0][0];
  act(() => oldListener({ gameId: "water-boil", state: "live" }));
  await act(async () => finish("stale"));
  expect(screen.getByText("live")).toBeTruthy();

  for (const isHidden of [true, false, true, false]) {
    hidden.mockReturnValue(isHidden);
    act(() => { document.dispatchEvent(new Event("visibilitychange")); });
  }
  expect(await screen.findByText("fresh")).toBeTruthy();
  expect(stop).toHaveBeenCalledTimes(2);
  expect(mocks.fetch).toHaveBeenCalledTimes(2);
  act(() => oldListener({ gameId: "water-boil", state: "stale" }));
  expect(screen.getByText("fresh")).toBeTruthy();
});
