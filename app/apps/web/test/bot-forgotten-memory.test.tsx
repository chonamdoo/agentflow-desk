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

  it("does not restore while changes are locked", async () => {
    await openSection({ backups: { "backup-ok.db": [note("a")] }, locked: true });
    const button = await screen.findByRole("button", { name: "Restore Title a" });
    expect((button as HTMLButtonElement).disabled).toBe(true);
  });
});
