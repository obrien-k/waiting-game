import { invoke } from "@tauri-apps/api/core";
import { onGameStateUpdated, type OfflineSummaryPayload } from "./eventBus";
import { formatGold } from "./currency";

const NATIVE_SIM_GAME_IDS = new Set([
  "water-boil",
  "paint-dry",
  "plant-grow",
  "amusement-park",
  "dev-instant",
  "dev-paint",
  "dev-plant",
]);

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function isRustManagedGame(gameId: string): boolean {
  return isTauriRuntime() && NATIVE_SIM_GAME_IDS.has(gameId);
}

export function formatOfflineSummary(s: OfflineSummaryPayload): string {
  const goldStr = `◈ ${formatGold(s.goldEarned)}`;
  const crystalStr = s.crystalsEarned > 0 ? ` +${s.crystalsEarned} 💎` : "";
  const artifactEntries = Object.entries(s.artifacts ?? {});
  const artifactStr =
    artifactEntries.length > 0
      ? ` (${artifactEntries.map(([id, count]) => `+${count} ${id.split(":")[1] ?? id}`).join(" ")})`
      : "";

  switch (s.gameId) {
    case "water-boil":
      return `Your kettle earned ${goldStr} while you were away!`;
    case "paint-dry":
      return `Your paint dried to ${goldStr} while you were away!${crystalStr}`;
    case "plant-grow":
      return `Your garden grew ${goldStr} while you were away!${artifactStr}${crystalStr}`;
    case "amusement-park":
      return `Your checkout lane earned ${goldStr} while you were away!`;
    default:
      return `Earned ${goldStr} while you were away!${crystalStr}`;
  }
}

// Only presentation follows visibility. Rust keeps simulating and the view
// takes a fresh snapshot whenever it becomes visible again.
export function whileVisible(subscribe: () => () => void) {
  let stop: (() => void) | undefined;
  function update() {
    if (document.hidden) {
      stop?.();
      stop = undefined;
    } else {
      stop ??= subscribe();
    }
  }
  document.addEventListener("visibilitychange", update);
  update();
  return () => {
    document.removeEventListener("visibilitychange", update);
    stop?.();
  };
}

// One Tauri subscription per WebView. The hub can have many cards, but
// only the card for the changed game needs the snapshot.
type Receive = (state: unknown) => void;
const views = new Map<string, Set<Receive>>();
let listening: Promise<() => void> | undefined;

export function watchNativeGame(gameId: string, receive: Receive) {
  return whileVisible(() => {
    const callbacks = views.get(gameId) ?? new Set<Receive>();
    views.set(gameId, callbacks);
    let active = true;
    let receivedUpdate = false;
    const update: Receive = (state) => {
      receivedUpdate = true;
      receive(state);
    };
    callbacks.add(update);
    if (!listening) {
      const subscription = onGameStateUpdated(({ gameId, state }) => {
        if (listening === subscription) views.get(gameId)?.forEach((cb) => cb(state));
      });
      listening = subscription;
    }
    // Register before fetching. An older fetch must not overwrite a live event.
    listening.then(async () => {
      if (!active) return;
      const state = await invoke("get_game_state", { gameId });
      if (active && !receivedUpdate) receive(state);
    }).catch((error) => console.error("Failed to load native game", gameId, error));

    return () => {
      active = false;
      callbacks.delete(update);
      if (!callbacks.size) views.delete(gameId);
      if (!views.size) {
        listening?.then((stop) => stop());
        listening = undefined;
      }
    };
  });
}

export async function setNativeGameWindowOpen(gameId: string, open: boolean): Promise<void> {
  await invoke("set_game_window_open", { gameId, open });
}
