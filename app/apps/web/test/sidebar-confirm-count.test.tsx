import type {
  ConflictRecord,
  InboxItem,
  InboxItemKind,
  SessionToolApprovalRecord,
} from "@codeden/contracts";
import { cleanup, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { useConfirmCount } from "@/components/shell/sidebar/sidebar-bots";
import { createMockClient } from "@/lib/api/mock";
import { invalidatePendingToolApprovals } from "@/lib/tool-approvals";
import { InboxPage } from "@/routes/inbox";
import { renderWithClient } from "./utils";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

function Count({ live }: { live: boolean }) {
  return <output>{useConfirmCount(live)}</output>;
}

async function clientWith(
  rows: [InboxItemKind, InboxItem["status"]][],
  conflicts: readonly ConflictRecord[] = [],
) {
  const client = createMockClient();
  const snapshot = await client.getSnapshot();
  const template = snapshot.inbox[0] as InboxItem;
  const inbox = rows.map(([kind, status], i) => ({ ...template, id: `row-${i}`, kind, status }));
  return {
    ...client,
    getSnapshot: async () => ({ ...snapshot, inbox }),
    listConflicts: async () => [...conflicts],
  };
}

const toolApproval: SessionToolApprovalRecord = {
  approvalId: "ask-1",
  sessionId: "session-never-seen",
  turnId: "turn-1",
  provider: "never-seen",
  requestId: "request-1",
  toolName: "publish_post",
  toolInput: { command: "publish" },
  riskLevel: "high",
  mobileApprovable: false,
  actionHash: "a".repeat(64),
  status: "pending",
  createdAt: "2026-01-01T00:00:00.000Z",
  expiresAt: "2099-01-01T00:00:00.000Z",
};

function serve(approvals: () => readonly SessionToolApprovalRecord[], cards = 0) {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string) => {
      if (url.includes("/api/tool-approvals")) return Response.json({ approvals: approvals() });
      if (url.endsWith("/api/bots/approvals")) {
        return Response.json({ cards: Array.from({ length: cards }, () => ({})) });
      }
      return Response.json({});
    }),
  );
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

it("counts a tool approval from a provider it has never seen, and drops it once decided", async () => {
  let pending = [toolApproval];
  serve(() => pending);
  const client = await clientWith([["message", "open"]]);
  const { queryClient } = renderWithClient(<Count live={false} />, client);
  await waitFor(() => expect(screen.getByRole("status").textContent).toBe("1"));
  pending = [];
  invalidatePendingToolApprovals(queryClient);
  await waitFor(() => expect(screen.getByRole("status").textContent).toBe("0"));
});

it("counts a tool approval once when the inbox already lists the same request", async () => {
  serve(() => [toolApproval]);
  const client = await clientWith([["approval", "open"]]);
  const snapshot = await client.getSnapshot();
  const inbox = snapshot.inbox.map((item) => ({
    ...item,
    sessionId: toolApproval.sessionId,
    requestId: toolApproval.requestId,
  }));
  const { queryClient } = renderWithClient(<Count live={false} />, {
    ...client,
    getSnapshot: async () => ({ ...snapshot, inbox }),
  });
  await waitFor(() => expect(queryClient.isFetching()).toBe(0));
  expect(screen.getByRole("status").textContent).toBe("1");
});

it("counts a conflict once, with or without its own inbox row", async () => {
  serve(() => []);
  const conflicts = [{ id: "row-0" }, { id: "alone" }] as ConflictRecord[];
  const client = await clientWith([["conflict", "open"]], conflicts);
  renderWithClient(<Count live={false} />, client);
  await waitFor(() => expect(screen.getByRole("status").textContent).toBe("2"));
});

it("shows the same number at the top of the list, without messages or automation results", async () => {
  serve(() => [toolApproval]);
  const client = await clientWith([
    ["question", "open"],
    ["message", "open"],
    ["automation_result", "open"],
  ]);
  renderWithClient(
    <>
      <Count live={false} />
      <InboxPage />
    </>,
    client,
    { withRouter: true },
  );
  expect(await screen.findByText("2 waiting on you")).toBeTruthy();
  expect(screen.getByRole("status").textContent).toBe("2");
});
