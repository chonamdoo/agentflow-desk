import { generateKeyPairSync } from "node:crypto";
import { afterEach, describe, expect, it } from "vitest";
import { executeBotRunLive } from "../bots/runtime/bot-live-run";
import {
  collectPendingOwnerMessages,
  markOwnerMessagesDelivered,
} from "../bots/runtime/owner-messages";
import { REWORK_INSTRUCTION_EVENT } from "../bots/runtime/rework-instruction";
import {
  createHarness,
  type DeviceSigner,
  type Harness,
  LOOPBACK_ENV,
  OWNER,
  pendingApproval,
  post,
  removeHarnessDirs,
  sha256Hex,
  signerFor,
  startRun,
} from "./bots-mobile-gaps.harness";

afterEach(removeHarnessDirs);

const SHA = sha256Hex("pay-invoice-vendor-a");
const OTHER = { id: "mob-other", scope: "mobile:standard" as const };

interface Ticket {
  ticketId: string;
}

async function errorCode(res: Response) {
  return ((await res.json()) as { error: { code: string } }).error.code;
}

async function issueTicket(h: Harness, approvalId = "apr-pay-1", sha = SHA): Promise<Ticket> {
  const res = await post(
    h.routes,
    "/tickets/issue",
    { approvalId, action: "approve", payloadSha256: sha, policyEpoch: 1 },
    OWNER,
  );
  expect(res.status).toBe(201);
  return ((await res.json()) as { ticket: Ticket }).ticket;
}

async function challenge(h: Harness, ticketId: string, actor = OWNER) {
  const res = await post(h.routes, "/tickets/biometric-challenge", { ticketId }, actor);
  expect(res.status).toBe(200);
  return (await res.json()) as {
    biometricChallengeId: string;
    expiresAt: string;
    signingPayload: string;
  };
}

const dispatch = (h: Harness, body: Record<string, unknown>) =>
  post(h.routes, "/tickets/dispatch", { kind: "ticket", ...body }, OWNER);

const approvalStatus = (h: Harness) =>
  (
    h.db.prepare("SELECT status FROM bot_approvals WHERE approval_id = 'apr-pay-1'").get() as {
      status: string;
    }
  ).status;

function financialSetup() {
  const h = createHarness();
  const phone = h.registerDevice(OWNER.id);
  startRun(h, "run-pay-1");
  pendingApproval(h);
  return { h, phone };
}

