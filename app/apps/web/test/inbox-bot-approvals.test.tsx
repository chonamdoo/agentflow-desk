import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, expect, it, vi } from "vitest";
import type { BotCardItem } from "@/components/bots/bot-cards";
import { type DecisionFailures, InboxBotApprovals } from "@/components/inbox/bot-approvals";
import {
  SIDEBAR_BOTS_QUERY_KEY,
  useBotApprovals,
  useConfirmCount,
} from "@/components/shell/sidebar/sidebar-bots";
import { createMockClient } from "@/lib/api/mock";
import { t } from "@/lib/i18n";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const { language: initialLanguage } = useLocaleStore.getState();

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  useLocaleStore.setState({ language: initialLanguage });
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

function Approvals({ cards }: { readonly cards?: readonly BotCardItem[] }) {
  const loaded = useBotApprovals(cards === undefined).data ?? [];
  const [failures, setFailures] = useState<DecisionFailures>({});
  return <InboxBotApprovals cards={cards ?? loaded} failures={failures} onFailures={setFailures} />;
}

async function emptyInboxClient() {
  const client = createMockClient();
  const snapshot = await client.getSnapshot();
  return {
    ...client,
    getSnapshot: async () => ({ ...snapshot, inbox: [] }),
    listConflicts: async () => [],
  };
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
  renderWithClient(<Approvals cards={[card("one"), card("two")]} />);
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

const waitingRun = (approvalId: string): BotCardItem => ({
  ...card(approvalId),
  kind: "question",
  descriptor: { tool: "custom", actionClass: "resume_run", target: "run-1" },
  source: "needs_you_run",
  questionOptions: [],
  actions: [
    { id: "answer", action: "answer", label: "Answer & Resume", variant: "primary" },
    { id: "deny", action: "deny", label: "Cancel", variant: "danger" },
  ],
});

function recordRequests() {
  const sent: { path: string; body: unknown }[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      const path = new URL(url, "http://desk.test").pathname;
      if (init?.method === "POST") sent.push({ path, body: JSON.parse(String(init.body)) });
      return Response.json({ ok: true, ticket: { ticketId: "t-1" } });
    }),
  );
  return sent;
}

it.each([
  ["ko", "실행 취소", /컴퓨터를 옮기거나 백업을 복원하면서 멈춘 실행이에요/],
  ["en", "Cancel run", /stopped during a computer move or a backup restore/],
] as const)("offers only cancel for a stopped run (%s)", async (language, label, notice) => {
  useLocaleStore.setState({ language });
  const sent = recordRequests();
  renderWithClient(<Approvals cards={[waitingRun("needs_you:run-1")]} />);
  const stopped = screen.getByRole("article");
  expect(within(stopped).getByText(notice)).toBeTruthy();
  expect(within(stopped).getAllByRole("button")).toHaveLength(1);
  fireEvent.click(within(stopped).getByRole("button", { name: label }));
  await waitFor(() => expect(sent).toHaveLength(1));
  expect(sent[0]).toMatchObject({
    path: "/api/bots/tickets/dispatch",
    body: { kind: "answer", botId: "bot-1", runId: "run-1", selectedOption: "cancel" },
  });
});

it("offers only cancel for a stopped run with an approval record and options", async () => {
  useLocaleStore.setState({ language: "ko" });
  const sent = recordRequests();
  const stopped = { ...waitingRun("resume-1"), questionOptions: ["09:00", "14:00"] };
  renderWithClient(<Approvals cards={[stopped]} />);
  const view = within(screen.getByRole("article"));
  expect(view.getByText(/멈춘 실행이에요/)).toBeTruthy();
  expect(view.queryByRole("radio")).toBeNull();
  expect(view.getAllByRole("button").map((button) => button.textContent)).toEqual(["실행 취소"]);
  fireEvent.click(view.getByRole("button", { name: "실행 취소" }));
  await waitFor(() => expect(sent).toHaveLength(1));
  expect(sent[0]).toMatchObject({
    path: "/api/bots/tickets/dispatch",
    body: { kind: "answer", approvalId: "resume-1", runId: "run-1", selectedOption: "cancel" },
  });
});

