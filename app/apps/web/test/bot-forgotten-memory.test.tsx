import type { Snapshot } from "@codeden/contracts";
import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotForgottenMemory } from "@/components/bots/bot-forgotten-memory";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });

const note = (noteId: string, extra: object = {}) => ({
  botId: "bot-1",
  noteId,
  backupRev: 1,
  tombstoneRev: 2,
  forgottenAt: Date.UTC(2026, 11, 18, 12),
  status: "active",
  provenance: "owner",
  titlePreview: `Title ${noteId}`,
  bodyPreview: `Body ${noteId}`,
  bodySha256: "0",
  ...extra,
});

interface Setup {
  readonly backups?: Record<string, object[] | string>;
  readonly refusal?: string;
  readonly deviceRefusal?: string;
  readonly available?: boolean;
  readonly locked?: boolean;
}

async function openSection({
  backups = {},
  refusal,
  deviceRefusal,
  available = true,
  locked = false,
}: Setup) {
  const restored: unknown[] = [];
  const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    if (url.endsWith("/api/bots/backups")) {
      if (deviceRefusal) {
        return json(
          {
            error: {
              code: deviceRefusal,
              message: "This endpoint is not permitted for this mobile session.",
            },
          },
          403,
        );
      }
      return json({ backups: Object.keys(backups).map((fileName) => ({ fileName, ok: true })) });
    }
    const body = JSON.parse(String(init?.body)) as { fileName: string; items?: unknown };
    if (url.endsWith("/unforget")) {
      if (refusal) return json({ error: { code: refusal, message: "raw server text" } }, 409);
      restored.push(body);
      return json({ restored: [{ noteId: "done" }], keptForgotten: 0 });
    }
    const items = backups[body.fileName];
    return typeof items === "string"
      ? json({ error: { code: items, message: "raw server text" } }, 409)
      : json({ items, defaultAction: "keep_forgotten" });
  });
  const base = createMockClient();
  const snapshot = await base.getSnapshot();
  const next: Snapshot = {
    ...snapshot,
    capabilities: {
      schema: 1,
      items: {
        "bots.memory_restore_review": available
          ? { state: "available" }
          : { state: "unavailable", reason: "disabled" },
      },
    } as unknown as Snapshot["capabilities"],
  };
  const onRestored = vi.fn();
  const { queryClient } = renderWithClient(
    <BotForgottenMemory botId="bot-1" noteCount={0} locked={locked} onRestored={onRestored} />,
    { ...base, getSnapshot: async () => next } as typeof base,
  );
  if (!available) return { restored, onRestored, fetchSpy, queryClient };
  const section = (await screen.findByTestId("bot-forgotten-memory")) as HTMLDetailsElement;
  section.open = true;
  fireEvent(section, new Event("toggle"));
  return { restored, onRestored, fetchSpy, queryClient };
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("forgotten memory kept in backups", () => {
  it("shows this bot's notes once, from the newest backup that holds them", async () => {
    const { restored, onRestored } = await openSection({
      backups: {
        "backup-new.db": [note("a", { bodyPreview: "Newer words" }), note("x", { botId: "bot-2" })],
        "backup-old.db": [note("a", { bodyPreview: "Older words" }), note("b")],
      },
    });
    expect(await screen.findByText("Newer words")).toBeTruthy();
    expect(screen.queryByText("Older words")).toBeNull();
    expect(screen.queryByText("Title x")).toBeNull();
    expect(screen.getAllByText("Forgotten on December 18.")).toHaveLength(2);

    fireEvent.click(screen.getByRole("button", { name: "Restore Title b" }));
    await waitFor(() => expect(onRestored).toHaveBeenCalledTimes(1));
    expect(restored).toEqual([
      { fileName: "backup-old.db", items: [{ botId: "bot-1", noteId: "b" }] },
    ]);
  });

  it("leaves out a backup it cannot read and says so", async () => {
    await openSection({
      backups: { "backup-bad.db": "backup_memory_unreadable", "backup-ok.db": [note("a")] },
    });
    expect(await screen.findByText("Title a")).toBeTruthy();
    expect(screen.getByRole("status").textContent).toContain("1 backups could not be read");
  });

  it("does not say there is nothing to restore when no backup could be read", async () => {
    await openSection({ backups: { "backup-bad.db": "backup_memory_unreadable" } });
    expect(await screen.findByText(/1 backups could not be read/)).toBeTruthy();
    expect(screen.queryByText("Backups hold no forgotten memory to restore.")).toBeNull();
  });

  it("explains why the list is missing instead of showing an empty one", async () => {
    await openSection({ backups: { "backup-ok.db": "local_confirmation_required" } });
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("opened directly on the computer");
    expect(alert.textContent).not.toContain("raw server text");
  });

  it.each(["forbidden", "readonly_forbidden"])(
    "tells a connected device where to look when the server answers %s",
    async (deviceRefusal) => {
      await openSection({ deviceRefusal });
      const alert = await screen.findByRole("alert");
      expect(alert.textContent).toContain("opened directly on the computer");
      expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
    },
  );

  it("reads the backups again when a note that is not in use is forgotten", async () => {
    const backups: Record<string, object[]> = { "backup-ok.db": [] };
    const { queryClient } = await openSection({ backups });
    await screen.findByText("Backups hold no forgotten memory to restore.");
    backups["backup-ok.db"] = [note("late", { status: "expired" })];
    await queryClient.invalidateQueries({ queryKey: ["bot-memory", "bot-1"] });
    expect(await screen.findByText("Title late")).toBeTruthy();
  });

  it("explains a refused restore", async () => {
    const { onRestored } = await openSection({
      backups: { "backup-ok.db": [note("a", { status: "pending" })] },
      refusal: "active_limit_exceeded",
    });
    expect(await screen.findByText(/still needs approval/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Restore Title a" }));
    expect((await screen.findByRole("alert")).textContent).toContain("memory is full");
    expect(onRestored).not.toHaveBeenCalled();
  });

  it("tells no backup apart from nothing to restore", async () => {
    await openSection({});
    expect(await screen.findByText("There are no backups yet.")).toBeTruthy();
    cleanup();
    await openSection({ backups: { "backup-ok.db": [] } });
    expect(await screen.findByText("Backups hold no forgotten memory to restore.")).toBeTruthy();
  });

  it("stays hidden and asks the server nothing while the feature is off", async () => {
    const { fetchSpy } = await openSection({ available: false });
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(screen.queryByTestId("bot-forgotten-memory")).toBeNull();
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("does not restore while changes are locked", async () => {
    await openSection({ backups: { "backup-ok.db": [note("a")] }, locked: true });
    const button = await screen.findByRole("button", { name: "Restore Title a" });
    expect((button as HTMLButtonElement).disabled).toBe(true);
  });
});
