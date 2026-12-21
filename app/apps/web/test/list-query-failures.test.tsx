import {
  type SessionToolApprovalRecord,
  SessionToolApprovalRecordSchema,
  type Snapshot,
} from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AutomationsPanel } from "@/components/automations/automations-panel";
import { NextRuns } from "@/components/project/now-next";
import { SessionToolApprovalsList } from "@/components/thread/session-tool-approvals";
import { createMockClient } from "@/lib/api/mock";
import { automationKeys } from "@/lib/automations";
import { pendingToolApprovalsKey, sessionToolApprovalsKey } from "@/lib/tool-approvals";
import { AutomationsPage } from "@/routes/automations";
import { InboxPage } from "@/routes/inbox";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const PENDING_PATH = "/api/tool-approvals?status=pending";
const SESSION_PATH = "/api/sessions/s-deps/tool-approvals";
const PROJECT_ID = "p-storefront";
const CAUGHT_UP = "You're all caught up";
const UNRELATED = "Security audit (Billing API) flagged 2 medium findings";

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

  it("keeps unrelated items beside the alert and adds the approval after a retry", async () => {
    const fetchPending = stubApprovals(PENDING_PATH, refused);
    renderWithClient(<InboxPage />, createMockClient(), { withRouter: true });

    await screen.findByTestId("inbox-approvals-error");
    expect((await screen.findAllByText(UNRELATED)).length).toBeGreaterThan(0);

    fetchPending.mockImplementation(() => listed([approval]));
    fireEvent.click(screen.getByTestId("inbox-approvals-error-retry"));
    await waitFor(() => expect(approvalEntry()).toBeTruthy());
    expect(screen.queryByTestId("inbox-approvals-error")).toBeNull();
    expect(screen.getAllByText(UNRELATED).length).toBeGreaterThan(0);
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

  it("leaves filters that never list approvals alone", async () => {
    const { client } = await emptyInboxClient();
    stubApprovals(PENDING_PATH, refused);
    renderWithClient(<InboxPage />, client, { withRouter: true });
    await screen.findByTestId("inbox-approvals-error");

    fireEvent.click(screen.getByRole("button", { name: /^Reviews/ }));
    expect(await screen.findByText("No changes to review")).toBeTruthy();
    expect(screen.queryByTestId("inbox-approvals-error")).toBeNull();
  });
});

