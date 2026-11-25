import { type AmbientStatus, AmbientStatusSchema } from "@codeden/contracts/bots";
import type { z } from "zod";

export { type AmbientStatus, AmbientStatusSchema };

export const MAX_AMBIENT_STATUS_BYTES = 1024;
export const DEFAULT_AMBIENT_COALESCE_MS = 1000;
export const FOCUSED_ESTOP_ACCELERATOR = "CommandOrControl+.";
export const DEFAULT_GLOBAL_ESTOP_ACCELERATOR = "Control+Alt+Command+.";

export const AMBIENT_IPC_CHANNELS = {
  statusPush: "codeden:ambient-status-push",
  statusGet: "codeden:ambient-status-get",
  statusUpdated: "codeden:ambient-status-updated",
  estopTrigger: "codeden:ambient-estop-trigger",
  jumpToCard: "codeden:ambient-jump-to-card",
  statsGet: "codeden:ambient-stats-get",
} as const;

export const AmbientWorkingBotSchema = AmbientStatusSchema.shape.working.element;
export const AmbientWorkingVerbSchema = AmbientWorkingBotSchema.shape.verb;

export type AmbientWorkingVerb = z.infer<typeof AmbientWorkingVerbSchema>;

export interface AmbientTimerHandle {
  cancel: () => void;
}

export interface AmbientClockScheduler {
  nowMs: () => number;
  schedule: (delayMs: number, fn: () => void) => AmbientTimerHandle;
}

export interface ShortcutRegistrar {
  register: (accelerator: string, handler: () => void) => boolean;
  unregister: (accelerator: string) => void;
  isRegistered?: (accelerator: string) => boolean;
}

export interface EstopTriggerEvent {
  source: "tray_menu" | "focused_shortcut" | "global_shortcut" | "api";
  triggeredAtMs: number;
}

export interface AmbientControllerOptions {
  clock?: AmbientClockScheduler;
  coalesceIntervalMs?: number;
  globalEstopAccelerator?: string;
  shortcuts?: ShortcutRegistrar;
  onTrayUpdate: (status: AmbientStatus, payloadUtf8: string) => void;
  onNotchSocketWrite?: (payloadUtf8: string) => void;
  onJumpToCard: (cardId: string) => void;
  onEstopTriggered: (event: EstopTriggerEvent) => void;
  onShortcutRegistrationFailed?: (accelerator: string) => void;
}

export interface AmbientControllerStats {
  pushCount: number;
  flushedCount: number;
  coalescedCount: number;
  jumpCount: number;
  estopCount: number;
  focused: boolean;
  focusedShortcutActive: boolean;
  globalShortcutActive: boolean;
  shortcutRegistrationWarning: string | null;
  disposed: boolean;
}

function defaultClockScheduler(): AmbientClockScheduler {
  return {
    nowMs: () => Date.now(),
    schedule: (delayMs, fn) => {
      const id = setTimeout(fn, delayMs);
      if (
        typeof id === "object" &&
        id !== null &&
        "unref" in id &&
        typeof id.unref === "function"
      ) {
        id.unref();
      }
      return { cancel: () => clearTimeout(id) };
    },
  };
}

function truncateUtf8(text: string, maxChars: number): string {
  const chars = Array.from(text);
  return chars.length <= maxChars ? text : chars.slice(0, maxChars).join("");
}

export function serializeAmbientStatus(rawStatus: AmbientStatus): {
  status: AmbientStatus;
  json: string;
  byteLength: number;
} {
  const validated = AmbientStatusSchema.parse(rawStatus);
  let candidate: AmbientStatus = {
    working: validated.working.slice(0, 5).map((item) => ({
      botId: item.botId,
      name: item.name,
      verb: item.verb,
    })),
    pendingApprovals: validated.pendingApprovals,
    openTakeovers: validated.openTakeovers,
    needsYou: validated.needsYou,
    estop: validated.estop,
  };
  let json = JSON.stringify(candidate);
  let byteLength = Buffer.byteLength(json, "utf8");
  if (byteLength > MAX_AMBIENT_STATUS_BYTES) {
    candidate = {
      ...candidate,
      working: candidate.working.map((item) => ({
        botId: truncateUtf8(item.botId, 24),
        name: truncateUtf8(item.name, 20),
        verb: item.verb,
      })),
    };
    json = JSON.stringify(candidate);
    byteLength = Buffer.byteLength(json, "utf8");
  }
  while (byteLength > MAX_AMBIENT_STATUS_BYTES && candidate.working.length > 0) {
    candidate = { ...candidate, working: candidate.working.slice(0, -1) };
    json = JSON.stringify(candidate);
    byteLength = Buffer.byteLength(json, "utf8");
  }
  if (byteLength > MAX_AMBIENT_STATUS_BYTES) {
    throw new RangeError(
      `AmbientStatus payload (${byteLength} bytes) exceeds ${MAX_AMBIENT_STATUS_BYTES} byte cap`,
    );
  }
  return { status: candidate, json, byteLength };
}

