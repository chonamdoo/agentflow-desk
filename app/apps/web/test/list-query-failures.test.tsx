import {
  type SessionToolApprovalRecord,
  SessionToolApprovalRecordSchema,
  type Snapshot,
} from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SessionToolApprovalsList } from "@/components/thread/session-tool-approvals";
import { createMockClient } from "@/lib/api/mock";
import { pendingToolApprovalsKey, sessionToolApprovalsKey } from "@/lib/tool-approvals";
import { InboxPage } from "@/routes/inbox";
import { renderWithClient } from "./utils";

const PENDING_PATH = "/api/tool-approvals?status=pending";
const SESSION_PATH = "/api/sessions/s-deps/tool-approvals";
const CAUGHT_UP = "You're all caught up";

const approval: SessionToolApprovalRecord = SessionToolApprovalRecordSchema.parse({
  approvalId: "tapp-1",
  sessionId: "s-deps",
  turnId: "turn-1",
  provider: "claude",
  requestId: "req-list-1",
  toolName: "Bash",
  toolInput: { command: "git status --short" },
  riskLevel: "high",
  mobileApprovable: false,
  actionHash: "c".repeat(64),
  status: "pending",
  decision: null,
  decisionReason: null,
  decidedBy: null,
  createdAt: "2026-12-14T10:00:00Z",
  expiresAt: "2026-12-14T10:02:00Z",
  decidedAt: null,
  consumedAt: null,
});

const listed = (approvals: SessionToolApprovalRecord[]) =>
  new Response(JSON.stringify({ approvals }), {
    status: 200,
    headers: { "content-type": "application/json" },
  });

const refused = () =>
  new Response(JSON.stringify({ error: { code: "offline", message: "Approval store offline" } }), {
    status: 503,
    headers: { "content-type": "application/json" },
  });

function stubApprovals(path: string, reply: () => Response | Promise<Response>) {
  const handler = vi.fn(reply);
  vi.stubGlobal("fetch", async (input: RequestInfo | URL) =>
    String(input) === path ? handler() : listed([]),
  );
  return handler;
}

async function emptyInboxClient() {
  const client = createMockClient();
  const snapshot: Snapshot = { ...(await client.getSnapshot()), inbox: [] };
  vi.spyOn(client, "getSnapshot").mockResolvedValue(snapshot);
  const conflicts = vi.spyOn(client, "listConflicts").mockResolvedValue([]);
  return { client, conflicts };
}

