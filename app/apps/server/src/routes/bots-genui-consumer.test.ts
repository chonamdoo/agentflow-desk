import { afterEach, describe, expect, it, vi } from "vitest";
import { type BotModelExecutor, executeBotRunLive } from "../bots/runtime/bot-live-run";
import { BotRunRuntime } from "../bots/runtime/run-fsm";
import { setRequestMobileSession } from "../network/ingress";
import {
  createHarness,
  type Harness,
  LOOPBACK_ENV,
  OWNER,
  pendingApproval,
  post,
  removeHarnessDirs,
  sha256Hex,
} from "./bots-mobile-gaps.harness";

afterEach(removeHarnessDirs);

function startRunningRun(h: Harness, runId: string): void {
  const runtime = new BotRunRuntime(h.db, {
    vault: { get: () => null },
    now: () => Date.now(),
    skipSchemaInit: true,
    approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
  });
  runtime.createRun({
    runId,
    botId: "bot-fin",
    domain: "custom",
    chainId: `chain-${runId}`,
    rootPrincipal: "owner",
  });
  runtime.transitionRun(runId, "RUNNING");
}

const FORM = {
  kind: "form",
  title: "가게 정보 넣어 줘",
  targetFieldId: "name",
  fields: [
    { id: "name", label: "가게 이름", required: true },
    { id: "about", label: "소개" },
  ],
};

async function placeAndSubmit(h: Harness, runId: string, values: Record<string, string>) {
  const { blockId } = (await (
    await post(h.genUi, "/bot-fin/genui", { runId, block: FORM })
  ).json()) as { blockId: string };
  const res = await post(h.genUi, `/bot-fin/genui/${blockId}/submit`, { values }, OWNER);
  expect(res.status).toBe(201);
  const submitted = (await res.json()) as {
    approvalId: string;
    payloadSha256: string;
    policyEpoch: number;
  };
  return { blockId, ...submitted };
}

async function approveOnDesktop(
  h: Harness,
  approval: { approvalId: string; payloadSha256: string; policyEpoch: number },
) {
  const issued = await h.routes.request(
    "/tickets/issue",
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        approvalId: approval.approvalId,
        action: "approve",
        payloadSha256: approval.payloadSha256,
        policyEpoch: approval.policyEpoch,
      }),
    },
    LOOPBACK_ENV,
  );
  expect(issued.status).toBe(201);
  const { ticket } = (await issued.json()) as { ticket: unknown };
  return h.routes.request(
    "/tickets/dispatch",
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ kind: "ticket", ticket }),
    },
    LOOPBACK_ENV,
  );
}

const events = (h: Harness, runId: string) =>
  h.db
    .prepare("SELECT type, payload_json FROM bot_run_events WHERE run_id = ? ORDER BY seq")
    .all(runId) as Array<{ type: string; payload_json: string }>;

const TURN_ONE_OUTPUT = ["가게 정보가 필요해요.", "```genui", JSON.stringify(FORM), "```"].join(
  "\n",
);

interface SeenTurn {
  prompt: string;
  ownerMessages?: readonly string[];
}

function scriptedExecutor(outputs: string[]) {
  const seen: SeenTurn[] = [];
  const executor: BotModelExecutor = {
    execute: async (req) => {
      seen.push({ prompt: req.prompt, ownerMessages: req.ownerMessages });
      return outputs.shift() ?? "done";
    },
  };
  return { seen, executor };
}

async function runFirstTurn(h: Harness, executor: BotModelExecutor, runId: string) {
  const result = await executeBotRunLive({
    db: h.db,
    botId: "bot-fin",
    prompt: "Set up my shop page",
    actorId: "local-human",
    runId,
    vault: h.botPlatform.ports.vault,
    modelExecutor: executor,
  });
  expect(result.ok).toBe(true);
  return result;
}

const runState = (h: Harness, runId: string) =>
  (h.db.prepare("SELECT state FROM bot_runs WHERE run_id = ?").get(runId) as { state: string })
    .state;

async function openBlockId(h: Harness): Promise<string> {
  const res = await h.genUi.request("/bot-fin/genui", undefined, LOOPBACK_ENV);
  const { blocks } = (await res.json()) as { blocks: Array<{ blockId: string }> };
  expect(blocks).toHaveLength(1);
  return blocks[0]?.blockId ?? "";
}

