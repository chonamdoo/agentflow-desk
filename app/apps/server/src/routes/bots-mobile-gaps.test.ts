import type { BotRealtimeEvent as BotRealtimeEventType } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { extractGenUiBlocks } from "../bots/genui/genui-store";
import { mapBotEventToAgUiEvents } from "../realtime/ag-ui-adapter";
import {
  createHarness,
  type Harness,
  LOOPBACK_ENV,
  OWNER,
  pendingApproval,
  post,
  removeHarnessDirs,
  sha256Hex,
  startRun,
} from "./bots-mobile-gaps.harness";

afterEach(removeHarnessDirs);

describe("GET /approvals verified summary", () => {
  it("returns server-recorded tool, target and amount plus the facts already on the approval", async () => {
    const h = createHarness();
    try {
      const approval = pendingApproval(h, {
        summary: {
          tool: "pay.invoice",
          target: "Vendor A",
          amount: { minor: 420000, currency: "KRW" },
        },
      });
      const res = await h.routes.request("/approvals", undefined, LOOPBACK_ENV);
      const body = (await res.json()) as {
        approvals: Array<{ summary: Record<string, unknown> }>;
        cards: Array<{ summary: Record<string, unknown> }>;
      };
      const expected = {
        tool: "pay.invoice",
        target: "Vendor A",
        amount: { minor: 420000, currency: "KRW", display: "₩420,000" },
        actionClass: "financial",
        sha256: sha256Hex("pay-invoice-vendor-a"),
        epoch: 1,
        botName: "Finance Recon",
        createdAt: approval.createdAt,
      };
      expect(body.approvals[0]?.summary).toEqual(expected);
      expect(body.cards[0]?.summary).toEqual(expected);
    } finally {
      h.close();
    }
  });

  it("omits tool, target and amount when the server recorded none, and never invents them", async () => {
    const h = createHarness();
    try {
      pendingApproval(h);
      const res = await h.routes.request("/approvals", undefined, LOOPBACK_ENV);
      const body = (await res.json()) as { approvals: Array<{ summary: Record<string, unknown> }> };
      const summary = body.approvals[0]?.summary ?? {};
      expect(Object.keys(summary).sort()).toEqual(
        ["actionClass", "botName", "createdAt", "epoch", "sha256"].sort(),
      );
    } finally {
      h.close();
    }
  });

  it("rejects a malformed amount instead of storing it", () => {
    const h = createHarness();
    try {
      expect(() =>
        pendingApproval(h, { summary: { amount: { minor: 1.5, currency: "KRW" } } }),
      ).toThrow(RangeError);
      expect(() =>
        pendingApproval(h, {
          approvalId: "apr-2",
          summary: { amount: { minor: 5, currency: "won" } },
        }),
      ).toThrow(RangeError);
    } finally {
      h.close();
    }
  });
});

async function issueAndDispatchDeny(h: Harness, reason: string | undefined) {
  const sha = sha256Hex("pay-invoice-vendor-a");
  const issueRes = await h.routes.request(
    "/tickets/issue",
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        approvalId: "apr-pay-1",
        action: "deny",
        payloadSha256: sha,
        policyEpoch: 1,
      }),
    },
    LOOPBACK_ENV,
  );
  expect(issueRes.status).toBe(201);
  const { ticket } = (await issueRes.json()) as { ticket: unknown };
  return h.routes.request(
    "/tickets/dispatch",
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ kind: "ticket", ticket, ...(reason !== undefined ? { reason } : {}) }),
    },
    LOOPBACK_ENV,
  );
}

