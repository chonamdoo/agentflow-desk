import { afterEach, describe, expect, test, vi } from "vitest";
import type { BotCardItem } from "@/components/bots/bot-cards";
import { dispatchCardTicket } from "@/components/bots/bots-api";
import { VIEW_ONLY_CHANGE_REASON } from "@/lib/view-only";

const SHA = "a".repeat(64);
const card = {
  cardId: "apr:a1",
  approvalId: "a1",
  botId: "bot-1",
  runId: "run-1",
  payloadSha256: SHA,
  policyEpoch: 3,
  sendPreview: {
    connectorId: "team slack",
    kind: "slack",
    accountLabel: "Team",
    recipientsOrTarget: ["C_TEAM"],
    bodyPreview: "hello",
    attachmentCount: 0,
    attachmentSha256s: [],
    payloadSha256: SHA,
  },
} as unknown as BotCardItem;

const SEND = "/api/connectors/team%20slack/send-execute";
const ISSUE = "/api/bots/tickets/issue";
const DISPATCH = "/api/bots/tickets/dispatch";
const DENY = "/api/bots/bot-1/approvals/a1/deny";

type Answer = { status?: number; body: unknown } | "offline";
const refusal = (status: number, code: string, message = code): Answer => ({
  status,
  body: { error: { code, message } },
});
const reported = (
  state: string,
  message: string,
  status = 502,
  code = "delivery_failed",
): Answer => ({ status, body: { error: { code, message }, delivery: { state } } });
const handled = (state: string) =>
  reported(state, "already handled", 409, "approval_already_consumed");
const accepted: Record<string, Answer> = {
  [ISSUE]: { status: 201, body: { ok: true, ticket: { ticketId: "t1", mac: "m" } } },
  [DISPATCH]: { body: { ok: true, status: "approved" } },
  [SEND]: { body: { ok: true, deliveredAt: "2026-12-23T00:00:00Z" } },
  [DENY]: { body: { ok: true } },
};

function serve(answers: Record<string, Answer>) {
  const calls: { path: string; body: Record<string, unknown> }[] = [];
  vi.stubGlobal("fetch", async (input: string, init: RequestInit) => {
    const { pathname } = new URL(input, "http://desk.test");
    calls.push({ path: pathname, body: JSON.parse(String(init.body)) });
    const answer = { ...accepted, ...answers }[pathname];
    if (!answer || answer === "offline") throw new TypeError("offline");
    const response = new Response(JSON.stringify(answer.body), { status: answer.status ?? 200 });
    Object.defineProperty(response, "url", { value: `http://desk.test${pathname}` });
    return response;
  });
  return calls;
}

const settle = (action: "approve" | "deny") =>
  dispatchCardTicket(
    { cardId: "apr:a1", approvalId: "a1", action, payloadSha256: SHA, policyEpoch: 3 },
    card,
  );

afterEach(() => vi.unstubAllGlobals());

describe("approving a message a bot wants to send", () => {
  test("approves first, then sends exactly what the card showed", async () => {
    const calls = serve({});
    expect(await settle("approve")).toEqual({ ok: true });
    expect(calls.map((call) => call.path)).toEqual([ISSUE, DISPATCH, SEND]);
    expect(calls[2]?.body).toEqual({
      approvalId: "a1",
      botId: "bot-1",
      runId: "run-1",
      policyEpoch: 3,
      preview: card.sendPreview,
    });
  });

  test("sends when an earlier try already approved it", async () => {
    const calls = serve({ [ISSUE]: refusal(409, "approval_not_pending") });
    expect(await settle("approve")).toEqual({ ok: true });
    expect(calls.map((call) => call.path)).toEqual([ISSUE, SEND]);
  });

  test("never sends when the approval was refused", async () => {
    const calls = serve({ [ISSUE]: refusal(409, "approval_expired") });
    expect(await settle("approve")).toMatchObject({ ok: false, problem: "rejected" });
    expect(calls.map((call) => call.path)).toEqual([ISSUE]);
  });

  test.each([
    [refusal(409, "bot_not_active"), "retry"],
    [refusal(409, "connector_credentials_missing"), "retry"],
    [refusal(409, "estop_active"), "rejected"],
    [refusal(409, "approval_already_consumed"), "closed"],
    [refusal(409, "payload_hash_mismatch"), "rejected"],
    [refusal(403, "approval_not_approved"), "rejected"],
    [refusal(403, "binding_send_forbidden"), "rejected"],
    [refusal(403, "binding_not_found"), "rejected"],
    [refusal(404, "connector_not_found"), "rejected"],
    [refusal(502, "delivery_failed", "Upstream returned HTTP 403"), "rejected"],
    [refusal(502, "delivery_failed", "slack API rejected credentials: x"), "rejected"],
    [refusal(502, "delivery_failed", "slack API error: channel_not_found"), "unconfirmed"],
    [reported("not_sent", "slack API error: channel_not_found"), "rejected"],
    [reported("not_sent", "slack API rejected the login: invalid_auth"), "rejected"],
    [reported("not_sent", "threads could not prepare the post"), "rejected"],
    [reported("unknown", "Upstream returned HTTP 408"), "unconfirmed"],
    [reported("partly_sent", "Upstream returned HTTP 403"), "unconfirmed"],
    [handled("not_sent"), "rejected"],
    [handled("unknown"), "unconfirmed"],
    [handled("sent"), "closed"],
    [refusal(502, "delivery_failed", "Upstream returned HTTP 504"), "unconfirmed"],
    [refusal(502, "delivery_failed"), "unconfirmed"],
    [refusal(502, "upstream_resolve_failed"), "rejected"],
    [refusal(502, "upstream_timeout"), "unconfirmed"],
    [refusal(502, "upstream_unreachable"), "unconfirmed"],
    [refusal(500, "internal_error"), "unconfirmed"],
    ["offline", "unconfirmed"],
    [{ body: null }, "unconfirmed"],
  ] as const)("reports %j as %s", async (answer, problem) => {
    serve({ [SEND]: answer });
    const result = await settle("approve");
    expect(result).toMatchObject({ ok: false, problem });
    expect(result).toHaveProperty("error", expect.stringMatching(/\S/));
  });

  test("tells a view-only device it cannot change anything", async () => {
    const calls = serve({ [ISSUE]: refusal(403, "readonly_forbidden") });
    expect(await settle("approve")).toEqual({ ok: false, error: VIEW_ONLY_CHANGE_REASON });
    expect(calls).toHaveLength(1);
  });
});

describe("rejecting a message a bot wants to send", () => {
  test("denies without sending", async () => {
    const calls = serve({});
    expect(await settle("deny")).toEqual({ ok: true });
    expect(calls.map((call) => call.path)).toEqual([DENY]);
  });

  test("says so when it was already handled", async () => {
    serve({ [DENY]: refusal(409, "approval_already_consumed") });
    expect(await settle("deny")).toMatchObject({ ok: false, problem: "closed" });
  });
});
