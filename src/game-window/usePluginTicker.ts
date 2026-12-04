import { useEffect, type MutableRefObject } from "react";
import type { MiniGamePlugin } from "@/engine/types";
import { broadcastTick, emitGoldEarned, emitCrystalEarned, emitArtifactEarned } from "@/engine/eventBus";
import { PLUGIN_LIMITS } from "@/engine/pluginValidation";
import { GameTicker } from "@/engine/ticker";

/**
 * Runs the 250 ms tick loop for an active game shell and routes sleep/idle
 * gaps (> MAX_DELTA_MS) through `plugin.hydrateState` so multi-completion
 * catch-up, the 8-hour cap, and Rust queue simulation all apply on wake.
 */
export function usePluginTicker(
  plugin: MiniGamePlugin,
  loaded: boolean,
  stateRef: MutableRefObject<unknown>,
  setState: (next: unknown) => void
) {
  useEffect(() => {
    if (!loaded) return;
    let cancelled = false;

    const ticker = new GameTicker(
      (deltaMs) => {
        const { next, goldEarned, crystalsEarned, artifactId } = plugin.tick(stateRef.current, deltaMs);
        stateRef.current = next;
        setState(next);
        broadcastTick(plugin.id, next);
        if (goldEarned > 0) {
          emitGoldEarned(plugin.id, Math.min(goldEarned, PLUGIN_LIMITS.goldPerTickMax));
        }
        if (crystalsEarned > 0) {
          emitCrystalEarned(plugin.id);
        }
        if (artifactId) {
          emitArtifactEarned(plugin.id, `${plugin.id}:${artifactId}`, 1);
        }
      },
      async () => {
        const hydrated = await Promise.resolve(plugin.hydrateState(stateRef.current));
        if (cancelled) return;
        stateRef.current = hydrated;
        setState(hydrated);
        broadcastTick(plugin.id, hydrated);
      }
    );

    ticker.start();
    return () => {
      cancelled = true;
      ticker.stop();
    };
  }, [loaded, plugin, stateRef, setState]);
}