describe("approval deny reason", () => {
  it("forwards a deny reason to the bot run as a rework instruction", async () => {
    const h = createHarness();
    try {
      const runtime = startRun(h, "run-pay-1");
      pendingApproval(h);
      const res = await issueAndDispatchDeny(h, "금액이 청구서와 달라요. 다시 확인해 주세요.");
      expect(res.status).toBe(200);
      const body = (await res.json()) as {
        domainEffect: string;
        reworkInstructionRecorded?: boolean;
      };
      expect(body.domainEffect).toBe("approval_denied");
      expect(body.reworkInstructionRecorded).toBe(true);
      const rework = runtime
        .listRunEvents("run-pay-1")
        .filter((e) => e.type === "run.rework_instruction");
      expect(rework).toHaveLength(1);
      expect(JSON.parse(rework[0]?.payloadJson ?? "{}")).toMatchObject({
        approvalId: "apr-pay-1",
        instruction: "금액이 청구서와 달라요. 다시 확인해 주세요.",
        source: "approval_deny",
        channel: "desktop",
      });
    } finally {
      h.close();
    }
  });

  it("denies without recording anything when no reason is given", async () => {
    const h = createHarness();
    try {
      const runtime = startRun(h, "run-pay-1");
      pendingApproval(h);
      const res = await issueAndDispatchDeny(h, undefined);
      expect(res.status).toBe(200);
      const body = (await res.json()) as { reworkInstructionRecorded?: boolean };
      expect(body.reworkInstructionRecorded).toBeUndefined();
      expect(
        runtime.listRunEvents("run-pay-1").some((e) => e.type === "run.rework_instruction"),
      ).toBe(false);
    } finally {
      h.close();
    }
  });

  it("scrubs secrets out of the reason before it reaches the run log", async () => {
    const h = createHarness();
    try {
      const runtime = startRun(h, "run-pay-1");
      pendingApproval(h);
      const res = await issueAndDispatchDeny(
        h,
        "use key sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789 instead",
      );
      expect(res.status).toBe(200);
      const event = runtime
        .listRunEvents("run-pay-1")
        .find((e) => e.type === "run.rework_instruction");
      expect(event?.payloadJson).not.toContain("sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789");
    } finally {
      h.close();
    }
  });
});

const FORM_BLOCK = {
  kind: "form",
  title: "가게 정보 넣어 줘",
  subtitle: "세 가지만 채워 주세요.",
  submitLabel: "보내기",
  targetFieldId: "name",
  fields: [
    { id: "name", label: "가게 이름", placeholder: "써니 베이커리", required: true },
    { id: "category", label: "분류", value: "음식 · 베이커리" },
    { id: "about", label: "소개" },
  ],
};