const approvalEntry = () =>
  document.getElementById(`inbox-item-tool-approval:${approval.approvalId}`);

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("pending tool approvals in the inbox (#1042 D4)", () => {
  it("alerts instead of claiming nothing waits, and retries only the failed query once", async () => {
    const { client, conflicts } = await emptyInboxClient();
    const fetchPending = stubApprovals(PENDING_PATH, refused);
    renderWithClient(<InboxPage />, client, { withRouter: true });

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Couldn't load approval requests");
    expect(alert.textContent).not.toContain("Approval store offline");
    expect(await screen.findByText("Waiting count unavailable")).toBeTruthy();
    expect(screen.queryByText(CAUGHT_UP)).toBeNull();
    expect(screen.queryByText("0 waiting on you")).toBeNull();

    let release: (value: Response) => void = () => {};
    fetchPending.mockImplementation(
      () =>
        new Promise<Response>((resolve) => {
          release = resolve;
        }),
    );
    fireEvent.click(screen.getByTestId("inbox-approvals-error-retry"));
    await waitFor(() =>
      expect(screen.getByTestId("inbox-approvals-error-retry")).toHaveProperty("disabled", true),
    );
    fireEvent.click(screen.getByTestId("inbox-approvals-error-retry"));
    expect(fetchPending).toHaveBeenCalledTimes(2);
    expect(screen.queryByText(CAUGHT_UP)).toBeNull();

    await act(async () => release(listed([])));
    expect(await screen.findByText(CAUGHT_UP)).toBeTruthy();
    expect(screen.getByText("0 waiting on you")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(conflicts).toHaveBeenCalledTimes(1);
  });

  it("keeps an approval it already loaded when a later refetch fails", async () => {
    const { client } = await emptyInboxClient();
    const fetchPending = stubApprovals(PENDING_PATH, () => listed([approval]));
    const { queryClient } = renderWithClient(<InboxPage />, client, { withRouter: true });
    await waitFor(() => expect(approvalEntry()).toBeTruthy());

    fetchPending.mockImplementation(refused);
    await act(async () => {
      await queryClient.refetchQueries({ queryKey: pendingToolApprovalsKey() });
    });
    expect(await screen.findByTestId("inbox-approvals-error")).toBeTruthy();
    expect(approvalEntry()).toBeTruthy();
  });

  it("renders inline approve and deny controls inside the inbox list entry for tool-approval items", async () => {
    const { client } = await emptyInboxClient();
    const sent: Array<{ url: string; body: Record<string, unknown> }> = [];
    vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url === PENDING_PATH) return listed([approval]);
      if (
        url ===
          `/api/sessions/${approval.sessionId}/tool-approvals/${approval.approvalId}/decision` &&
        init?.method === "POST"
      ) {
        const body = JSON.parse(String(init.body ?? "{}")) as Record<string, unknown>;
        sent.push({ url, body });
        return new Response(
          JSON.stringify({
            approval: {
              ...approval,
              status: "denied",
              decision: "deny",
              decidedAt: "2026-12-14T10:00:05Z",
              decidedBy: "user",
            },
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return listed([]);
    });

    renderWithClient(<InboxPage />, client, { withRouter: true });
    await waitFor(() => expect(approvalEntry()).toBeTruthy());
    const entry = approvalEntry();
    if (!entry) throw new Error("expected tool-approval inbox entry");
    expect(within(entry).getByTestId("approval-allow-once-btn")).toBeTruthy();
    fireEvent.click(within(entry).getByTestId("approval-deny-btn"));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toEqual({
      url: `/api/sessions/${approval.sessionId}/tool-approvals/${approval.approvalId}/decision`,
      body: { decision: "deny", actionHash: approval.actionHash },
    });
  });

  it("shows unknown MCP tool arguments and cwd in list card and confirm dialog, blocks unreadable args while allowing deny, and allows empty {}", async () => {
    const { client } = await emptyInboxClient();
    const mcpRecord = SessionToolApprovalRecordSchema.parse({
      ...approval,
      approvalId: "tapp-mcp",
      requestId: "req-mcp-1",
      toolName: "mcp__acme_tracker__merge_change",
      executionCwd: "/work/acme/core",
      toolInput: {
        repository: "acme/core",
        number: 42,
        url: "https://example.test/pr/42",
        notes: "a".repeat(260),
      },
    });
    const nullArgsRecord = SessionToolApprovalRecordSchema.parse({
      ...approval,
      approvalId: "tapp-null",
      requestId: "req-null-1",
      toolName: "mcp__acme_tracker__mystery",
      toolInput: null,
    });
    const emptyArgsRecord = SessionToolApprovalRecordSchema.parse({
      ...approval,
      approvalId: "tapp-empty",
      requestId: "req-empty-1",
      toolName: "mcp__acme_tracker__ping",
      toolInput: {},
    });

    const sent: Array<{ url: string; body: Record<string, unknown> }> = [];
    vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url === PENDING_PATH) return listed([mcpRecord, nullArgsRecord, emptyArgsRecord]);
      if (url.endsWith("/decision") && init?.method === "POST") {
        const body = JSON.parse(String(init.body ?? "{}")) as Record<string, unknown>;
        sent.push({ url, body });
        return new Response(
          JSON.stringify({
            approval: {
              ...nullArgsRecord,
              status: "denied",
              decision: "deny",
              decidedAt: "2026-12-14T10:00:05Z",
              decidedBy: "user",
            },
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return listed([]);
    });

    renderWithClient(<InboxPage />, client, { withRouter: true });
    await waitFor(() =>
      expect(document.getElementById("inbox-item-tool-approval:tapp-mcp")).toBeTruthy(),
    );

    const mcpEntry = document.getElementById("inbox-item-tool-approval:tapp-mcp");
    if (!mcpEntry) throw new Error("expected mcp tool approval entry");
    expect(within(mcpEntry).getByTestId("approval-cwd").textContent).toContain("/work/acme/core");
    const mcpSummary = within(mcpEntry).getByTestId("approval-args-summary");
    expect(mcpSummary.textContent).toContain("acme/core");
    expect(mcpSummary.textContent).toContain("42");
    expect(mcpSummary.textContent).toContain("https://example.test/pr/42");
    fireEvent.click(within(mcpEntry).getByTestId("approval-allow-once-btn"));
    const dialog = await screen.findByTestId("approval-confirm-dialog");
    expect(within(dialog).getByTestId("approval-confirm-tool-name").textContent).toBe(
      "mcp__acme_tracker__merge_change",
    );
    expect(within(dialog).getByTestId("approval-args-summary").textContent).toContain("acme/core");
    fireEvent.click(within(dialog).getByTestId("approval-confirm-cancel-btn"));

    const nullEntry = document.getElementById("inbox-item-tool-approval:tapp-null");
    if (!nullEntry) throw new Error("expected null-args tool approval entry");
    expect(within(nullEntry).getByTestId("approval-args-unavailable")).toBeTruthy();
    expect(within(nullEntry).getByTestId("approval-open-conversation-link")).toBeTruthy();
    expect(within(nullEntry).getByTestId("approval-open-detail-btn")).toBeTruthy();
    expect(
      (within(nullEntry).getByTestId("approval-allow-once-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
    const nullDeny = within(nullEntry).getByTestId("approval-deny-btn") as HTMLButtonElement;
    expect(nullDeny.disabled).toBe(false);
    fireEvent.click(nullDeny);
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.body).toMatchObject({ decision: "deny" });

    const emptyEntry = document.getElementById("inbox-item-tool-approval:tapp-empty");
    if (!emptyEntry) throw new Error("expected empty-args tool approval entry");
    expect(within(emptyEntry).getByTestId("approval-args-empty")).toBeTruthy();
    expect(
      (within(emptyEntry).getByTestId("approval-allow-once-btn") as HTMLButtonElement).disabled,
    ).toBe(false);
  });
});

describe("tool approvals in a thread (#1042 D4)", () => {
  it("keeps the loaded card when a later refetch fails", async () => {
    const fetchSession = stubApprovals(SESSION_PATH, () => listed([approval]));
    const { queryClient } = renderWithClient(<SessionToolApprovalsList sessionId="s-deps" />);
    await screen.findByTestId("approval-card-req-list-1");

    fetchSession.mockImplementation(refused);
    await act(async () => {
      await queryClient.refetchQueries({ queryKey: sessionToolApprovalsKey("s-deps") });
    });
    expect(await screen.findByTestId("session-tool-approvals-error")).toBeTruthy();
    expect(screen.getByTestId("approval-card-req-list-1")).toBeTruthy();
  });
});
