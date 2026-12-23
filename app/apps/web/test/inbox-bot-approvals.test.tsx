import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { BotCardItem } from "@/components/bots/bot-cards";
import { InboxBotApprovals } from "@/components/inbox/bot-approvals";
import {
  SIDEBAR_BOTS_QUERY_KEY,
  useBotApprovals,
  useConfirmCount,
} from "@/components/shell/sidebar/sidebar-bots";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const card = (id: string): BotCardItem => ({
  cardId: id,
  approvalId: id,
  kind: "approval",
  botId: "bot-1",
  botName: "Copy editor",
  runId: "run-1",
  descriptor: { tool: "publish_post", actionClass: "write_external", target: `post-${id}` },
  payloadSha256: "a".repeat(64),
  policyEpoch: 1,
  expiresAt: "2099-01-01T00:00:00.000Z",
  source: "bot_approval",
  actions: [
    { id: "approve", action: "approve", label: "Approve", variant: "primary" },
    { id: "deny", action: "deny", label: "Deny", variant: "danger" },
  ],
});

async function emptyInboxClient() {
  const client = createMockClient();
  const snapshot = await client.getSnapshot();
  return { ...client, getSnapshot: async () => ({ ...snapshot, inbox: [] }) };
}

it("says why a decision failed inside that card only, and sends it once", async () => {
  let release = () => {};
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  const fetchMock = vi.fn(async (_url: string) => {
    await held;
    return Response.json({ error: { message: "This request changed" } }, { status: 409 });
  });
  vi.stubGlobal("fetch", fetchMock);
  renderWithClient(<InboxBotApprovals cards={[card("one"), card("two")]} />);
  const [first, second] = screen.getAllByRole("article") as [HTMLElement, HTMLElement];
  const approve = within(first).getByRole("button", { name: "Approve" });
  fireEvent.click(approve);
  fireEvent.click(approve);
  release();
  expect((await within(first).findByRole("alert")).textContent).toBe("This request changed");
  expect(within(second).queryByRole("alert")).toBeNull();
  expect(fetchMock.mock.calls.map(([url]) => new URL(url, "http://desk.test").pathname)).toEqual([
    "/api/bots/bot-1/approvals/one/execute",
  ]);
});

function CountAndState() {
  const count = useConfirmCount(true);
  const { isError } = useBotApprovals(true);
  return (
    <output>
      {count} {isError ? "failed" : "ok"}
    </output>
  );
}

it("keeps the last known count when the approvals stop loading", async () => {
  let up = true;
  vi.stubGlobal(
    "fetch",
    vi.fn(async () =>
      up ? Response.json({ cards: [card("one"), card("two")] }) : new Response("", { status: 503 }),
    ),
  );
  const { queryClient } = renderWithClient(<CountAndState />, await emptyInboxClient());
  await waitFor(() => expect(screen.getByRole("status").textContent).toBe("2 ok"));
  up = false;
  await queryClient.invalidateQueries({ queryKey: SIDEBAR_BOTS_QUERY_KEY });
  await waitFor(() => expect(screen.getByRole("status").textContent).toBe("2 failed"));
});