describe("GenUI blocks", () => {
  it("emits an AG-UI activity of type genui that both mobile mappers can read", async () => {
    const h = createHarness();
    try {
      const res = await post(h.genUi, "/bot-fin/genui", { runId: "run-1", block: FORM_BLOCK });
      expect(res.status).toBe(201);
      const created = (await res.json()) as {
        blockId: string;
        messageId: string;
        activityType: string;
        content: Record<string, unknown>;
      };
      expect(created.activityType).toBe("genui");
      expect(created.messageId).toBe(`genui:${created.blockId}`);

      const event = h.events.find((e) => e.type === "bot.genui_block");
      expect(event).toBeDefined();
      const agUi = mapBotEventToAgUiEvents(event as BotRealtimeEventType);
      const activity = agUi.find((e) => e.type === "ACTIVITY_SNAPSHOT");
      expect(activity).toMatchObject({
        type: "ACTIVITY_SNAPSHOT",
        activityType: "genui",
        messageId: `genui:${created.blockId}`,
        replace: true,
      });
      const content = (activity as { content: Record<string, unknown> }).content;
      // iOS GenUiActivityMapper: top-level kind/title/submitLabel/fields[{id,label,value,placeholder}]
      expect(content).toMatchObject({
        kind: "form",
        title: "가게 정보 넣어 줘",
        submitLabel: "보내기",
      });
      expect(content.fields).toEqual([
        { id: "name", label: "가게 이름", value: "", placeholder: "써니 베이커리", required: true },
        {
          id: "category",
          label: "분류",
          value: "음식 · 베이커리",
          placeholder: "",
          required: false,
        },
        { id: "about", label: "소개", value: "", placeholder: "", required: false },
      ]);
      // Android GenUiActivityMapper: componentType + payload.fields
      expect(content.componentType).toBe("form");
      expect((content.payload as { fields: unknown[] }).fields).toHaveLength(3);
    } finally {
      h.close();
    }
  });

  it("maps progress groups to iOS progress[{id,label,fraction}] and Android progressItems", async () => {
    const h = createHarness();
    try {
      const res = await post(h.genUi, "/bot-fin/genui", {
        block: {
          kind: "progress_group",
          title: "세 갈래로 나눠 맡겼습니다",
          progress: [
            { id: "p1", label: "소개 페이지", detail: "완료", fraction: 1 },
            { id: "p2", label: "상품 사진", fraction: 0.7 },
          ],
        },
      });
      expect(res.status).toBe(201);
      const { content } = (await res.json()) as { content: Record<string, unknown> };
      expect(content.progress).toEqual([
        { id: "p1", label: "소개 페이지", fraction: 1 },
        { id: "p2", label: "상품 사진", fraction: 0.7 },
      ]);
      expect((content.payload as { progressItems: unknown[] }).progressItems).toEqual([
        { label: "소개 페이지", detail: "완료", fraction: 1 },
        { label: "상품 사진", detail: "", fraction: 0.7 },
      ]);
    } finally {
      h.close();
    }
  });

  it("rejects blocks the mobile policy gate would degrade: forbidden kinds and approval-looking labels", async () => {
    const h = createHarness();
    try {
      for (const block of [
        { kind: "approval_button", title: "Approve payment" },
        { ...FORM_BLOCK, submitLabel: "승인" },
        { ...FORM_BLOCK, title: "AgentFlow 검증 요약" },
        { ...FORM_BLOCK, fields: [{ id: "a", label: "Confirm" }] },
        { kind: "form", title: "empty", fields: [] },
      ]) {
        const res = await post(h.genUi, "/bot-fin/genui", { block });
        expect(res.status).toBe(422);
      }
      expect(h.events.some((e) => e.type === "bot.genui_block")).toBe(false);
    } finally {
      h.close();
    }
  });

  it("only lets the desktop owner place a block on a bot's behalf", async () => {
    const h = createHarness();
    try {
      const res = await post(h.genUi, "/bot-fin/genui", { block: FORM_BLOCK }, OWNER);
      expect(res.status).toBe(403);
    } finally {
      h.close();
    }
  });

  it("turns a submitted form into one pending write_external approval with a verified summary", async () => {
    const h = createHarness();
    startRun(h, "run-9");
    try {
      const { blockId } = (await (
        await post(h.genUi, "/bot-fin/genui", { runId: "run-9", block: FORM_BLOCK })
      ).json()) as {
        blockId: string;
      };
      const values = {
        name: "써니 베이커리",
        category: "음식 · 베이커리",
        about: "매일 아침 굽는 빵",
      };
      const res = await post(h.genUi, `/bot-fin/genui/${blockId}/submit`, { values }, OWNER);
      expect(res.status).toBe(201);
      const submitted = (await res.json()) as {
        approvalId: string;
        cardId: string;
        runId: string;
        actionClass: string;
        payloadSha256: string;
      };
      expect(submitted.actionClass).toBe("write_external");
      expect(submitted.runId).toBe("run-9");
      expect(submitted.cardId).toBe(`apr:${submitted.approvalId}`);

      const row = h.db
        .prepare(
          "SELECT action_class, status, payload_sha256, run_id FROM bot_approvals WHERE approval_id = ?",
        )
        .get(submitted.approvalId) as {
        action_class: string;
        status: string;
        payload_sha256: string;
        run_id: string;
      };
      expect(row).toMatchObject({
        action_class: "write_external",
        status: "pending",
        run_id: "run-9",
      });
      expect(row.payload_sha256).toBe(submitted.payloadSha256);

      const approvals = (await (
        await h.routes.request("/approvals", undefined, LOOPBACK_ENV)
      ).json()) as {
        approvals: Array<{
          approvalId: string;
          summary: { tool?: string; target?: string; actionClass: string };
        }>;
      };
      expect(
        approvals.approvals.find((a) => a.approvalId === submitted.approvalId)?.summary,
      ).toMatchObject({
        tool: "genui.submit",
        target: "써니 베이커리",
        actionClass: "write_external",
      });

      const created = h.events.find((e) => e.type === "bot.approval_created");
      expect(created?.type === "bot.approval_created" && created.payload.actionClass).toBe(
        "write_external",
      );
      const lastGenUi = h.events.filter((e) => e.type === "bot.genui_block").at(-1);
      expect(lastGenUi?.type === "bot.genui_block" && lastGenUi.payload.status).toBe("submitted");

      const again = await post(h.genUi, `/bot-fin/genui/${blockId}/submit`, { values }, OWNER);
      expect(again.status).toBe(409);
      expect(
        (
          h.db
            .prepare("SELECT COUNT(*) AS n FROM bot_approvals WHERE action_id = ?")
            .get(`genui:${blockId}`) as { n: number }
        ).n,
      ).toBe(1);
    } finally {
      h.close();
    }
  });

  it("refuses unknown fields, missing required values, read-only sessions and an active E-Stop", async () => {
    const h = createHarness();
    startRun(h, "run-9");
    try {
      const { blockId } = (await (
        await post(h.genUi, "/bot-fin/genui", { runId: "run-9", block: FORM_BLOCK })
      ).json()) as { blockId: string };
      const path = `/bot-fin/genui/${blockId}/submit`;
      expect(
        (await post(h.genUi, path, { values: { name: "x", hacked: "y" } }, OWNER)).status,
      ).toBe(400);
      expect((await post(h.genUi, path, { values: { category: "x" } }, OWNER)).status).toBe(400);
      expect(
        (
          await post(
            h.genUi,
            path,
            { values: { name: "x" } },
            { id: "ro", scope: "mobile:readonly" },
          )
        ).status,
      ).toBe(403);
      expect(
        (await post(h.genUi, "/bot-fin/genui/nope/submit", { values: { name: "x" } }, OWNER))
          .status,
      ).toBe(404);

      await post(h.routes, "/estop", { active: true }, OWNER);
      const blocked = await post(h.genUi, path, { values: { name: "x" } }, OWNER);
      expect(blocked.status).toBe(409);
      expect(((await blocked.json()) as { error: { code: string } }).error.code).toBe("E_ESTOP");
      expect(
        (
          h.db
            .prepare("SELECT COUNT(*) AS n FROM bot_approvals WHERE action_id LIKE 'genui:%'")
            .get() as { n: number }
        ).n,
      ).toBe(0);
    } finally {
      h.close();
    }
  });

  it("lists open blocks and drops submitted ones", async () => {
    const h = createHarness();
    startRun(h, "run-9");
    try {
      const { blockId } = (await (
        await post(h.genUi, "/bot-fin/genui", { runId: "run-9", block: FORM_BLOCK })
      ).json()) as { blockId: string };
      const open = (await (
        await h.genUi.request("/bot-fin/genui", undefined, LOOPBACK_ENV)
      ).json()) as {
        blocks: Array<{ blockId: string }>;
      };
      expect(open.blocks.map((b) => b.blockId)).toEqual([blockId]);
      await post(h.genUi, `/bot-fin/genui/${blockId}/submit`, { values: { name: "써니" } }, OWNER);
      const after = (await (
        await h.genUi.request("/bot-fin/genui", undefined, LOOPBACK_ENV)
      ).json()) as { blocks: unknown[] };
      expect(after.blocks).toEqual([]);
    } finally {
      h.close();
    }
  });
});

describe("extractGenUiBlocks (bot output)", () => {
  it("reads fenced genui blocks, drops invalid ones, and leaves prose alone", () => {
    const output = [
      "세 가지만 채워 주세요.",
      "```genui",
      JSON.stringify(FORM_BLOCK),
      "```",
      "```genui",
      "{not json",
      "```",
      "```genui",
      JSON.stringify({ kind: "approval_button", title: "x" }),
      "```",
    ].join("\n");
    const blocks = extractGenUiBlocks(output);
    expect(blocks).toHaveLength(1);
    expect(blocks[0]?.kind).toBe("form");
  });
});
