import type { InboxItem, InboxItemKind } from "@codeden/contracts";
import { cleanup, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { useConfirmCount } from "@/components/shell/sidebar/sidebar-bots";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

function Count({ live }: { live: boolean }) {
  return <output>{useConfirmCount(live)}</output>;
}

async function clientWith(rows: [InboxItemKind, InboxItem["status"]][]) {
  const client = createMockClient();
  const snapshot = await client.getSnapshot();
  const template = snapshot.inbox[0] as InboxItem;
  const inbox = rows.map(([kind, status], i) => ({ ...template, id: `row-${i}`, kind, status }));
  return { ...client, getSnapshot: async () => ({ ...snapshot, inbox }) };
}

it("counts open asks and bot approvals, and leaves out messages and automation results", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string) =>
      Response.json(url.endsWith("/api/bots/approvals") ? { cards: [{}, {}] } : {}),
    ),
  );
  const client = await clientWith([
    ["approval", "open"],
    ["question", "open"],
    ["question", "resolved"],
    ["message", "open"],
    ["automation_result", "open"],
  ]);
  renderWithClient(<Count live />, client);
  await waitFor(() => expect(screen.getByRole("status").textContent).toBe("4"));
});

it("counts only the inbox when bots are off", async () => {
  const client = await clientWith([
    ["approval", "open"],
    ["message", "open"],
  ]);
  renderWithClient(<Count live={false} />, client);
  await waitFor(() => expect(screen.getByRole("status").textContent).toBe("1"));
});