it("still lets the owner answer a question that is not a stopped run", async () => {
  const sent = recordRequests();
  const question: BotCardItem = {
    ...waitingRun("ask-1"),
    descriptor: { tool: "ask:owner", actionClass: "read", target: "window" },
    questionOptions: ["09:00", "14:00"],
  };
  renderWithClient(<Approvals cards={[question]} />);
  fireEvent.click(screen.getByRole("radio", { name: "14:00" }));
  fireEvent.click(screen.getByRole("button", { name: "Answer & Resume" }));
  await waitFor(() => expect(sent).toHaveLength(1));
  expect(sent[0]).toMatchObject({ body: { kind: "answer", selectedOption: "14:00" } });
});

it("keeps approve and deny on a question card as the server sends it", async () => {
  const sent = recordRequests();
  const question: BotCardItem = {
    ...card("ask-2"),
    kind: "question",
    questionOptions: ["09:00", "14:00"],
  };
  renderWithClient(<Approvals cards={[question]} />);
  const view = within(screen.getByRole("article"));
  expect(view.getAllByRole("radio")).toHaveLength(2);
  expect(view.getAllByRole("button").map((button) => button.textContent)).toEqual([
    "Approve",
    "Deny",
  ]);
  fireEvent.click(view.getByRole("button", { name: "Deny" }));
  await waitFor(() => expect(sent.length).toBeGreaterThan(0));
  expect(sent[0]).toMatchObject({
    path: "/api/bots/tickets/issue",
    body: { approvalId: "ask-2", action: "deny" },
  });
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

const slackSend: BotCardItem = {
  ...card("send"),
  sendPreview: {
    connectorId: "slack-1",
    kind: "slack",
    accountLabel: "Shop workspace",
    recipientsOrTarget: ["#sales"],
    bodyPreview: "Sale starts today",
    attachmentCount: 0,
    attachmentSha256s: [],
    payloadSha256: "a".repeat(64),
  },
};

it("keeps the reason of an unconfirmed send after its card is gone", async () => {
  let consumed = false;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string) => {
      const path = new URL(url, "http://desk.test").pathname;
      if (path === "/api/bots/approvals") {
        return Response.json({ cards: consumed ? [] : [slackSend] });
      }
      if (path === "/api/bots/tickets/issue") return Response.json({ ticket: "ticket-1" });
      if (path === "/api/bots/tickets/dispatch") return Response.json({ ok: true });
      consumed = true;
      throw new TypeError("connection lost");
    }),
  );
  renderWithClient(<Approvals />);
  fireEvent.click(await screen.findByRole("button", { name: "Approve" }));
  await waitFor(() => expect(screen.queryByRole("article")).toBeNull());
  const unconfirmed = t("bots.send.unconfirmed", {
    channel: "Slack",
    reason: "Failed to reach AgentFlow server",
  });
  expect(screen.getByRole("alert").textContent).toBe(`Copy editor · publish_post: ${unconfirmed}`);
  fireEvent.click(screen.getByRole("button", { name: t("inbox.botDecisionDismiss") }));
  expect(screen.queryByRole("alert")).toBeNull();
});

it("keeps the reason when the approval was already handled elsewhere", async () => {
  let consumed = false;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string) => {
      if (new URL(url, "http://desk.test").pathname === "/api/bots/approvals") {
        return Response.json({ cards: consumed ? [] : [card("one")] });
      }
      consumed = true;
      return Response.json({ error: { message: "Already handled" } }, { status: 409 });
    }),
  );
  renderWithClient(<Approvals />);
  fireEvent.click(await screen.findByRole("button", { name: "Approve" }));
  await waitFor(() => expect(screen.queryByRole("article")).toBeNull());
  expect(screen.getByRole("alert").textContent).toBe("Copy editor · publish_post: Already handled");
});