export class AmbientStatusController {
  private readonly clock: AmbientClockScheduler;
  private readonly coalesceIntervalMs: number;
  private readonly globalAccelerator: string;
  private readonly shortcuts?: ShortcutRegistrar;
  private readonly onTrayUpdate: (status: AmbientStatus, payloadUtf8: string) => void;
  private readonly onNotchSocketWrite?: (payloadUtf8: string) => void;
  private readonly onJumpToCard: (cardId: string) => void;
  private readonly onEstopTriggered: (event: EstopTriggerEvent) => void;
  private readonly onShortcutRegistrationFailed?: (accelerator: string) => void;

  private lastFlushedAtMs: number | null = null;
  private latestStatus: AmbientStatus | null = null;
  private pendingStatus: AmbientStatus | null = null;
  private pendingTimer: AmbientTimerHandle | null = null;
  private focused = false;
  private focusedShortcutActive = false;
  private globalShortcutActive = false;
  private shortcutRegistrationWarning: string | null = null;
  private disposed = false;

  private pushCount = 0;
  private flushedCount = 0;
  private coalescedCount = 0;
  private jumpCount = 0;
  private estopCount = 0;

  constructor(options: AmbientControllerOptions) {
    this.clock = options.clock ?? defaultClockScheduler();
    this.coalesceIntervalMs = options.coalesceIntervalMs ?? DEFAULT_AMBIENT_COALESCE_MS;
    if (!Number.isSafeInteger(this.coalesceIntervalMs) || this.coalesceIntervalMs < 1) {
      throw new RangeError("coalesceIntervalMs must be a positive safe integer");
    }
    this.globalAccelerator = options.globalEstopAccelerator ?? DEFAULT_GLOBAL_ESTOP_ACCELERATOR;
    this.shortcuts = options.shortcuts;
    this.onTrayUpdate = options.onTrayUpdate;
    this.onNotchSocketWrite = options.onNotchSocketWrite;
    this.onJumpToCard = options.onJumpToCard;
    this.onEstopTriggered = options.onEstopTriggered;
    this.onShortcutRegistrationFailed = options.onShortcutRegistrationFailed;

    if (this.shortcuts) {
      this.globalShortcutActive = this.shortcuts.register(this.globalAccelerator, () => {
        this.triggerEstop("global_shortcut");
      });
      if (!this.globalShortcutActive) {
        this.shortcutRegistrationWarning = `Failed to register global estop shortcut: ${this.globalAccelerator}`;
        this.onShortcutRegistrationFailed?.(this.globalAccelerator);
      }
    }
  }

  pushStatus(status: AmbientStatus): void {
    if (this.disposed) return;
    const validated = AmbientStatusSchema.parse(status);
    this.pushCount += 1;
    const effectivePrevEstop = this.pendingStatus
      ? this.pendingStatus.estop
      : this.latestStatus?.estop;
    const estopEscalated = validated.estop && effectivePrevEstop !== true;
    const now = this.clock.nowMs();

    if (
      estopEscalated ||
      this.lastFlushedAtMs === null ||
      now - this.lastFlushedAtMs >= this.coalesceIntervalMs
    ) {
      if (this.pendingTimer) {
        this.pendingTimer.cancel();
        this.pendingTimer = null;
      }
      this.pendingStatus = null;
      this.flushNow(validated, now);
      return;
    }

    if (this.pendingStatus !== null) {
      this.coalescedCount += 1;
    }
    this.pendingStatus = validated;
    if (!this.pendingTimer) {
      const remainingMs = Math.max(1, this.coalesceIntervalMs - (now - this.lastFlushedAtMs));
      this.pendingTimer = this.clock.schedule(remainingMs, () => {
        this.pendingTimer = null;
        if (this.disposed || !this.pendingStatus) return;
        const next = this.pendingStatus;
        this.pendingStatus = null;
        this.flushNow(next, this.clock.nowMs());
      });
    }
  }

  setDeskOrNotchFocused(isFocused: boolean): void {
    if (this.disposed) return;
    this.focused = isFocused;
    if (!this.shortcuts) return;
    if (isFocused && !this.focusedShortcutActive) {
      this.focusedShortcutActive = this.shortcuts.register(FOCUSED_ESTOP_ACCELERATOR, () => {
        this.triggerEstop("focused_shortcut");
      });
      if (!this.focusedShortcutActive) {
        this.shortcutRegistrationWarning = `Failed to register focused estop shortcut: ${FOCUSED_ESTOP_ACCELERATOR}`;
        this.onShortcutRegistrationFailed?.(FOCUSED_ESTOP_ACCELERATOR);
      }
    } else if (!isFocused && this.focusedShortcutActive) {
      this.shortcuts.unregister(FOCUSED_ESTOP_ACCELERATOR);
      this.focusedShortcutActive = false;
    }
  }

