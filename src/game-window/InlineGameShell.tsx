import { useState, useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { MiniGamePlugin, PluginComponentProps } from "@/engine/types";
import { useHubStore } from "@/store/hubStore";
import { saveGame, loadGame } from "@/engine/saveLoad";
import { broadcastTick, onGameStateUpdated } from "@/engine/eventBus";
import {
  fetchNativeGameState,
  isRustManagedGame,
  setNativeGameWindowOpen,
} from "@/engine/nativeSim";
import { usePluginTicker } from "./usePluginTicker";
import { canPurchaseUpgrade, purchaseUpgrade, getOwnedInstances, getUpgradeCost, getUpgradeLevel } from "@/engine/upgradeSystem";
import { DevCheatPanel } from "@/components/DevCheatPanel";

interface Props {
  plugin: MiniGamePlugin;
}

interface StateWithUpgrades {
  ownedUpgradeIds?: string[];
}

export function InlineGameShell({ plugin }: Props) {
  const [state, setState] = useState<unknown>(() => plugin.getInitialState());
  const [loaded, setLoaded] = useState(false);
  const stateRef = useRef<unknown>(state);
  const goldBalance = useHubStore((s) => s.gold.balance);
  const goldBalanceRef = useRef(goldBalance);
  const rustManaged = isRustManagedGame(plugin.id);

  useEffect(() => { stateRef.current = state; }, [state]);
  useEffect(() => { goldBalanceRef.current = goldBalance; }, [goldBalance]);

  useEffect(() => {
    if (rustManaged) {
      let unlisten: (() => void) | null = null;
      let cancelled = false;
      setNativeGameWindowOpen(plugin.id, true);
      fetchNativeGameState(plugin.id).then((rustState) => {
        if (cancelled) return;
        setState(rustState);
        stateRef.current = rustState;
        setLoaded(true);
      });
      onGameStateUpdated(({ gameId, state: next }) => {
        if (gameId === plugin.id) {
          stateRef.current = next;
          setState(next);
          broadcastTick(plugin.id, next);
        }
      }).then((fn) => {
        if (cancelled) fn();
        else unlisten = fn;
      });
      return () => {
        cancelled = true;
        unlisten?.();
        setNativeGameWindowOpen(plugin.id, false);
      };
    }

    loadGame<unknown>(plugin.id).then(async (saved) => {
      if (saved) {
        // hydrateState may be async (e.g. amusement-park computes offline
        // progress in Rust) — awaiting keeps `state` from becoming a Promise.
        const hydrated = await Promise.resolve(plugin.hydrateState(saved));
        setState(hydrated);
        stateRef.current = hydrated;
      }
      setLoaded(true);
    });
  }, [plugin, rustManaged]);

  usePluginTicker(plugin, loaded, stateRef, setState, !rustManaged);

  useEffect(() => {
    if (!loaded || rustManaged) return;
    const interval = setInterval(() => saveGame(plugin.id, stateRef.current), 30_000);
    return () => clearInterval(interval);
  }, [loaded, plugin.id, rustManaged]);

  // Save when the player switches away from big screen (fallback mode only)
  useEffect(() => {
    if (rustManaged) return;
    return () => { saveGame(plugin.id, stateRef.current); };
  }, [plugin.id, rustManaged]);

  async function handleReset() {
    if (rustManaged) {
      const next = await invoke("game_reset", { gameId: plugin.id });
      stateRef.current = next;
      setState(next);
      return;
    }
    const next = plugin.reset ? plugin.reset(stateRef.current) : plugin.getInitialState();
    stateRef.current = next;
    setState(next);
  }

  // Re-select an owned grouped upgrade — no cost, no ownership change.
  async function handleSelectUpgrade(upgradeId: string) {
    if (rustManaged) {
      const next = await invoke("game_select_upgrade", { gameId: plugin.id, upgradeId });
      stateRef.current = next;
      setState(next);
      return;
    }
    const def = plugin.upgrades.find((u) => u.id === upgradeId);
    if (!def) return;
    const owned = (stateRef.current as StateWithUpgrades).ownedUpgradeIds ?? [];
    if (!owned.includes(upgradeId)) return;
    const applied = def.apply(stateRef.current, 1);
    stateRef.current = applied;
    setState(applied);
  }

  async function handleUpgradePurchase(upgradeId: string) {
    const def = plugin.upgrades.find((u) => u.id === upgradeId);
    if (!def) return;
    const current = stateRef.current as StateWithUpgrades;
    const ownedIds = current.ownedUpgradeIds ?? [];
    const ownedInstances = getOwnedInstances(ownedIds);
    if (!canPurchaseUpgrade(plugin.upgrades, ownedInstances, upgradeId, goldBalanceRef.current)) return;
    const cost = getUpgradeCost(def, getUpgradeLevel(ownedInstances, upgradeId));
    if (rustManaged) {
      const next = await invoke("game_purchase_upgrade", {
        gameId: plugin.id,
        upgradeId,
        cost,
      });
      stateRef.current = next;
      setState(next);
      return;
    }
    // spendGold is async and may reject — only apply the upgrade if it succeeds.
    const success = await useHubStore.getState().spendGold(cost);
    if (!success) return;
    // Apply onto the latest state — ticks may have advanced it during the spend.
    const latest = stateRef.current as StateWithUpgrades;
    const newOwnedIds = purchaseUpgrade(latest.ownedUpgradeIds ?? ownedIds, upgradeId);
    const withNewUpgrade = { ...(latest as object), ownedUpgradeIds: newOwnedIds };
    const applied = def.apply(withNewUpgrade, 1);
    stateRef.current = applied;
    setState(applied);
  }

  const componentProps: PluginComponentProps = {
    state,
    onUpgradePurchase: handleUpgradePurchase,
    onSelectUpgrade: handleSelectUpgrade,
    onReset: handleReset,
    isPopOut: false,
  };

  if (!loaded) {
    return (
      <div className="flex items-center justify-center h-full text-white/30">
        Loading…
      </div>
    );
  }

  return (
    <div className="flex h-full flex-col">
      <div className="flex-1 overflow-auto">
        <plugin.Component {...componentProps} />
      </div>
      {import.meta.env.DEV && (
        <DevCheatPanel
          plugin={plugin}
          getState={() => stateRef.current}
          applyState={(next) => {
            stateRef.current = next;
            setState(next);
          }}
        />
      )}
    </div>
  );
}
