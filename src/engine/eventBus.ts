import { emit, listen } from "@tauri-apps/api/event";
import type { GameTickBroadcast } from "./types";

// BroadcastChannel for high-frequency tick state (hub card live previews)
const channel = new BroadcastChannel("waiting-game-ticks");

export function broadcastTick(gameId: string, state: unknown) {
  const payload: GameTickBroadcast = { gameId, state, timestamp: Date.now() };
  channel.postMessage(payload);
}

export function onTickBroadcast(
  gameId: string,
  cb: (state: unknown) => void
): () => void {
  const handler = (event: MessageEvent<GameTickBroadcast>) => {
    if (event.data.gameId === gameId) {
      cb(event.data.state);
    }
  };
  channel.addEventListener("message", handler);
  return () => channel.removeEventListener("message", handler);
}

// Tauri events for low-frequency cross-window events (gold earned, etc.)

export interface GoldEarnedPayload {
  gameId: string;
  amount: number;
}

export async function emitGoldEarned(gameId: string, amount: number) {
  await emit("gold-earned", { gameId, amount } satisfies GoldEarnedPayload);
}

export async function onGoldEarned(
  cb: (payload: GoldEarnedPayload) => void
): Promise<() => void> {
  const unlisten = await listen<GoldEarnedPayload>("gold-earned", (event) => {
    cb(event.payload);
  });
  return unlisten;
}

export async function emitSaveRequested(gameId: string) {
  await emit("save-requested", { gameId });
}

export async function onSaveRequested(
  gameId: string,
  cb: () => void
): Promise<() => void> {
  const unlisten = await listen<{ gameId: string }>(
    "save-requested",
    (event) => {
      if (event.payload.gameId === gameId) cb();
    }
  );
  return unlisten;
}

export async function emitOfflineMessage(message: string) {
  await emit("offline-message", { message });
}

export async function onOfflineMessage(
  cb: (message: string) => void
): Promise<() => void> {
  const unlisten = await listen<{ message: string }>(
    "offline-message",
    (event) => cb(event.payload.message)
  );
  return unlisten;
}

export async function emitCrystalEarned(gameId: string) {
  await emit("crystal-earned", { gameId });
}

export async function onCrystalEarned(
  cb: (gameId: string) => void
): Promise<() => void> {
  const unlisten = await listen<{ gameId: string }>("crystal-earned", (event) => {
    cb(event.payload.gameId);
  });
  return unlisten;
}

export interface ArtifactEarnedPayload {
  gameId: string;
  /** Fully-qualified artifact type id, e.g. "plant-grow:oak". */
  artifactId: string;
  count: number;
}

export async function emitArtifactEarned(
  gameId: string,
  artifactId: string,
  count = 1
) {
  await emit("artifact-earned", {
    gameId,
    artifactId,
    count,
  } satisfies ArtifactEarnedPayload);
}

export async function onArtifactEarned(
  cb: (payload: ArtifactEarnedPayload) => void
): Promise<() => void> {
  const unlisten = await listen<ArtifactEarnedPayload>(
    "artifact-earned",
    (event) => cb(event.payload)
  );
  return unlisten;
}

export async function emitWindowClosed(gameId: string) {
  await emit("window-closed", { gameId });
}

export async function onWindowClosed(
  cb: (gameId: string) => void
): Promise<() => void> {
  const unlisten = await listen<{ gameId: string }>("window-closed", (event) => {
    cb(event.payload.gameId);
  });
  return unlisten;
}

export interface GameStateUpdatedPayload {
  gameId: string;
  state: unknown;
}

export async function onGameStateUpdated(
  cb: (payload: GameStateUpdatedPayload) => void
): Promise<() => void> {
  return listen<GameStateUpdatedPayload>("game-state-updated", (event) => {
    cb(event.payload);
  });
}

export interface OfflineSummaryPayload {
  gameId: string;
  goldEarned: number;
  crystalsEarned: number;
  artifacts: Record<string, number>;
  elapsedMs: number;
}

export async function onOfflineSummary(
  cb: (payload: OfflineSummaryPayload) => void
): Promise<() => void> {
  return listen<OfflineSummaryPayload>("offline-summary", (event) => {
    cb(event.payload);
  });
}