  triggerEstop(source: EstopTriggerEvent["source"]): void {
    if (this.disposed) return;
    const now = this.clock.nowMs();
    this.estopCount += 1;
    this.onEstopTriggered({ source, triggeredAtMs: now });
    const current = this.pendingStatus ??
      this.latestStatus ?? {
        working: [],
        pendingApprovals: 0,
        openTakeovers: 0,
        needsYou: 0,
        estop: true,
      };
    const validated = AmbientStatusSchema.parse({ ...current, estop: true });
    this.pushCount += 1;
    if (this.pendingTimer) {
      this.pendingTimer.cancel();
      this.pendingTimer = null;
    }
    this.pendingStatus = null;
    this.flushNow(validated, now);
  }

  jumpToCard(cardId: string): void {
    if (this.disposed) return;
    if (!/^[a-zA-Z0-9._-]{1,96}$/.test(cardId)) {
      throw new RangeError("Invalid cardId");
    }
    this.jumpCount += 1;
    this.onJumpToCard(cardId);
  }

  getLatestStatus(): AmbientStatus | null {
    return this.latestStatus ? structuredClone(this.latestStatus) : null;
  }

  stats(): AmbientControllerStats {
    return {
      pushCount: this.pushCount,
      flushedCount: this.flushedCount,
      coalescedCount: this.coalescedCount,
      jumpCount: this.jumpCount,
      estopCount: this.estopCount,
      focused: this.focused,
      focusedShortcutActive: this.focusedShortcutActive,
      globalShortcutActive: this.globalShortcutActive,
      shortcutRegistrationWarning: this.shortcutRegistrationWarning,
      disposed: this.disposed,
    };
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    if (this.pendingTimer) {
      this.pendingTimer.cancel();
      this.pendingTimer = null;
    }
    this.pendingStatus = null;
    if (this.shortcuts) {
      if (this.focusedShortcutActive) {
        this.shortcuts.unregister(FOCUSED_ESTOP_ACCELERATOR);
        this.focusedShortcutActive = false;
      }
      if (this.globalShortcutActive) {
        this.shortcuts.unregister(this.globalAccelerator);
        this.globalShortcutActive = false;
      }
    }
  }

  private flushNow(status: AmbientStatus, nowMs: number): void {
    const { status: bounded, json } = serializeAmbientStatus(status);
    this.latestStatus = bounded;
    this.lastFlushedAtMs = nowMs;
    this.flushedCount += 1;
    this.onTrayUpdate(bounded, json);
    this.onNotchSocketWrite?.(json);
  }
}

export function createElectronShortcutRegistrar(
  registrar: ShortcutRegistrar | undefined,
): ShortcutRegistrar | undefined {
  if (!registrar || typeof registrar.register !== "function") return undefined;
  return {
    register: (accelerator, handler) => {
      try {
        return Boolean(registrar.register(accelerator, handler));
      } catch {
        return false;
      }
    },
    unregister: (accelerator) => {
      try {
        registrar.unregister(accelerator);
      } catch {
        return;
      }
    },
    isRegistered: registrar.isRegistered
      ? (accelerator) => {
          try {
            return Boolean(registrar.isRegistered?.(accelerator));
          } catch {
            return false;
          }
        }
      : undefined,
  };
}

export interface AmbientEstopDispatchOptions {
  getServer: () => { url: string; token: string } | null;
  fetchImpl?: typeof fetch;
  log: (message: string) => void;
}

export function createAmbientEstopDispatcher(
  options: AmbientEstopDispatchOptions,
): (event: EstopTriggerEvent) => Promise<boolean> {
  const fetchFn = options.fetchImpl ?? fetch;
  return async (event) => {
    const server = options.getServer();
    if (!server) {
      options.log(`ambient: estop (${event.source}) recorded locally; server not connected`);
      return false;
    }
    try {
      const response = await fetchFn(`${server.url}/api/bots/estop`, {
        method: "POST",
        headers: {
          authorization: `Bearer ${server.token}`,
          "content-type": "application/json",
        },
        body: JSON.stringify({
          active: true,
          reason: `desktop:${event.source}`,
        }),
        signal: AbortSignal.timeout(5_000),
      });
      if (!response.ok) {
        options.log(`ambient: estop (${event.source}) server returned HTTP ${response.status}`);
        return false;
      }
      return true;
    } catch (error) {
      options.log(
        `ambient: estop (${event.source}) dispatch failed: ${error instanceof Error ? error.message : String(error)}`,
      );
      return false;
    }
  };
}