describe("owner input reaches the bot through the real flow", () => {
  it("a run that shows a form waits, then a submitted and approved form gives it a next turn that reads the values", async () => {
    const turns = scriptedExecutor([TURN_ONE_OUTPUT, "Saved your shop details."]);
    const h = createHarness({ ownerInputExecutor: turns.executor });
    try {
      const first = await runFirstTurn(h, turns.executor, "run-ui-1");
      if (first.ok) expect(first.run.state).toBe("WAITING_APPROVAL");
      expect(runState(h, "run-ui-1")).toBe("WAITING_APPROVAL");

      const blockId = await openBlockId(h);
      const submit = await post(
        h.genUi,
        `/bot-fin/genui/${blockId}/submit`,
        { values: { name: "써니 베이커리", about: "매일 아침 굽는 빵" } },
        OWNER,
      );
      expect(submit.status).toBe(201);
      const submitted = (await submit.json()) as {
        approvalId: string;
        payloadSha256: string;
        policyEpoch: number;
      };
      expect(runState(h, "run-ui-1")).toBe("WAITING_APPROVAL");

      const res = await approveOnDesktop(h, submitted);
      expect(res.status).toBe(200);
      expect(await res.json()).toMatchObject({ genUiSubmissionDelivered: true });

      await vi.waitFor(() => expect(runState(h, "run-ui-1")).toBe("DONE"));
      expect(turns.seen).toHaveLength(2);
      expect(turns.seen[1]?.prompt).toBe("Set up my shop page");
      expect(turns.seen[1]?.ownerMessages).toHaveLength(1);
      expect(turns.seen[1]?.ownerMessages?.[0]).toContain("[Owner form submission");
      expect(turns.seen[1]?.ownerMessages?.[0]).toContain("- name: 써니 베이커리");
      expect(turns.seen[0]?.ownerMessages).toBeUndefined();
      expect(
        (
          h.db
            .prepare("SELECT status FROM bot_approvals WHERE approval_id = ?")
            .get(submitted.approvalId) as { status: string }
        ).status,
      ).toBe("consumed");
    } finally {
      h.close();
    }
  });

  it("a denied approval with a reason gives a waiting run a next turn that reads the reason", async () => {
    const turns = scriptedExecutor([TURN_ONE_OUTPUT, "Redone with the new amount."]);
    const h = createHarness({ ownerInputExecutor: turns.executor });
    try {
      await runFirstTurn(h, turns.executor, "run-ui-4");
      expect(runState(h, "run-ui-4")).toBe("WAITING_APPROVAL");
      pendingApproval(h, { runId: "run-ui-4" });

      const issued = await post(h.routes, "/tickets/issue", {
        approvalId: "apr-pay-1",
        action: "deny",
        payloadSha256: sha256Hex("pay-invoice-vendor-a"),
        policyEpoch: 1,
      });
      expect(issued.status).toBe(201);
      const { ticket } = (await issued.json()) as { ticket: unknown };
      const denied = await post(h.routes, "/tickets/dispatch", {
        kind: "ticket",
        ticket,
        reason: "금액이 달라요",
      });
      expect(denied.status).toBe(200);
      expect(await denied.json()).toMatchObject({ reworkInstructionRecorded: true });

      await vi.waitFor(() => expect(runState(h, "run-ui-4")).toBe("DONE"));
      expect(turns.seen).toHaveLength(2);
      expect(turns.seen[1]?.prompt).toBe("Set up my shop page");
      expect(turns.seen[1]?.ownerMessages).toEqual(["[Owner rework instruction]\n금액이 달라요"]);
    } finally {
      h.close();
    }
  });

  it("a run that only showed information (no form) finishes instead of waiting", async () => {
    const turns = scriptedExecutor([
      [
        "진행 상황",
        "```genui",
        JSON.stringify({
          kind: "progress_group",
          title: "진행",
          progress: [{ id: "p", label: "소개", fraction: 0.5 }],
        }),
        "```",
      ].join("\n"),
    ]);
    const h = createHarness();
    try {
      await runFirstTurn(h, turns.executor, "run-ui-5");
      expect(runState(h, "run-ui-5")).toBe("DONE");
    } finally {
      h.close();
    }
  });

  it("refuses a submit once the run has finished", async () => {
    const turns = scriptedExecutor([TURN_ONE_OUTPUT]);
    const h = createHarness();
    try {
      await runFirstTurn(h, turns.executor, "run-ui-6");
      const blockId = await openBlockId(h);
      h.db.prepare("UPDATE bot_runs SET state = 'CANCELLED' WHERE run_id = 'run-ui-6'").run();
      const res = await post(
        h.genUi,
        `/bot-fin/genui/${blockId}/submit`,
        { values: { name: "x" } },
        OWNER,
      );
      expect(res.status).toBe(409);
      expect(((await res.json()) as { error: { code: string } }).error.code).toBe("run_not_active");
      expect(
        (h.db.prepare("SELECT COUNT(*) AS n FROM bot_approvals").get() as { n: number }).n,
      ).toBe(0);
    } finally {
      h.close();
    }
  });
});

