import { describe, expect, it } from "vitest";
import {
  type AmbientClockScheduler,
  type AmbientStatus,
  AmbientStatusController,
  DEFAULT_GLOBAL_ESTOP_ACCELERATOR,
  type EstopTriggerEvent,
  FOCUSED_ESTOP_ACCELERATOR,
  MAX_AMBIENT_STATUS_BYTES,
  type ShortcutRegistrar,
  serializeAmbientStatus,
} from "../src/main/ambient/ambient-controller";

class FakeClock implements AmbientClockScheduler {
  private currentMs = 10_000;
  private tasks: Array<{ id: number; atMs: number; fn: () => void; cancelled: boolean }> = [];
  private nextId = 1;

  nowMs(): number {
    return this.currentMs;
  }

  schedule(delayMs: number, fn: () => void) {
    const entry = { id: this.nextId++, atMs: this.currentMs + delayMs, fn, cancelled: false };
    this.tasks.push(entry);
    return {
      cancel: () => {
        entry.cancelled = true;
      },
    };
  }

  advanceBy(ms: number): void {
    const target = this.currentMs + ms;
    while (true) {
      const next = this.tasks
        .filter((t) => !t.cancelled && t.atMs <= target)
        .sort((a, b) => a.atMs - b.atMs)[0];
      if (!next) break;
      next.cancelled = true;
      this.currentMs = next.atMs;
      next.fn();
    }
    this.currentMs = target;
  }
}

class FakeShortcuts implements ShortcutRegistrar {
  readonly registered = new Map<string, () => void>();
  failNextAccelerator: string | null = null;

  register(accelerator: string, handler: () => void): boolean {
    if (this.failNextAccelerator === accelerator) {
      return false;
    }
    this.registered.set(accelerator, handler);
    return true;
  }

  unregister(accelerator: string): void {
    this.registered.delete(accelerator);
  }

  isRegistered(accelerator: string): boolean {
    return this.registered.has(accelerator);
  }

  trigger(accelerator: string): boolean {
    const fn = this.registered.get(accelerator);
    if (!fn) return false;
    fn();
    return true;
  }
}