it("drops a not sent yet warning once the card is handled elsewhere", async () => {
  let handled = false;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string) => {
      const path = new URL(url, "http://desk.test").pathname;
      if (path === "/api/bots/approvals") {
        return Response.json({ cards: handled ? [] : [slackSend] });
      }
      if (path === "/api/bots/tickets/issue") return Response.json({ ticket: "ticket-1" });
      if (path === "/api/bots/tickets/dispatch") return Response.json({ ok: true });
      return Response.json({ error: { message: "Channel is busy" } }, { status: 409 });
    }),
  );
  const { queryClient } = renderWithClient(<Approvals />);
  fireEvent.click(await screen.findByRole("button", { name: "Approve" }));
  expect((await screen.findByRole("alert")).textContent).toBe(
    t("bots.send.retry", { reason: "Channel is busy" }),
  );
  handled = true;
  await queryClient.invalidateQueries({ queryKey: SIDEBAR_BOTS_QUERY_KEY });
  await waitFor(() => expect(screen.queryByRole("article")).toBeNull());
  expect(screen.queryByRole("alert")).toBeNull();
});

const skillScriptCard = (
  approvalId: string,
  botId = "bot-script",
  botName = "Script Bot",
): BotCardItem => ({
  cardId: `apr:${approvalId}`,
  approvalId,
  kind: "approval",
  botId,
  botName,
  runId: `run-${approvalId}`,
  descriptor: { tool: "skill_script", actionClass: "write_scoped", target: "Script Skill" },
  payloadSha256: "b".repeat(64),
  policyEpoch: 2,
  expiresAt: "2099-01-01T00:00:00.000Z",
  source: "bot_approval",
  isAfItem: false,
  actions: [
    { id: "approve", action: "approve", label: "Approve", variant: "primary" },
    { id: "deny", action: "deny", label: "Deny", variant: "danger" },
  ],
  skillScript: {
    skillId: "sk-script",
    skillName: "Script Skill",
    treeSha256: "c".repeat(64),
    files: [{ relPath: "scripts/run.sh", sha256: "d".repeat(64), bytes: 7 }],
    keptUntil: "content_or_policy_change",
  },
});

it("shows script files and size, hides buttons in view-only, and approves once without activating", async () => {
  useLocaleStore.setState({ language: "ko" });
  const initialViewOnly = useConnectionStore.getState().viewOnly;
  let resolved = false;
  const calls: string[] = [];
  let releaseExecute = () => {};
  const holdExecute = new Promise<void>((resolve) => {
    releaseExecute = resolve;
  });
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      const path = new URL(url, "http://desk.test").pathname;
      if (path === "/api/bots/approvals") {
        return Response.json({ cards: resolved ? [] : [skillScriptCard("apr-script-1")] });
      }
      if (init?.method === "POST") {
        calls.push(path);
      }
      if (path === "/api/bots/bot-script/approvals/apr-script-1/execute") {
        await holdExecute;
        resolved = true;
        return Response.json({
          ok: true,
          approvalId: "apr-script-1",
          botId: "bot-script",
          runId: "run-apr-script-1",
          actionId: "skill_script:sk-script",
          status: "approved",
        });
      }
      return Response.json({}, { status: 404 });
    }),
  );
  try {
    useConnectionStore.setState({ viewOnly: true });
    renderWithClient(<Approvals />);
    const cardView = await screen.findByTestId("bot-card-apr:apr-script-1");
    expect(within(cardView).getByText("스크립트가 든 스킬을 쓸까요?")).toBeTruthy();
    expect(within(cardView).getByTestId("skill-script-files-apr:apr-script-1")).toBeTruthy();
    expect(within(cardView).getByText("scripts/run.sh")).toBeTruthy();
    expect(within(cardView).getByText("7 B")).toBeTruthy();
    expect(within(cardView).getByText("내용이 바뀌면 다시 물어봐요")).toBeTruthy();
    expect(within(cardView).queryByText("할 수 있는 일")).toBeNull();
    expect(within(cardView).queryAllByRole("button")).toHaveLength(0);

    useConnectionStore.setState({ viewOnly: false });
    const approveBtn = await within(cardView).findByRole("button", { name: "승인하고 쓰기" });
    expect(within(cardView).getByRole("button", { name: "쓰지 않기" })).toBeTruthy();
    fireEvent.click(approveBtn);
    fireEvent.click(approveBtn);
    releaseExecute();
    await waitFor(() => expect(screen.queryByTestId("bot-card-apr:apr-script-1")).toBeNull());
    expect(calls).toEqual(["/api/bots/bot-script/approvals/apr-script-1/execute"]);
  } finally {
    useConnectionStore.setState({ viewOnly: initialViewOnly });
  }
});

