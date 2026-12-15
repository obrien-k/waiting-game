import { useState, useEffect, useRef } from "react";
import type { MouseEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { MiniGamePlugin, PluginComponentProps } from "@/engine/types";
import { useHubStore, startHubStateSync } from "@/store/hubStore";
import { saveGame, loadGame } from "@/engine/saveLoad";
import { broadcastTick, emitWindowClosed, onGameStateUpdated } from "@/engine/eventBus";
import {
  fetchNativeGameState,
  isRustManagedGame,
  setNativeGameWindowOpen,
} from "@/engine/nativeSim";
import { usePluginTicker } from "./usePluginTicker";
import { canPurchaseUpgrade, purchaseUpgrade, getOwnedInstances, getUpgradeCost, getUpgradeLevel } from "@/engine/upgradeSystem";
import { GameErrorBoundary } from "./GameErrorBoundary";
import { DevCheatPanel } from "@/components/DevCheatPanel";

interface Props {
  plugin: MiniGamePlugin;
}

interface StateWithUpgrades {
  ownedUpgradeIds?: string[];
}

export function GameWindowShell({ plugin }: Props) {
  const [state, setState] = useState<unknown>(() => plugin.getInitialState());
  const [alwaysOnTop, setAlwaysOnTop] = useState(true);
  const [loaded, setLoaded] = useState(false);
  const stateRef = useRef<unknown>(state);
  const goldBalance = useHubStore((s) => s.gold.balance);
  const goldBalanceRef = useRef(goldBalance);
  const rustManaged = isRustManagedGame(plugin.id);

  useEffect(() => { stateRef.current = state; }, [state]);
  useEffect(() => { goldBalanceRef.current = goldBalance; }, [goldBalance]);

  // Sync gold balance on mount, then keep it live. The hub credits gold this
  // window earns; without the subscription our balance would freeze at the
  // mount value and earned upgrades would read as unaffordable.
  useEffect(() => {
    startHubStateSync();
    useHubStore.getState().hydrate();
  }, []);

  // Hydrate from Rust SimRuntime (or legacy save file in non-Tauri/test mode)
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
        const hydrated = await Promise.resolve(plugin.hydrateState(saved));
        setState(hydrated);
        stateRef.current = hydrated;
      }
      setLoaded(true);
    });
  }, [plugin, rustManaged]);

  // Fallback JS tick loop only when not managed by Rust
  usePluginTicker(plugin, loaded, stateRef, setState, !rustManaged);

  // Auto-save every 30s (fallback mode only; Rust persists atomically)
  useEffect(() => {
    if (!loaded || rustManaged) return;
    const interval = setInterval(() => {
      saveGame(plugin.id, stateRef.current);
    }, 30_000);
    return () => clearInterval(interval);
  }, [loaded, plugin.id, rustManaged]);

  // Save on OS-level close (Cmd+W, force quit, etc.)
  useEffect(() => {
    const win = getCurrentWindow();
    const unlistenPromise = win.listen("tauri://close-requested", async () => {
      if (rustManaged) {
        await setNativeGameWindowOpen(plugin.id, false);
      } else {
        await saveGame(plugin.id, stateRef.current);
      }
      await emitWindowClosed(plugin.id);
      await win.destroy();
    });
    return () => { unlistenPromise.then((u) => u()); };
  }, [plugin.id, rustManaged]);

  async function handleTitleDragStart(e: MouseEvent) {
    if (e.button !== 0) return;
    e.preventDefault();
    await getCurrentWindow().startDragging();
  }

  async function toggleAlwaysOnTop() {
    const next = !alwaysOnTop;
    await getCurrentWindow().setAlwaysOnTop(next);
    setAlwaysOnTop(next);
  }

  async function handleClose() {
    if (rustManaged) {
      await setNativeGameWindowOpen(plugin.id, false);
    } else {
      await saveGame(plugin.id, stateRef.current);
    }
    await emitWindowClosed(plugin.id);
    await getCurrentWindow().destroy();
  }

  async function handleReset() {
    if (rustManaged) {
      const next = await invoke("game_reset", { gameId: plugin.id });
      stateRef.current = next;
      setState(next);
      return;
    }
    const next = plugin.reset
      ? plugin.reset(stateRef.current)
      : plugin.getInitialState();
    stateRef.current = next;
    setState(next);
  }

  // Switch the active selection within a grouped upgrade. Unlike a purchase,
  // this costs no gold and doesn't change ownership — it only re-applies the
  // owned upgrade's effect (e.g. swap variant or condition).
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

    if (
      !canPurchaseUpgrade(
        plugin.upgrades,
        ownedInstances,
        upgradeId,
        goldBalanceRef.current
      )
    ) {
      return;
    }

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

    const success = await useHubStore.getState().spendGold(cost);
    if (!success) return;

    const latest = stateRef.current as StateWithUpgrades;
    const newOwnedIds = purchaseUpgrade(latest.ownedUpgradeIds ?? ownedIds, upgradeId);
    const withNewUpgrade = {
      ...(latest as object),
      ownedUpgradeIds: newOwnedIds,
    };
    const applied = def.apply(withNewUpgrade, 1);

    stateRef.current = applied;
    setState(applied);
  }

  const componentProps: PluginComponentProps = {
    state,
    onUpgradePurchase: handleUpgradePurchase,
    onSelectUpgrade: handleSelectUpgrade,
    onReset: handleReset,
    isPopOut: true,
  };

  return (
    <div className="flex flex-col h-full bg-[var(--color-surface)] text-white overflow-hidden">
      {/* Custom title bar */}
      <div
        className="flex items-center justify-between px-3 py-2 bg-[var(--color-surface-raised)] border-b border-white/10 select-none"
      >
        <span
          onMouseDown={handleTitleDragStart}
          className="flex-1 text-sm font-medium text-white/80 truncate cursor-move"
        >
          {plugin.name}
        </span>
        <div className="flex items-center gap-1 shrink-0">
          <button
            onClick={toggleAlwaysOnTop}
            title={alwaysOnTop ? "Unpin from top" : "Pin always on top"}
            className={`w-6 h-6 rounded text-xs transition-colors ${
              alwaysOnTop
                ? "text-amber-400 bg-amber-400/20"
                : "text-white/40 hover:text-white/70"
            }`}
          >
            📌
          </button>
          <button
            onClick={handleClose}
            title="Close"
            className="w-6 h-6 rounded text-xs text-white/40 hover:text-red-400 hover:bg-red-400/10 transition-colors"
          >
            ✕
          </button>
        </div>
      </div>

      {/* Game content */}
      <div className="flex-1 overflow-auto">
        {loaded ? (
          <GameErrorBoundary resetKey={plugin.id}>
            <plugin.Component {...componentProps} />
          </GameErrorBoundary>
        ) : (
          <div className="flex items-center justify-center h-full text-white/30">
            Loading…
          </div>
        )}
      </div>

      {import.meta.env.DEV && loaded && (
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
