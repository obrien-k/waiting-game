import { invoke } from "@tauri-apps/api/core";
import type { OfflineSummaryPayload } from "./eventBus";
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

export async function fetchNativeGameState(gameId: string): Promise<unknown> {
  return invoke("get_game_state", { gameId });
}

export async function setNativeGameWindowOpen(gameId: string, open: boolean): Promise<void> {
  await invoke("set_game_window_open", { gameId, open });
}