describe("P4-7 AmbientStatusController (1 Hz coalesced Tray/Notch IPC & Estop Shortcuts)", () => {
  it("coalesces 1,000 rapid status updates at 1 Hz last-write-wins under 1 KiB without triggering card jumps", () => {
    const clock = new FakeClock();
    const shortcuts = new FakeShortcuts();
    const trayUpdates: Array<{ status: AmbientStatus; payload: string }> = [];
    const notchPayloads: string[] = [];
    const jumpedCards: string[] = [];

    const controller = new AmbientStatusController({
      clock,
      shortcuts,
      onTrayUpdate: (status, payload) => trayUpdates.push({ status, payload }),
      onNotchSocketWrite: (payload) => notchPayloads.push(payload),
      onJumpToCard: (cardId) => {
        jumpedCards.push(cardId);
      },
      onEstopTriggered: () => undefined,
    });

    for (let i = 0; i < 1000; i++) {
      controller.pushStatus({
        working: [
          {
            botId: `bot-${i % 5}`,
            name: `Bot ${"가나다라마바사아자차카타파하".repeat(3)}-${i}`,
            verb: "browsing",
          },
        ],
        pendingApprovals: i,
        openTakeovers: 1,
        needsYou: i + 1,
        estop: false,
      });
      if (i % 100 === 99) clock.advanceBy(100);
    }

    expect(jumpedCards).toEqual([]);
    expect(trayUpdates.length).toBeLessThanOrEqual(2);
    expect(notchPayloads.length).toBe(trayUpdates.length);

    clock.advanceBy(1000);
    expect(jumpedCards).toEqual([]);
    expect(trayUpdates.at(-1)?.status.pendingApprovals).toBe(999);
    expect(trayUpdates.at(-1)?.status.needsYou).toBe(1000);
    expect(controller.stats().pushCount).toBe(1000);
    expect(controller.stats().coalescedCount).toBeGreaterThan(990);

    for (const payload of notchPayloads) {
      expect(Buffer.byteLength(payload, "utf8")).toBeLessThanOrEqual(MAX_AMBIENT_STATUS_BYTES);
    }

    const oversized = serializeAmbientStatus({
      working: Array.from({ length: 5 }, (_, idx) => ({
        botId: `bot-${"x".repeat(55)}-${idx}`,
        name: "한글이름".repeat(20),
        verb: "thinking" as const,
      })),
      pendingApprovals: 99,
      openTakeovers: 9,
      needsYou: 108,
      estop: false,
    });
    expect(oversized.byteLength).toBeLessThanOrEqual(MAX_AMBIENT_STATUS_BYTES);

    controller.jumpToCard("card-urgent-1");
    expect(jumpedCards).toEqual(["card-urgent-1"]);
    controller.dispose();
  });

  it("registers CommandOrControl+. only when focused, surfaces global shortcut failure, and flushes estop immediately", () => {
    const clock = new FakeClock();
    const shortcuts = new FakeShortcuts();
    const trayUpdates: AmbientStatus[] = [];
    const estopEvents: EstopTriggerEvent[] = [];

    const controller = new AmbientStatusController({
      clock,
      shortcuts,
      onTrayUpdate: (status) => trayUpdates.push(status),
      onJumpToCard: () => undefined,
      onEstopTriggered: (event) => estopEvents.push(event),
    });

    expect(shortcuts.isRegistered(DEFAULT_GLOBAL_ESTOP_ACCELERATOR)).toBe(true);
    expect(shortcuts.isRegistered(FOCUSED_ESTOP_ACCELERATOR)).toBe(false);

    controller.setDeskOrNotchFocused(true);
    expect(shortcuts.isRegistered(FOCUSED_ESTOP_ACCELERATOR)).toBe(true);
    expect(shortcuts.trigger(FOCUSED_ESTOP_ACCELERATOR)).toBe(true);
    expect(estopEvents.at(-1)?.source).toBe("focused_shortcut");

    controller.setDeskOrNotchFocused(false);
    expect(shortcuts.isRegistered(FOCUSED_ESTOP_ACCELERATOR)).toBe(false);
    expect(shortcuts.isRegistered(DEFAULT_GLOBAL_ESTOP_ACCELERATOR)).toBe(true);

    controller.pushStatus({
      working: [{ botId: "b1", name: "Ops", verb: "thinking" }],
      pendingApprovals: 1,
      openTakeovers: 0,
      needsYou: 1,
      estop: false,
    });
    const beforeEstopFlushes = trayUpdates.length;
    expect(shortcuts.trigger(DEFAULT_GLOBAL_ESTOP_ACCELERATOR)).toBe(true);
    expect(estopEvents.at(-1)?.source).toBe("global_shortcut");
    expect(trayUpdates.length).toBe(beforeEstopFlushes + 1);
    expect(trayUpdates.at(-1)?.estop).toBe(true);

    controller.dispose();
    expect(shortcuts.isRegistered(DEFAULT_GLOBAL_ESTOP_ACCELERATOR)).toBe(false);
    expect(shortcuts.isRegistered(FOCUSED_ESTOP_ACCELERATOR)).toBe(false);

    const occupiedShortcuts = new FakeShortcuts();
    occupiedShortcuts.failNextAccelerator = DEFAULT_GLOBAL_ESTOP_ACCELERATOR;
    const failedAccelerators: string[] = [];
    const failedController = new AmbientStatusController({
      clock,
      shortcuts: occupiedShortcuts,
      onTrayUpdate: () => undefined,
      onJumpToCard: () => undefined,
      onEstopTriggered: () => undefined,
      onShortcutRegistrationFailed: (acc) => failedAccelerators.push(acc),
    });
    expect(failedAccelerators).toEqual([DEFAULT_GLOBAL_ESTOP_ACCELERATOR]);
    expect(failedController.stats().globalShortcutActive).toBe(false);
    expect(failedController.stats().shortcutRegistrationWarning).toContain(
      DEFAULT_GLOBAL_ESTOP_ACCELERATOR,
    );

    occupiedShortcuts.failNextAccelerator = FOCUSED_ESTOP_ACCELERATOR;
    failedController.setDeskOrNotchFocused(true);
    expect(failedAccelerators).toEqual([
      DEFAULT_GLOBAL_ESTOP_ACCELERATOR,
      FOCUSED_ESTOP_ACCELERATOR,
    ]);
    expect(failedController.stats().focusedShortcutActive).toBe(false);
    expect(failedController.stats().shortcutRegistrationWarning).toContain(
      FOCUSED_ESTOP_ACCELERATOR,
    );
    failedController.dispose();
  });
});
