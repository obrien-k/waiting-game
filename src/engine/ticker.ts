export type TickFn = (deltaMs: number) => void;
export type WakeFn = (elapsedMs: number) => void | Promise<void>;

export const MAX_DELTA_MS = 5000;
const TICK_INTERVAL_MS = 250;

export class GameTicker {
  private intervalId: ReturnType<typeof setInterval> | null = null;
  private lastTimestamp: number | null = null;
  private waking = false;

  constructor(
    private readonly onTick: TickFn,
    private readonly onWake?: WakeFn
  ) {}

  start() {
    if (this.intervalId !== null) return;
    this.lastTimestamp = Date.now();
    this.waking = false;

    this.intervalId = setInterval(() => {
      if (this.waking) return;
      const now = Date.now();
      const elapsed = now - (this.lastTimestamp ?? now);

      if (elapsed > MAX_DELTA_MS && this.onWake) {
        this.lastTimestamp = now;
        this.waking = true;
        Promise.resolve(this.onWake(elapsed))
          .catch((err) => {
            console.error("GameTicker wake handler failed:", err);
          })
          .finally(() => {
            this.lastTimestamp = Date.now();
            this.waking = false;
          });
        return;
      }

      const delta = Math.min(elapsed, MAX_DELTA_MS);
      this.lastTimestamp = now;
      this.onTick(delta);
    }, TICK_INTERVAL_MS);
  }

  stop() {
    if (this.intervalId !== null) {
      clearInterval(this.intervalId);
      this.intervalId = null;
      this.lastTimestamp = null;
      this.waking = false;
    }
  }

  get isRunning() {
    return this.intervalId !== null;
  }
}