it("denies a skill script card once and behaves the same for an unseen provider bot", async () => {
  useLocaleStore.setState({ language: "ko" });
  let resolved = false;
  const calls: { path: string; body: unknown }[] = [];
  let releaseIssue = () => {};
  const holdIssue = new Promise<void>((resolve) => {
    releaseIssue = resolve;
  });
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      const path = new URL(url, "http://desk.test").pathname;
      if (path === "/api/bots/approvals") {
        return Response.json({
          cards: resolved
            ? []
            : [skillScriptCard("apr-unseen-1", "bot-unseen-provider", "Unseen Provider Bot")],
        });
      }
      if (init?.method === "POST") {
        calls.push({ path, body: init.body ? JSON.parse(String(init.body)) : null });
      }
      if (path === "/api/bots/tickets/issue") {
        await holdIssue;
        return Response.json({ ok: true, ticket: { ticketId: "btkt-1" } }, { status: 201 });
      }
      if (path === "/api/bots/tickets/dispatch") {
        resolved = true;
        return Response.json({ ok: true, status: "denied" });
      }
      return Response.json({}, { status: 404 });
    }),
  );
  renderWithClient(<Approvals />);
  const cardView = await screen.findByTestId("bot-card-apr:apr-unseen-1");
  expect(within(cardView).getByText("Unseen Provider Bot · Script Skill")).toBeTruthy();
  expect(within(cardView).getByText("scripts/run.sh")).toBeTruthy();
  expect(within(cardView).getByText("7 B")).toBeTruthy();
  const denyBtn = within(cardView).getByRole("button", { name: "쓰지 않기" });
  fireEvent.click(denyBtn);
  fireEvent.click(denyBtn);
  releaseIssue();
  await waitFor(() => expect(screen.queryByTestId("bot-card-apr:apr-unseen-1")).toBeNull());
  expect(calls.map((c) => c.path)).toEqual([
    "/api/bots/tickets/issue",
    "/api/bots/tickets/dispatch",
  ]);
  expect(calls[0]?.body).toMatchObject({ approvalId: "apr-unseen-1", action: "deny" });
});

it.each([
  ["ko", "검증 세부 정보", "만료 2099-01-01T00:00:00.000Z"],
  ["en", "Verification details", "Expires 2099-01-01T00:00:00.000Z"],
] as const)(
  "renders verification details and expiry labels from i18n on both card layouts (%s)",
  (language, summaryLabel, expiryLabel) => {
    useLocaleStore.setState({ language });
    renderWithClient(<Approvals cards={[skillScriptCard("apr-i18n-1"), card("legacy-i18n-1")]} />);
    const scriptCard = screen.getByTestId("bot-card-apr:apr-i18n-1");
    const legacyCard = screen.getByTestId("bot-card-legacy-i18n-1");
    expect(within(scriptCard).getByText(summaryLabel)).toBeTruthy();
    expect(within(scriptCard).getByText(`2 · ${expiryLabel}`)).toBeTruthy();
    expect(within(legacyCard).getByText(summaryLabel)).toBeTruthy();
    expect(within(legacyCard).getByText(`1 · ${expiryLabel}`)).toBeTruthy();
  },
);
