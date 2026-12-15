import { useEffect, type MutableRefObject } from "react";
import type { MiniGamePlugin } from "@/engine/types";
import { broadcastTick, emitGoldEarned, emitCrystalEarned, emitArtifactEarned } from "@/engine/eventBus";
import { OFFLINE_SIM_CAP_MS, PLUGIN_LIMITS } from "@/engine/pluginValidation";
import { GameTicker } from "@/engine/ticker";

/**
 * Fallback presentation/JS ticker used when a game is not driven by the native
 * Rust `SimRuntime` (e.g. unit tests or non-Tauri browser preview).
 *
 * On wake (`elapsedMs > MAX_DELTA_MS`), advances by the exact `elapsedMs`
 * argument (capped at `OFFLINE_SIM_CAP_MS`) instead of re-reading a stale
 * `lastSaveAt` timestamp.
 */
export function usePluginTicker(
  plugin: MiniGamePlugin,
  loaded: boolean,
  stateRef: MutableRefObject<unknown>,
  setState: (next: unknown) => void,
  enabled = true
) {
  useEffect(() => {
    if (!loaded || !enabled) return;

    const emitRewards = (goldEarned: number, crystalsEarned: number, artifactId?: string) => {
      if (goldEarned > 0) {
        emitGoldEarned(plugin.id, Math.min(goldEarned, PLUGIN_LIMITS.goldPerTickMax));
      }
      if (crystalsEarned > 0) {
        emitCrystalEarned(plugin.id);
      }
      if (artifactId) {
        emitArtifactEarned(plugin.id, `${plugin.id}:${artifactId}`, 1);
      }
    };

    const ticker = new GameTicker(
      (deltaMs) => {
        const { next, goldEarned, crystalsEarned, artifactId } = plugin.tick(stateRef.current, deltaMs);
        stateRef.current = next;
        setState(next);
        broadcastTick(plugin.id, next);
        emitRewards(goldEarned, crystalsEarned, artifactId);
      },
      (elapsedMs) => {
        let remaining = Math.min(Math.max(0, elapsedMs), OFFLINE_SIM_CAP_MS);
        let current = stateRef.current;
        const CHUNK_MS = 60_000;

        while (remaining > 0) {
          const chunk = Math.min(remaining, CHUNK_MS);
          const { next, goldEarned, crystalsEarned, artifactId } = plugin.tick(current, chunk);
          emitRewards(goldEarned, crystalsEarned, artifactId);
          current = next;
          remaining -= chunk;
        }

        stateRef.current = current;
        setState(current);
        broadcastTick(plugin.id, current);
      }
    );

    ticker.start();
    return () => {
      ticker.stop();
    };
  }, [loaded, enabled, plugin, stateRef, setState]);
}