describe("mobile approval of a financial action needs a biometric signature", () => {
  it("passes with a valid signature over the issued payload, and the payload has the documented shape", async () => {
    const { h, phone } = financialSetup();
    try {
      const ticket = await issueTicket(h);
      const ch = await challenge(h, ticket.ticketId);
      expect(ch.signingPayload).toBe(
        `agentflow-bio-v1\n${ch.biometricChallengeId}\nticket:${ticket.ticketId}\n${SHA}`,
      );
      const res = await dispatch(h, {
        ticket,
        biometricChallengeId: ch.biometricChallengeId,
        biometricSignature: phone.sign(ch.signingPayload),
      });
      expect(res.status).toBe(200);
      expect(approvalStatus(h)).toBe("approved");
    } finally {
      h.close();
    }
  });

  it("refuses a forged boolean, with or without a valid challenge, and nothing changes", async () => {
    const { h } = financialSetup();
    try {
      const ticket = await issueTicket(h);
      const bare = await dispatch(h, { ticket, biometricVerified: true });
      expect(bare.status).toBe(403);
      expect(await errorCode(bare)).toBe("biometric_required");

      const ch = await challenge(h, (await issueTicket(h)).ticketId);
      const noSignature = await dispatch(h, {
        ticket,
        biometricVerified: true,
        biometricChallengeId: ch.biometricChallengeId,
      });
      expect(noSignature.status).toBe(403);
      expect(await errorCode(noSignature)).toBe("biometric_required");
      expect(approvalStatus(h)).toBe("pending");
    } finally {
      h.close();
    }
  });

  it("refuses a signature made by another key, and by a signer that signed the wrong bytes", async () => {
    const { h, phone } = financialSetup();
    try {
      const attacker: DeviceSigner = signerFor(
        generateKeyPairSync("ec", { namedCurve: "prime256v1" }).privateKey,
      );
      const ticket = await issueTicket(h);
      const ch = await challenge(h, ticket.ticketId);
      const forged = await dispatch(h, {
        ticket,
        biometricChallengeId: ch.biometricChallengeId,
        biometricSignature: attacker.sign(ch.signingPayload),
      });
      expect(forged.status).toBe(403);
      expect(await errorCode(forged)).toBe("biometric_required");

      const ch2 = await challenge(h, ticket.ticketId);
      const wrongBytes = await dispatch(h, {
        ticket,
        biometricChallengeId: ch2.biometricChallengeId,
        biometricSignature: phone.sign(`${ch2.signingPayload}\nextra`),
      });
      expect(wrongBytes.status).toBe(403);
      expect(approvalStatus(h)).toBe("pending");
    } finally {
      h.close();
    }
  });

  it("burns a challenge on first use, so a replay with a valid signature is refused", async () => {
    const { h, phone } = financialSetup();
    try {
      const attacker = signerFor(
        generateKeyPairSync("ec", { namedCurve: "prime256v1" }).privateKey,
      );
      const ticket = await issueTicket(h);
      const ch = await challenge(h, ticket.ticketId);
      const body = {
        ticket,
        biometricChallengeId: ch.biometricChallengeId,
      };
      expect(
        (await dispatch(h, { ...body, biometricSignature: attacker.sign(ch.signingPayload) }))
          .status,
      ).toBe(403);
      const replay = await dispatch(h, {
        ...body,
        biometricSignature: phone.sign(ch.signingPayload),
      });
      expect(replay.status).toBe(403);
      expect(approvalStatus(h)).toBe("pending");
    } finally {
      h.close();
    }
  });

  it("binds a challenge to the device and to the ticket", async () => {
    const { h, phone } = financialSetup();
    try {
      h.registerDevice(OTHER.id);
      const ticket = await issueTicket(h);
      const foreign = await post(
        h.routes,
        "/tickets/biometric-challenge",
        { ticketId: ticket.ticketId },
        OTHER,
      );
      expect(foreign.status).toBe(404);

      const second = await issueTicket(h);
      const forSecond = await challenge(h, second.ticketId);
      const crossed = await dispatch(h, {
        ticket,
        biometricChallengeId: forSecond.biometricChallengeId,
        biometricSignature: phone.sign(forSecond.signingPayload),
      });
      expect(crossed.status).toBe(403);
      expect(approvalStatus(h)).toBe("pending");
    } finally {
      h.close();
    }
  });

  it("issues challenges to paired phones with a registered key only", async () => {
    const h = createHarness();
    try {
      startRun(h, "run-pay-1");
      pendingApproval(h);
      const ticket = await issueTicket(h);
      const noKey = await post(
        h.routes,
        "/tickets/biometric-challenge",
        { ticketId: ticket.ticketId },
        OWNER,
      );
      expect(noKey.status).toBe(403);
      expect(await errorCode(noKey)).toBe("biometric_key_missing");

      const desktop = await post(h.routes, "/tickets/biometric-challenge", {
        ticketId: ticket.ticketId,
      });
      expect(desktop.status).toBe(409);
      h.registerDevice(OWNER.id);
      expect((await post(h.routes, "/tickets/biometric-challenge", {}, OWNER)).status).toBe(400);
    } finally {
      h.close();
    }
  });

  it("no longer asks for a biometric flag just to issue a ticket", async () => {
    const h = createHarness();
    try {
      startRun(h, "run-pay-1");
      pendingApproval(h);
      expect((await issueTicket(h)).ticketId).toBeTruthy();
    } finally {
      h.close();
    }
  });
});