describe("GenUI approval consumer", () => {
  it("delivers nothing when the stored values no longer match the approved hash", async () => {
    const h = createHarness();
    try {
      startRunningRun(h, "run-ui-2");
      const submitted = await placeAndSubmit(h, "run-ui-2", { name: "써니 베이커리" });
      h.db
        .prepare("UPDATE bot_genui_blocks SET submitted_values_json = ? WHERE block_id = ?")
        .run(JSON.stringify({ name: "다른 가게" }), submitted.blockId);
      const res = await approveOnDesktop(h, submitted);
      expect(res.status).toBe(200);
      expect(await res.json()).not.toHaveProperty("genUiSubmissionDelivered");
      expect(events(h, "run-ui-2").some((e) => e.type === "run.genui_submission")).toBe(false);
      expect(
        (
          h.db
            .prepare("SELECT status FROM bot_approvals WHERE approval_id = ?")
            .get(submitted.approvalId) as { status: string }
        ).status,
      ).toBe("approved");
    } finally {
      h.close();
    }
  });
});

describe("GenUI submission hygiene", () => {
  it("refuses a submit when the block has no run, and creates no approval", async () => {
    const h = createHarness();
    try {
      const { blockId } = (await (
        await post(h.genUi, "/bot-fin/genui", { block: FORM })
      ).json()) as { blockId: string };
      const res = await post(
        h.genUi,
        `/bot-fin/genui/${blockId}/submit`,
        { values: { name: "x" } },
        OWNER,
      );
      expect(res.status).toBe(409);
      expect(((await res.json()) as { error: { code: string } }).error.code).toBe(
        "block_has_no_run",
      );
      expect(
        (h.db.prepare("SELECT COUNT(*) AS n FROM bot_approvals").get() as { n: number }).n,
      ).toBe(0);
    } finally {
      h.close();
    }
  });

  it("stores and hashes the redacted values, and keeps them from read-only phones", async () => {
    const h = createHarness();
    try {
      const secret = "sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789";
      startRunningRun(h, "run-ui-3");
      const submitted = await placeAndSubmit(h, "run-ui-3", { name: "써니", about: secret });
      const stored = (
        h.db
          .prepare("SELECT submitted_values_json FROM bot_genui_blocks WHERE block_id = ?")
          .get(submitted.blockId) as { submitted_values_json: string }
      ).submitted_values_json;
      expect(stored).not.toContain(secret);

      const owner = (await (
        await h.genUi.request(`/bot-fin/genui/${submitted.blockId}`, undefined, LOOPBACK_ENV)
      ).json()) as { submittedValues?: unknown };
      expect(owner.submittedValues).toBeDefined();

      const roRequest = new Request(`http://127.0.0.1/bot-fin/genui/${submitted.blockId}`);
      setRequestMobileSession(roRequest, { id: "ro-1", scope: "mobile:readonly" });
      const ro = await h.genUi.request(roRequest, undefined, {
        incoming: { socket: { remoteAddress: "100.64.0.9" } },
      });
      expect(ro.status).toBe(200);
      expect(await ro.json()).not.toHaveProperty("submittedValues");
    } finally {
      h.close();
    }
  });

  it("rejects forms that ask for a password, card number, code or other secret", async () => {
    const h = createHarness();
    try {
      for (const label of ["비밀번호", "Password", "카드 번호", "API key", "OTP", "CVV"]) {
        const res = await post(h.genUi, "/bot-fin/genui", {
          runId: "run-1",
          block: { kind: "form", title: "Login", fields: [{ id: "f1", label }] },
        });
        expect(res.status, label).toBe(422);
      }
      const ok = await post(h.genUi, "/bot-fin/genui", {
        runId: "run-1",
        block: { kind: "form", title: "Shop", fields: [{ id: "f1", label: "가게 이름" }] },
      });
      expect(ok.status).toBe(201);
    } finally {
      h.close();
    }
  });
});