describe("tool approvals in a thread (#1042 D4)", () => {
  it("shows a Korean alert with a retry that brings the approval card back", async () => {
    act(() => useLocaleStore.getState().setLanguage("ko"));
    const fetchSession = stubApprovals(SESSION_PATH, refused);
    renderWithClient(<SessionToolApprovalsList sessionId="s-deps" />);

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("승인 요청을 불러오지 못했습니다");
    fetchSession.mockImplementation(() => listed([approval]));
    fireEvent.click(within(alert).getByRole("button", { name: "다시 시도 · 승인 요청 불러오기" }));

    expect(await screen.findByTestId("approval-card-req-list-1")).toBeTruthy();
    expect(screen.queryByTestId("session-tool-approvals-error")).toBeNull();
    expect(fetchSession).toHaveBeenCalledTimes(2);
  });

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

  it("renders nothing when the session really has no approvals", async () => {
    stubApprovals(SESSION_PATH, () => listed([]));
    const { queryClient } = renderWithClient(<SessionToolApprovalsList sessionId="s-deps" />);
    await waitFor(() =>
      expect(queryClient.getQueryData(sessionToolApprovalsKey("s-deps"))).toEqual([]),
    );
    expect(screen.queryByTestId("session-tool-approvals-list")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

describe("the automation list (#1042 D3)", () => {
  it("offers a retry, not the starter set, when the list can't load", async () => {
    const client = createMockClient();
    const { automations } = await client.automations.list(PROJECT_ID);
    const first = automations[0];
    if (!first) throw new Error("Missing automation fixtures");
    const list = vi
      .spyOn(client.automations, "list")
      .mockRejectedValueOnce(new Error("Automation store offline"));
    const starter = vi.spyOn(client.automations, "starterSet");
    renderWithClient(<AutomationsPanel projectId={PROJECT_ID} compact />, client, {
      withRouter: true,
    });

    const alert = await screen.findByTestId("automations-error");
    expect(alert.getAttribute("role")).toBe("alert");
    expect(alert.textContent).toContain("Couldn't load automations");
    expect(alert.textContent).not.toContain("Automation store offline");
    expect(screen.queryByText("No automations yet")).toBeNull();
    expect(screen.queryByRole("button", { name: /starter set/ })).toBeNull();
    expect(screen.queryByTestId("automations-list")).toBeNull();

    fireEvent.click(screen.getByTestId("automations-error-retry"));
    const rows = await screen.findByTestId("automations-list");
    expect(rows.textContent).toContain(first.automation.name);
    expect(screen.queryByTestId("automations-error")).toBeNull();
    expect(list).toHaveBeenCalledTimes(2);
    expect(starter).not.toHaveBeenCalled();
  });

  it("keeps loaded automations when a later refetch fails", async () => {
    const client = createMockClient();
    const { queryClient } = renderWithClient(
      <AutomationsPanel projectId={PROJECT_ID} compact />,
      client,
      { withRouter: true },
    );
    const before = (await screen.findByTestId("automations-list")).children.length;
    expect(before).toBeGreaterThan(0);

    vi.spyOn(client.automations, "list").mockRejectedValue(new Error("Automation store offline"));
    await act(async () => {
      await queryClient.refetchQueries({ queryKey: automationKeys.list(PROJECT_ID) });
    });
    expect(await screen.findByTestId("automations-error")).toBeTruthy();
    expect(screen.getByTestId("automations-list").children.length).toBe(before);
  });

  it("offers the starter set for a list that is really empty, until a refetch fails", async () => {
    const client = createMockClient();
    const list = vi
      .spyOn(client.automations, "list")
      .mockResolvedValue({ automations: [], errors: [] });
    const { queryClient } = renderWithClient(
      <AutomationsPanel projectId={PROJECT_ID} compact />,
      client,
      { withRouter: true },
    );
    expect(await screen.findByText("No automations yet")).toBeTruthy();
    expect(screen.getByRole("button", { name: /starter set/ })).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();

    list.mockRejectedValue(new Error("Automation store offline"));
    await act(async () => {
      await queryClient.refetchQueries({ queryKey: automationKeys.list(PROJECT_ID) });
    });
    expect(await screen.findByTestId("automations-error")).toBeTruthy();
    expect(screen.queryByText("No automations yet")).toBeNull();
    expect(screen.queryByRole("button", { name: /starter set/ })).toBeNull();
  });
});

describe("automation counts and upcoming runs", () => {
  it("only reports a zero count once the list is available", async () => {
    const client = createMockClient();
    vi.spyOn(client.automations, "list")
      .mockRejectedValueOnce(new Error("unavailable"))
      .mockResolvedValue({ automations: [], errors: [] });
    renderWithClient(<AutomationsPage projectId={PROJECT_ID} tab="automations" />, client, {
      withRouter: true,
    });
    const retry = await screen.findByTestId("automations-error-retry");
    expect(screen.queryByText("0 of 0 on")).toBeNull();
    fireEvent.click(retry);
    expect(await screen.findByText("0 of 0 on")).toBeTruthy();
  });

  it("distinguishes an unavailable schedule from a successfully loaded empty one", async () => {
    const client = createMockClient();
    const upcoming = vi
      .spyOn(client.automations, "upcoming")
      .mockRejectedValueOnce(new Error("unavailable"))
      .mockResolvedValue([]);
    renderWithClient(<NextRuns projectId={PROJECT_ID} />, client, { withRouter: true });
    const retry = await screen.findByTestId("upcoming-error-retry");
    expect(screen.queryByText(/No scheduled runs/)).toBeNull();
    fireEvent.click(retry);
    expect(await screen.findByText(/No scheduled runs/)).toBeTruthy();
    expect(upcoming).toHaveBeenCalledTimes(2);
  });
});