describe("mobile E-Stop release needs a biometric signature", () => {
  async function engage(h: Harness) {
    expect(
      (await post(h.routes, "/estop", { active: true, reason: "emergency" }, OWNER)).status,
    ).toBe(200);
  }
  async function releaseChallenge(h: Harness, actor = OWNER) {
    const res = await post(h.routes, "/estop/release-challenge", {}, actor);
    expect(res.status).toBe(200);
    return (await res.json()) as { biometricChallengeId: string; signingPayload: string };
  }
  const release = (h: Harness, body: Record<string, unknown>, actor = OWNER) =>
    post(h.routes, "/estop", { active: false, ...body }, actor);

  it("keeps a plain mobile release refused, and ignores a bare biometric boolean", async () => {
    const h = createHarness();
    try {
      await engage(h);
      const plain = await release(h, {});
      expect(plain.status).toBe(403);
      expect(await errorCode(plain)).toBe("desktop_owner_required");
      expect((await release(h, { biometricVerified: true })).status).toBe(400);
      expect(h.botStore.getBot("bot-fin")?.state).toBe("estopped");
    } finally {
      h.close();
    }
  });

  it("releases with a valid signature and records the mobile_biometric channel", async () => {
    const h = createHarness();
    try {
      const phone = h.registerDevice(OWNER.id);
      await engage(h);
      const ch = await releaseChallenge(h);
      expect(ch.signingPayload).toMatch(
        new RegExp(`^agentflow-bio-v1\\n${ch.biometricChallengeId}\\nestop-release:\\d+\\n-$`),
      );
      const res = await release(h, {
        biometricChallengeId: ch.biometricChallengeId,
        biometricSignature: phone.sign(ch.signingPayload),
      });
      expect(res.status).toBe(200);
      expect(await res.json()).toMatchObject({
        estop: false,
        channel: "mobile_biometric",
        actorKind: "mobile_owner",
      });
      expect(h.botStore.getBot("bot-fin")?.state).toBe("paused");
      expect(
        (
          h.db.prepare("SELECT value FROM desk_flags WHERE key = 'estop_last_cleared'").get() as {
            value: string;
          }
        ).value,
      ).toBe("mobile_biometric:mob-owner-1");

      const replay = await release(h, {
        biometricChallengeId: ch.biometricChallengeId,
        biometricSignature: phone.sign(ch.signingPayload),
      });
      expect(replay.status).toBe(403);
    } finally {
      h.close();
    }
  });

  it("refuses a challenge without a signature, a signature by another key, and another device's challenge", async () => {
    const h = createHarness();
    try {
      const phone = h.registerDevice(OWNER.id);
      h.registerDevice(OTHER.id);
      await engage(h);
      const ch = await releaseChallenge(h);

      const unsigned = await release(h, { biometricChallengeId: ch.biometricChallengeId });
      expect(unsigned.status).toBe(403);
      expect(await errorCode(unsigned)).toBe("biometric_verification_required");

      const attacker = signerFor(
        generateKeyPairSync("ec", { namedCurve: "prime256v1" }).privateKey,
      );
      const forged = await release(h, {
        biometricChallengeId: ch.biometricChallengeId,
        biometricSignature: attacker.sign(ch.signingPayload),
      });
      expect(forged.status).toBe(403);
      expect(await errorCode(forged)).toBe("biometric_required");

      const ch2 = await releaseChallenge(h);
      const stolen = await release(
        h,
        {
          biometricChallengeId: ch2.biometricChallengeId,
          biometricSignature: phone.sign(ch2.signingPayload),
        },
        OTHER,
      );
      expect(stolen.status).toBe(403);
      expect(await errorCode(stolen)).toBe("release_challenge_invalid");
      expect(h.botStore.getBot("bot-fin")?.state).toBe("estopped");
    } finally {
      h.close();
    }
  });

  it("only issues release challenges to keyed, standard-scope phones while an E-Stop is engaged", async () => {
    const h = createHarness();
    try {
      const idle = await post(h.routes, "/estop/release-challenge", {}, OWNER);
      expect(idle.status).toBe(409);
      expect(await errorCode(idle)).toBe("estop_not_active");
      await engage(h);
      const noKey = await post(h.routes, "/estop/release-challenge", {}, OWNER);
      expect(noKey.status).toBe(403);
      expect(await errorCode(noKey)).toBe("biometric_key_missing");
      const ro = { id: "mob-ro-1", scope: "mobile:readonly" as const };
      expect((await post(h.routes, "/estop/release-challenge", {}, ro)).status).toBe(403);
      expect((await post(h.routes, "/estop/release-challenge", {})).status).toBe(409);
    } finally {
      h.close();
    }
  });
});

describe("owner messages stay out of the step input digest", () => {
  it("a deny that lands during an in-flight llm_turn does not fail the run", async () => {
    const h = createHarness();
    try {
      let release: () => void = () => {};
      const gate = new Promise<void>((resolve) => {
        release = resolve;
      });
      let started: () => void = () => {};
      const running = new Promise<void>((resolve) => {
        started = resolve;
      });
      const live = executeBotRunLive({
        db: h.db,
        botId: "bot-fin",
        prompt: "Reconcile the vendor invoices",
        actorId: "local-human",
        runId: "run-live-1",
        modelExecutor: {
          execute: async () => {
            started();
            await gate;
            return "Reconciled 12 invoices.";
          },
        },
      });
      await running;

      pendingApproval(h, { runId: "run-live-1" });
      const issued = await h.routes.request(
        "/tickets/issue",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            approvalId: "apr-pay-1",
            action: "deny",
            payloadSha256: SHA,
            policyEpoch: 1,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(issued.status).toBe(201);
      const { ticket } = (await issued.json()) as { ticket: unknown };
      const denied = await h.routes.request(
        "/tickets/dispatch",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ kind: "ticket", ticket, reason: "금액이 달라요" }),
        },
        LOOPBACK_ENV,
      );
      expect(denied.status).toBe(200);
      expect(await denied.json()).toMatchObject({ reworkInstructionRecorded: true });

      release();
      const result = await live;
      expect(result.ok).toBe(true);
      if (result.ok) expect(result.run.state).toBe("DONE");
    } finally {
      h.close();
    }
  });

  it("delivers each owner message once, as its own message, and never inside run.prompt", async () => {
    const h = createHarness();
    try {
      const runtime = startRun(h, "run-msg-1");
      runtime.appendEvent("run-msg-1", REWORK_INSTRUCTION_EVENT, { instruction: "다시 계산해 줘" });
      const first = collectPendingOwnerMessages(runtime, "run-msg-1");
      expect(first.messages).toEqual(["[Owner rework instruction]\n다시 계산해 줘"]);
      markOwnerMessagesDelivered(runtime, "run-msg-1", first);
      expect(collectPendingOwnerMessages(runtime, "run-msg-1").messages).toEqual([]);

      runtime.appendEvent("run-msg-1", REWORK_INSTRUCTION_EVENT, { instruction: "표로 정리" });
      expect(collectPendingOwnerMessages(runtime, "run-msg-1").messages).toEqual([
        "[Owner rework instruction]\n표로 정리",
      ]);
    } finally {
      h.close();
    }
  });
});
