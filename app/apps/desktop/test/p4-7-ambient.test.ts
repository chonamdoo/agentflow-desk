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

  register(accelerator: string, handler: () => void): boolean {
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
  it("coalesces 1,000 rapid status updates at 1 Hz under 1 KiB with 0 renderer windows spawned", () => {
    const clock = new FakeClock();
    const shortcuts = new FakeShortcuts();
    const trayUpdates: Array<{ status: AmbientStatus; payload: string }> = [];
    const notchPayloads: string[] = [];
    const jumpedCards: string[] = [];
    let spawnedRenderers = 0;

    const controller = new AmbientStatusController({
      clock,
      shortcuts,
      onTrayUpdate: (status, payload) => trayUpdates.push({ status, payload }),
      onNotchSocketWrite: (payload) => notchPayloads.push(payload),
      onJumpToCard: (cardId) => {
        spawnedRenderers += 1;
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
        pendingApprovals: i % 4,
        openTakeovers: 1,
        needsYou: (i % 4) + 1,
        estop: false,
      });
      if (i % 100 === 99) clock.advanceBy(100);
    }

    expect(spawnedRenderers).toBe(0);
    expect(controller.stats().rendererWindowsSpawnedByStatus).toBe(0);
    expect(trayUpdates.length).toBeLessThanOrEqual(2);
    expect(notchPayloads.length).toBe(trayUpdates.length);

    clock.advanceBy(1000);
    expect(spawnedRenderers).toBe(0);
    expect(trayUpdates.length).toBeGreaterThanOrEqual(2);
    expect(trayUpdates.length).toBeLessThanOrEqual(3);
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
    expect(spawnedRenderers).toBe(1);
    expect(jumpedCards).toEqual(["card-urgent-1"]);
    controller.dispose();
  });

  it("registers CommandOrControl+. only when focused, keeps global estop active when unfocused, flushes estop immediately, and proves guard-off failure", () => {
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
    expect(trayUpdates).toHaveLength(1);

    expect(shortcuts.trigger(DEFAULT_GLOBAL_ESTOP_ACCELERATOR)).toBe(true);
    expect(estopEvents).toHaveLength(1);
    expect(estopEvents[0]?.source).toBe("global_shortcut");
    expect(trayUpdates).toHaveLength(2);
    expect(trayUpdates[1]?.estop).toBe(true);

    controller.dispose();
    expect(shortcuts.isRegistered(DEFAULT_GLOBAL_ESTOP_ACCELERATOR)).toBe(false);
    expect(shortcuts.isRegistered(FOCUSED_ESTOP_ACCELERATOR)).toBe(false);

    const leakyShortcuts = new FakeShortcuts();
    const guardOff = new AmbientStatusController({
      clock,
      shortcuts: leakyShortcuts,
      onTrayUpdate: () => undefined,
      onJumpToCard: () => undefined,
      onEstopTriggered: () => undefined,
      unsafeDisableFocusShortcutGuard: true,
    });
    expect(leakyShortcuts.isRegistered(FOCUSED_ESTOP_ACCELERATOR)).toBe(true);
    guardOff.dispose();
  });
});
