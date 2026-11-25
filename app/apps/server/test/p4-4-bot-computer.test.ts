import { createHash } from "node:crypto";
import { resolve } from "node:path";
import { describe, expect, it, vi } from "vitest";
import {
  runLintBotWalls,
  scanLockfileForWallViolations,
  scanPackageJsonForWallViolations,
  scanSourceForWallViolations,
} from "../../../scripts/lint-bot-walls.mjs";
import {
  assertBotToolsExcludeControlTransfer,
  type BotOperation,
  ControlNotHeldError,
  InputArbiter,
} from "../src/bots/computer/input-arbiter";
import {
  type ApprovalConsumePort,
  type BrowserCommittedState,
  type BrowserMainPort,
  buildAtRestVaultAad,
  type CommitGatePort,
  type CommitTicket,
  type CredentialFillRequest,
  computeElementSha256,
  computeFillActionHash,
  computeSubmitPayloadSha256,
  type DomTargetDescriptor,
  OpaqueCredentialFillCoordinator,
  OpaqueFillError,
  OpaqueLeakRedactor,
  type PolicyPort,
  type SubmitDomContext,
  TrustedMainOpaqueFillExecutor,
  VAULT_MAGIC,
  type VaultAadBinding,
  type VaultPort,
  type VaultUseClaimContext,
  type VaultUsesPort,
} from "../src/bots/computer/opaque-fill";
import {
  formatTakeoverPushMessage,
  TakeoverController,
  TakeoverTransitionError,
} from "../src/bots/computer/takeover-fsm";
import {
  assertNoWallBypassTools,
  detectWall,
  extractSiteEtld1,
  isSolverDomain,
  WALL_SIGNATURES_SHA256,
  WALL_SIGNATURES_VERSION,
  type WallObservation,
} from "../src/bots/computer/wall-detector";

function makeTarget(overrides: Partial<DomTargetDescriptor> = {}): DomTargetDescriptor {
  return {
    backendNodeId: 42,
    tag: "input",
    type: "password",
    name: "passwd",
    id: "login-password",
    autocomplete: "current-password",
    frameOrigin: "https://app.example.com",
    formActionOrigin: "https://app.example.com",
    domPath: "html>body>form#login>input#login-password",
    visible: true,
    fieldLabel: "Password",
    boundingBox: { x: 2, y: 2, width: 4, height: 2 },
    ...overrides,
  };
}

function makeFillRequest(overrides: Partial<CredentialFillRequest> = {}): CredentialFillRequest {
  return {
    botId: "bot_1",
    runId: "run_1",
    sessionId: "sess_1",
    credentialId: "cred_login",
    useId: "use_001",
    fieldHint: "#login-password",
    allowedOrigins: ["https://app.example.com"],
    hostId: "host_mac_1",
    ownerId: "owner_alice",
    purpose: "credential_fill",
    approvalId: "appr_1",
    ...overrides,
  };
}

function makeFillHarness(
  options: {
    secret?: string;
    committedState?: BrowserCommittedState;
    target?: DomTargetDescriptor | null;
    submitContext?: SubmitDomContext | null;
    mutateBeforeLock?: () => void;
    onBeforePolicy?: () => void;
    onBeforeClaim?: () => void;
    failOnApprovalConsume?: boolean;
    failOnDecrypt?: boolean;
    failOnInsert?: boolean;
    failOnMarkFilled?: boolean;
    failOnMarkUncertain?: boolean;
    failOnResumeScriptOnce?: boolean;
    failOnDispatch?: boolean;
    failOnClickSubmit?: boolean;
    failOnSettle?: boolean;
    postSubmitState?: BrowserCommittedState;
    policyDecision?: "allow" | "ask" | "deny";
    policyEpoch?: number;
    skipBootRecovery?: boolean;
  } = {},
) {
  const secretText = options.secret ?? "S3cr3t!Pass/+=&99";
  let now = 1_700_000_000_000;
  let currentEpoch = options.policyEpoch ?? 3;
  const arbiter = new InputArbiter({ clock: () => now });
  const takeover = new TakeoverController({ arbiter, clock: () => now });
  if (!options.skipBootRecovery) {
    takeover.recoverToAutonomous();
  }
  const redactor = new OpaqueLeakRedactor();

  let state: BrowserCommittedState = options.committedState ?? {
    committedUrl: "https://app.example.com/login",
    tlsValid: true,
    navigationInProgress: false,
    frameOrigin: "https://app.example.com",
    isTopLevel: true,
  };
  let target: DomTargetDescriptor | null =
    options.target === undefined ? makeTarget() : options.target;
  let submitCtx: SubmitDomContext | null = options.submitContext ?? null;

  const events: string[] = [];
  const claimedUses = new Map<string, VaultUseClaimContext>();
  const uncertainUses = new Map<string, string>();
  const filledUses = new Set<string>();
  const capturedAads: Buffer[] = [];
  const capturedBindings: VaultAadBinding[] = [];
  const issuedPlaintexts: Buffer[] = [];
  let claimCount = 0;
  let scriptDisabled = false;
  let resumeThrowRemaining = options.failOnResumeScriptOnce ? 1 : 0;
  let scriptDisabledDuringSubmitClick: boolean | null = null;
  let issuedTicket: CommitTicket | null = null;

  const policy: PolicyPort = {
    getPolicyEpoch: vi.fn(async (_botId: string) => currentEpoch),
    decideCredentialFill: vi.fn(async () => {
      options.onBeforePolicy?.();
      return {
        decision: options.policyDecision ?? "allow",
      };
    }),
  };

  const browser: BrowserMainPort = {
    getCommittedState: vi.fn(async () => ({ ...state })),
    resolveTarget: vi.fn(async () => (target ? { ...target } : null)),
    readSubmitContext: vi.fn(async () => (submitCtx ? { ...submitCtx } : null)),
    setScriptExecutionDisabled: vi.fn(async (disabled: boolean) => {
      if (!disabled && resumeThrowRemaining > 0) {
        resumeThrowRemaining -= 1;
        throw new Error("Simulated script resume failure");
      }
      scriptDisabled = disabled;
      events.push(disabled ? "script:paused" : "script:resumed");
      if (disabled && options.mutateBeforeLock) {
        options.mutateBeforeLock();
      }
    }),
    dispatchInputAndChange: vi.fn(async () => {
      events.push("dispatch:input_change");
      if (options.failOnDispatch) {
        throw new Error("Simulated dispatch error");
      }
    }),
    clickSubmit: vi.fn(async () => {
      scriptDisabledDuringSubmitClick = scriptDisabled;
      events.push("submit:clicked");
      if (options.failOnClickSubmit) {
        throw new Error("Simulated click submit crash");
      }
      if (options.postSubmitState) {
        state = { ...options.postSubmitState };
      }
    }),
    waitForPostSubmitSettle: vi.fn(async () => {
      if (options.failOnSettle) {
        throw new Error("Simulated settle timeout");
      }
      return { ...state };
    }),
  };

  const commitGate: CommitGatePort = {
    issueOrVerifyFillTicket: vi.fn(async (p) => {
      issuedTicket = {
        actionId: "act_1",
        botId: p.botId,
        runId: p.runId,
        origin: p.origin,
        urlSha256: p.urlSha256,
        elementSha256: p.elementSha256,
        credentialId: p.credentialId,
        payloadSha256: createHash("sha256").update(p.elementSha256).digest("hex"),
        policyEpoch: p.policyEpoch,
        expiresAt: now + 60_000,
      };
      return { ok: true as const, ticket: issuedTicket };
    }),
    verifySubmitTicket: vi.fn(async (p) => {
      return (
        p.ticket.origin === p.origin &&
        p.ticket.urlSha256 === p.urlSha256 &&
        p.ticket.elementSha256 === p.elementSha256 &&
        p.ticket.payloadSha256 === p.payloadSha256 &&
        p.ticket.policyEpoch === p.policyEpoch
      );
    }),
  };

  const approvalConsume: ApprovalConsumePort = {
    consumeFillApproval: vi.fn(async () => !options.failOnApprovalConsume),
  };

  const vaultUses: VaultUsesPort = {
    claim: vi.fn(async (useId: string, ctx: VaultUseClaimContext) => {
      options.onBeforeClaim?.();
      claimCount += 1;
      if (claimedUses.has(useId)) {
        return false;
      }
      claimedUses.set(useId, ctx);
      return true;
    }),
    markFilled: vi.fn(async (useId: string) => {
      if (options.failOnMarkFilled) {
        throw new Error("Simulated DB write failure on markFilled");
      }
      filledUses.add(useId);
    }),
    markUncertain: vi.fn(async (useId: string, reason: string) => {
      if (options.failOnMarkUncertain) {
        throw new Error("Simulated DB outage on markUncertain");
      }
      uncertainUses.set(useId, reason);
    }),
  };

  const vault: VaultPort = {
    decrypt: vi.fn(async (_credentialId: string, aad: Buffer, binding: VaultAadBinding) => {
      capturedAads.push(Buffer.from(aad));
      capturedBindings.push({ ...binding });
      if (options.failOnDecrypt) {
        throw new Error("Simulated crash during decrypt");
      }
      const buf = Buffer.from(secretText, "utf8");
      issuedPlaintexts.push(buf);
      return buf;
    }),
  };

  const focusAndInsertText = vi.fn(async (_nodeId: number, plaintext: Buffer) => {
    events.push(`insert:${plaintext.length}`);
    if (options.failOnInsert) {
      throw new Error("Simulated renderer crash during insert");
    }
  });

  const fillExecutor = new TrustedMainOpaqueFillExecutor({
    vault,
    focusAndInsertText,
  });

  const coordinator = new OpaqueCredentialFillCoordinator({
    arbiter,
    takeover,
    policy,
    browser,
    commitGate,
    approvalConsume,
    vaultUses,
    fillExecutor,
    redactor,
  });

  return {
    secretText,
    arbiter,
    takeover,
    redactor,
    coordinator,
    events,
    policy,
    browser,
    commitGate,
    approvalConsume,
    vaultUses,
    vault,
    focusAndInsertText,
    fillExecutor,
    claimedUses,
    capturedAads,
    capturedBindings,
    issuedPlaintexts,
    uncertainUses,
    filledUses,
    getClaimCount: () => claimCount,
    isScriptDisabled: () => scriptDisabled,
    wasScriptDisabledDuringSubmitClick: () => scriptDisabledDuringSubmitClick,
    setPolicyEpoch: (epoch: number) => {
      currentEpoch = epoch;
    },
    setState: (next: BrowserCommittedState) => {
      state = next;
    },
    setTarget: (next: DomTargetDescriptor | null) => {
      target = next;
    },
    setSubmitContext: (next: SubmitDomContext | null) => {
      submitCtx = next;
    },
    advanceClock: (ms: number) => {
      now += ms;
    },
  };
}

describe("P4-4 Control FSM & InputArbiter", () => {
  it("boots fail-closed (owner none + BLOCKED_RECOVERY) and enforces full transition table, system locks, and handback verification", () => {
    let now = 10_000;
    const arbiter = new InputArbiter({ clock: () => now });
    expect(arbiter.getOwner()).toBe("none");
    expect(arbiter.canDeliverObservationToBot("frame")).toBe(false);
    expect(() => arbiter.assertBotControl("input")).toThrow(ControlNotHeldError);

    const controller = new TakeoverController({ arbiter, clock: () => now });
    expect(controller.getState()).toBe("BLOCKED_RECOVERY");
    expect(controller.getRunAttention()).toBe("NEEDS_YOU");
    expect(controller.getStepOutcome()).toBe("blocked_recovery");
    expect(arbiter.getOwner()).toBe("none");
    expect(() => controller.requestPolicyApproval()).toThrow(TakeoverTransitionError);
    expect(() => controller.acquireSystemLock()).toThrow(ControlNotHeldError);

    const estoppedArbiter = new InputArbiter({ initialOwner: "bot", clock: () => now });
    const estoppedCtrl = new TakeoverController({ arbiter: estoppedArbiter, clock: () => now });
    expect(estoppedArbiter.getOwner()).toBe("none");
    estoppedCtrl.recoverToAutonomous({ persistedEstopped: true });
    expect(estoppedCtrl.getState()).toBe("ESTOPPED");
    expect(estoppedArbiter.getOwner()).toBe("none");

    const bypassArbiter = new InputArbiter({ clock: () => now });
    const bypassCtrl = new TakeoverController({ arbiter: bypassArbiter, clock: () => now });
    bypassCtrl.humanTake({ source: "desktop_local", site: "app.example.com" });
    bypassCtrl.humanHandback();
    const bypassOk = bypassCtrl.completeHandbackVerification({
      observation: { url: "https://app.example.com/dashboard", statusCode: 200 },
      pinnedOrigins: ["https://app.example.com"],
    });
    expect(bypassOk).toBe(false);
    expect(bypassCtrl.getState()).toBe("BLOCKED_RECOVERY");
    expect(bypassArbiter.getOwner()).toBe("none");
    expect(() => bypassCtrl.acknowledgeNeedsYou()).toThrow(TakeoverTransitionError);

    bypassCtrl.humanTake({ source: "desktop_local", site: "app.example.com" });
    bypassCtrl.humanHandback();
    const failedPreRecovery = bypassCtrl.completeHandbackVerification({
      observation: { url: "https://evil.example.net/phish", statusCode: 200 },
      pinnedOrigins: ["https://app.example.com"],
    });
    expect(failedPreRecovery).toBe(false);
    expect(bypassCtrl.getState()).toBe("BLOCKED_RECOVERY");
    expect(bypassCtrl.getStepOutcome()).toBe("blocked_recovery");
    expect(bypassArbiter.getOwner()).toBe("none");
    expect(() => bypassCtrl.expireOrSkipCard("expired")).toThrow(TakeoverTransitionError);
    bypassCtrl.recoverToAutonomous();
    expect(bypassCtrl.getState()).toBe("AUTONOMOUS");
    expect(bypassArbiter.getOwner()).toBe("bot");

    controller.recoverToAutonomous();
    expect(controller.getState()).toBe("AUTONOMOUS");
    expect(controller.getRunAttention()).toBe("active");
    expect(arbiter.getOwner()).toBe("bot");
    expect(arbiter.canDeliverObservationToBot("frame")).toBe(true);

    controller.requestPolicyApproval();
    expect(controller.getState()).toBe("WAITING_APPROVAL");
    expect(arbiter.getOwner()).toBe("none");
    expect(() => controller.consumeApproval(false)).toThrow(TakeoverTransitionError);
    controller.consumeApproval(true);
    expect(controller.getState()).toBe("AUTONOMOUS");
    expect(arbiter.getOwner()).toBe("bot");

    controller.requestPolicyApproval();
    controller.denyOrExpireApproval();
    expect(controller.getState()).toBe("AUTONOMOUS");
    expect(controller.getStepOutcome()).toBe("failed_denied");

    controller.enterWallWait({
      runId: "run_1",
      botId: "bot_1",
      botName: "OpsBot",
      siteEtld1: "example.com",
      kind: "sign_in",
    });
    expect(controller.getState()).toBe("WAITING_HUMAN_WALL");
    expect(arbiter.getOwner()).toBe("none");

    expect(() => controller.humanTake({ source: "mobile" })).toThrow(TakeoverTransitionError);
    expect(() => controller.humanTake({ source: "remote" })).toThrow(TakeoverTransitionError);

    now += 1_000;
    controller.humanTake({
      source: "desktop_local",
      site: "https://app.example.com/login?user=secret",
    });
    expect(controller.getState()).toBe("HUMAN_CONTROL");
    expect(arbiter.getOwner()).toBe("human");

    const blockedOps: BotOperation[] = [
      "input",
      "eval_script",
      "screenshot",
      "dom_read",
      "network_log",
    ];
    for (const op of blockedOps) {
      expect(() => arbiter.assertBotControl(op)).toThrow(ControlNotHeldError);
    }
    expect(arbiter.canDeliverObservationToBot("frame")).toBe(false);
    expect(arbiter.canDeliverObservationToBot("dom")).toBe(false);
    expect(arbiter.canDeliverObservationToBot("key_event")).toBe(false);
    expect(arbiter.canDeliverObservationToBot("network_body")).toBe(false);

    arbiter.recordHumanInput("account-pin");
    now += 4_000;
    controller.humanHandback();
    expect(controller.getState()).toBe("HANDBACK_VERIFIED");
    expect(arbiter.getOwner()).toBe("none");

    expect(arbiter.getAuditLog()).toEqual([
      {
        kind: "human_control",
        startedAt: 11_000,
        endedAt: 15_000,
        site: "app.example.com",
      },
    ]);

    const failedOrigin = controller.completeHandbackVerification({
      observation: { url: "https://evil.example.net/home", statusCode: 200 },
      pinnedOrigins: ["https://app.example.com"],
    });
    expect(failedOrigin).toBe(false);
    expect(controller.getState()).toBe("WAITING_HUMAN_WALL");
    expect(controller.listCards()).toHaveLength(1);

    controller.humanTake({ source: "desktop_local", site: "app.example.com" });
    controller.humanHandback();
    const failedStillWall = controller.completeHandbackVerification({
      observation: {
        url: "https://app.example.com/login",
        frameUrls: ["https://challenges.cloudflare.com/turnstile"],
      },
      pinnedOrigins: ["https://app.example.com"],
    });
    expect(failedStillWall).toBe(false);
    expect(controller.getState()).toBe("WAITING_HUMAN_WALL");

    controller.humanTake({ source: "desktop_local", site: "app.example.com" });
    controller.humanHandback();
    const okVerify = controller.completeHandbackVerification({
      observation: { url: "https://app.example.com/dashboard", statusCode: 200 },
      pinnedOrigins: ["https://app.example.com"],
      requireExplicitMaskRegistration: true,
    });
    expect(okVerify).toBe(true);
    expect(controller.getState()).toBe("AUTONOMOUS");
    expect(arbiter.getOwner()).toBe("bot");
    expect(controller.getCard("run_1", "example.com")?.status).toBe("handed_back");

    controller.humanTake({ source: "desktop_local", site: "app.example.com" });
    expect(controller.getCard("run_1", "example.com")?.status).toBe("handed_back");
    controller.humanHandback();
    controller.completeHandbackVerification({
      observation: { url: "https://app.example.com/dashboard", statusCode: 200 },
      pinnedOrigins: ["https://app.example.com"],
    });

    const masked = arbiter.maskSnapshotFields([
      { id: "pw", type: "password", value: "top-secret" },
      { id: "otp", type: "text", autocomplete: "one-time-code", value: "123456" },
      { id: "account-pin", type: "text", value: "human-typed-9999" },
      { id: "search", type: "text", value: "public query" },
    ]);
    expect(masked[0]?.value).toBe("[REDACTED]");
    expect(masked[1]?.value).toBe("[REDACTED]");
    expect(masked[2]?.value).toBe("[REDACTED]");
    expect(masked[3]?.value).toBe("public query");

    controller.acquireSystemLock();
    expect(arbiter.getOwner()).toBe("system");
    expect(() => controller.humanTake({ source: "desktop_local" })).toThrowError(
      expect.objectContaining({ code: "E_SYSTEM_LOCK_ACTIVE" }),
    );
    expect(() => controller.requestPolicyApproval()).toThrowError(
      expect.objectContaining({ code: "E_SYSTEM_LOCK_ACTIVE" }),
    );
    expect(() =>
      controller.enterWallWait({
        runId: "run_locked",
        botId: "bot_1",
        botName: "OpsBot",
        siteEtld1: "example.com",
        kind: "captcha",
      }),
    ).toThrowError(expect.objectContaining({ code: "E_SYSTEM_LOCK_ACTIVE" }));
    expect(() => controller.consumeApproval(true)).toThrowError(
      expect.objectContaining({ code: "E_SYSTEM_LOCK_ACTIVE" }),
    );
    expect(() => controller.acknowledgeNeedsYou()).toThrowError(
      expect.objectContaining({ code: "E_SYSTEM_LOCK_ACTIVE" }),
    );
    expect(() => controller.expireOrSkipCard("expired")).toThrowError(
      expect.objectContaining({ code: "E_SYSTEM_LOCK_ACTIVE" }),
    );
    arbiter.setOwner("bot");

    controller.estop();
    expect(controller.getState()).toBe("ESTOPPED");
    expect(arbiter.getOwner()).toBe("none");
    expect(() => controller.requestPolicyApproval()).toThrow(TakeoverTransitionError);
  });

  it("enforces auto-handback 2x negative probes (2s apart) + 5s idle and W5 NEEDS_YOU lock persistence", () => {
    let now = 50_000;
    const arbiter = new InputArbiter({ clock: () => now });
    const controller = new TakeoverController({ arbiter, clock: () => now });
    controller.recoverToAutonomous();
    const clearObs: WallObservation = { url: "https://app.example.com/dashboard", statusCode: 200 };

    controller.enterWallWait({
      runId: "run_auto",
      botId: "bot_1",
      botName: "OpsBot",
      siteEtld1: "example.com",
      kind: "two_factor",
      autoHandback: true,
    });
    controller.humanTake({ source: "desktop_local" });
    arbiter.recordHumanInput("otp");

    now += 3_000;
    expect(controller.tryAutoHandback(clearObs)).toBe(false);
    now += 2_000;
    expect(controller.tryAutoHandback(clearObs)).toBe(false);
    now += 1_000;
    expect(controller.tryAutoHandback(clearObs)).toBe(false);
    now += 1_000;
    expect(controller.tryAutoHandback(clearObs)).toBe(true);
    expect(controller.getState()).toBe("HANDBACK_VERIFIED");

    controller.completeHandbackVerification({
      observation: clearObs,
      pinnedOrigins: ["https://app.example.com"],
    });
    controller.enterWallWait({
      runId: "run_w5",
      botId: "bot_1",
      botName: "OpsBot",
      siteEtld1: "example.com",
      kind: "captcha",
    });
    controller.expireOrSkipCard("skipped");
    expect(controller.getRunAttention()).toBe("NEEDS_YOU");
    expect(arbiter.getOwner()).toBe("none");
    expect(() => controller.requestPolicyApproval()).toThrow(TakeoverTransitionError);

    controller.acknowledgeNeedsYou();
    expect(controller.getRunAttention()).toBe("active");
    expect(arbiter.getOwner()).toBe("bot");

    expect(() =>
      assertBotToolsExcludeControlTransfer(["browser.click", "browser.screenshot"]),
    ).not.toThrow();
    expect(() => assertBotToolsExcludeControlTransfer(["computer.control.take"])).toThrow();
  });

  it("guard-off falsifier: disabling real InputArbiter.assertBotControl allows HUMAN_CONTROL bot fill attempt to proceed", async () => {
    const h = makeFillHarness();
    h.takeover.humanTake({ source: "desktop_local", site: "app.example.com" });

    const req = makeFillRequest({ useId: "use_guard_check" });

    await expect(h.coordinator.fill(req)).rejects.toThrow(ControlNotHeldError);
    expect(h.browser.getCommittedState).not.toHaveBeenCalled();

    const spy = vi.spyOn(InputArbiter.prototype, "assertBotControl").mockImplementation(() => {});
    try {
      await expect(h.coordinator.fill(req)).rejects.toThrow(ControlNotHeldError);
      expect(h.browser.getCommittedState).toHaveBeenCalledTimes(1);
    } finally {
      spy.mockRestore();
    }
  });
});

describe("P4-4 W0-W5 Bot-Wall Ladder, Signatures & lint-bot-walls", () => {
  it("classifies expanded CAPTCHA signatures, private public suffixes, and blocks solver domains/tools", () => {
    expect(WALL_SIGNATURES_VERSION).toBe(2);
    expect(WALL_SIGNATURES_SHA256).toMatch(/^[0-9a-f]{64}$/);
    expect(extractSiteEtld1("https://auth.sub.example.co.uk/login?token=abc")).toBe(
      "example.co.uk",
    );
    expect(extractSiteEtld1("https://a.github.io/page")).toBe("a.github.io");
    expect(extractSiteEtld1("https://b.github.io/page")).toBe("b.github.io");
    expect(extractSiteEtld1("https://shop.x.com.mx/pay")).toBe("x.com.mx");

    for (const frameUrl of [
      "https://challenges.cloudflare.com/turnstile/v0/api.js",
      "https://www.gstatic.com/recaptcha/releases/v1/recaptcha.js",
      "https://geo.captcha-delivery.com/captcha/",
      "https://sub.arkoselabs.com/fc/gc/",
      "https://api.funcaptcha.com/fc/",
      "https://assets.hcaptcha.com/captcha/v1",
    ]) {
      const detected = detectWall({
        url: "https://shop.example.com/checkout",
        frameUrls: [frameUrl],
      });
      expect(detected.detected && detected.kind).toBe("captcha");
    }

    const interstitial = detectWall({
      url: "https://shop.example.com/cart",
      statusCode: 403,
      responseHeaders: { "CF-Mitigated": "challenge" },
    });
    expect(interstitial.detected && interstitial.kind).toBe("interstitial");

    const twoFactor = detectWall({
      url: "https://bank.example.com/mfa",
      visibleInputs: [{ type: "text", autocomplete: "one-time-code", visible: true }],
    });
    expect(twoFactor.detected && twoFactor.kind).toBe("two_factor");

    const signIn = detectWall({
      url: "https://app.example.com/login",
      connectedOrigins: ["https://app.example.com"],
      visibleInputs: [{ type: "password", visible: true }],
    });
    expect(signIn.detected && signIn.kind).toBe("sign_in");

    expect(isSolverDomain("https://api.2captcha.com/in.php")).toBe(true);
    expect(isSolverDomain("capsolver.com")).toBe(true);
    expect(isSolverDomain("https://example.com")).toBe(false);
    expect(() => assertNoWallBypassTools(["browser.navigate", "credential.fill"])).not.toThrow();
    expect(() => assertNoWallBypassTools(["captcha.solve"])).toThrow();
  });

  it("executes W0-W5 ladder with fake clock, connector reroute, 5x dedup, W5 NEEDS_YOU, and fresh push after expiry/skip", async () => {
    let now = 100_000;
    const waitMs = async (ms: number) => {
      now += ms;
    };
    const pushes: Array<{ cardId: string; message: string }> = [];
    const arbiter = new InputArbiter({ clock: () => now });
    const controller = new TakeoverController({
      arbiter,
      clock: () => now,
      onPush: (n) => pushes.push(n),
    });
    controller.recoverToAutonomous();

    const captchaObs: WallObservation = {
      url: "https://sub.example.com/pay?email=alice@example.com&secret=xyz",
      frameUrls: ["https://www.google.com/recaptcha/api2/anchor"],
    };

    let reloads = 0;
    const settled = await controller.handleWallLadder({
      runId: "run_w1",
      botId: "bot_1",
      botName: "FinanceBot",
      observation: captchaObs,
      waitMs,
      reloadPage: async () => {
        reloads += 1;
      },
      recheckWall: async () => ({ url: "https://sub.example.com/pay", statusCode: 200 }),
    });
    expect(settled.stage).toBe("W1_SETTLED");
    expect(settled.waitedMs).toBe(15_000);
    expect(reloads).toBe(0);

    let w2Reloads = 0;
    let w2Checks = 0;
    const interstitialObs: WallObservation = {
      url: "https://cdn.example.com/items",
      statusCode: 429,
      responseHeaders: { "cf-mitigated": "challenge" },
    };
    const w2Res = await controller.handleWallLadder({
      runId: "run_w2",
      botId: "bot_1",
      botName: "FinanceBot",
      observation: interstitialObs,
      waitMs,
      reloadPage: async () => {
        w2Reloads += 1;
      },
      recheckWall: async () => {
        w2Checks += 1;
        return w2Checks === 1
          ? interstitialObs
          : { url: "https://cdn.example.com/items", statusCode: 200 };
      },
    });
    expect(w2Res.stage).toBe("W2_INTERSTITIAL_CLEARED");
    expect(w2Reloads).toBe(1);

    const w3Res = await controller.handleWallLadder({
      runId: "run_w3",
      botId: "bot_1",
      botName: "FinanceBot",
      observation: captchaObs,
      hasConnectorForOrigin: (origin) =>
        origin === "https://sub.example.com" ? "conn_stripe_api" : null,
      waitMs,
      reloadPage: async () => {},
      recheckWall: async () => captchaObs,
    });
    expect(w3Res.stage).toBe("W3_CONNECTOR_REROUTED");
    expect(w3Res.connectorId).toBe("conn_stripe_api");

    for (let attempt = 0; attempt < 5; attempt += 1) {
      const w4Res = await controller.handleWallLadder({
        runId: "run_dedup",
        botId: "bot_1",
        botName: "FinanceBot",
        observation: captchaObs,
        waitMs,
        reloadPage: async () => {},
        recheckWall: async () => captchaObs,
      });
      expect(w4Res.stage).toBe("W4_TAKEOVER_CARD");
      expect(w4Res.pushSent).toBe(attempt === 0);
      if (attempt < 4) {
        controller.humanTake({ source: "desktop_local" });
        controller.humanHandback();
        controller.completeHandbackVerification({
          observation: { url: "https://sub.example.com/pay", statusCode: 200 },
          pinnedOrigins: ["https://sub.example.com"],
        });
      }
    }
    expect(controller.listCards()).toHaveLength(1);
    expect(pushes).toHaveLength(1);
    expect(pushes[0]?.message).toBe(formatTakeoverPushMessage("FinanceBot", "example.com"));
    expect(pushes[0]?.message).not.toContain("alice@example.com");

    controller.expireOrSkipCard("expired");
    expect(controller.getStepOutcome()).toBe("blocked_wall");
    expect(controller.getRunAttention()).toBe("NEEDS_YOU");

    controller.acknowledgeNeedsYou();
    const reopened = await controller.handleWallLadder({
      runId: "run_dedup",
      botId: "bot_1",
      botName: "FinanceBot",
      observation: captchaObs,
      waitMs,
      reloadPage: async () => {},
      recheckWall: async () => captchaObs,
    });
    expect(reopened.stage).toBe("W4_TAKEOVER_CARD");
    expect(reopened.pushSent).toBe(true);
    expect(pushes).toHaveLength(2);
    expect(controller.getCard("run_dedup", "example.com")?.pushCount).toBe(2);

    controller.expireOrSkipCard("skipped");
    controller.acknowledgeNeedsYou();
    const reopenedAfterSkip = await controller.handleWallLadder({
      runId: "run_dedup",
      botId: "bot_1",
      botName: "FinanceBot",
      observation: captchaObs,
      waitMs,
      reloadPage: async () => {},
      recheckWall: async () => captchaObs,
    });
    expect(reopenedAfterSkip.stage).toBe("W4_TAKEOVER_CARD");
    expect(reopenedAfterSkip.pushSent).toBe(true);
    expect(pushes).toHaveLength(3);
    expect(controller.getCard("run_dedup", "example.com")?.pushCount).toBe(3);

    controller.humanTake({ source: "desktop_local" });
    controller.humanHandback();
    controller.completeHandbackVerification({
      observation: { url: "https://sub.example.com/pay", statusCode: 200 },
      pinnedOrigins: ["https://sub.example.com"],
    });
    await expect(
      controller.handleWallLadder({
        runId: "run_throw",
        botId: "bot_1",
        botName: "FinanceBot",
        observation: captchaObs,
        waitMs,
        reloadPage: async () => {},
        recheckWall: async () => {
          throw new Error("Simulated recheckWall failure");
        },
      }),
    ).rejects.toThrow("Simulated recheckWall failure");
    expect(controller.getRunAttention()).toBe("NEEDS_YOU");
    expect(controller.getStepOutcome()).toBe("blocked_wall");
    expect(arbiter.getOwner()).toBe("none");
    controller.acknowledgeNeedsYou();
    expect(arbiter.getOwner()).toBe("bot");
    controller.estop();
    controller.markNeedsYou("blocked_wall");
    expect(controller.getRunAttention()).toBe("estopped");
  });

  it("lint-bot-walls passes on repo and catches aliases, lockfile transitives, computed keys, injected scripts, switches, and parse errors", () => {
    const appRoot = resolve(import.meta.dirname, "../../..");
    const repoResult = runLintBotWalls(appRoot);
    expect(repoResult.scannedFiles).toBeGreaterThan(10);
    expect(repoResult.violations).toEqual([]);

    const pkgViolations = scanPackageJsonForWallViolations(
      JSON.stringify({
        dependencies: {
          "safe-alias": "npm:puppeteer-extra-plugin-stealth@2.11.2",
        },
        overrides: {
          "2captcha": "^1.0.0",
        },
      }),
      "apps/server/package.json",
    );
    expect(pkgViolations.map((v) => v.rule)).toEqual([
      "BANNED_WALL_PACKAGE",
      "BANNED_WALL_PACKAGE",
    ]);

    const lockViolations = scanLockfileForWallViolations(
      [
        "packages:",
        "  puppeteer-extra-plugin-stealth@2.11.2:",
        "    resolution: {integrity: sha512-abc}",
        "  '@capsolver/sdk@1.0.0':",
        "    resolution: {integrity: sha512-def}",
      ].join("\n"),
      "pnpm-lock.yaml",
    );
    expect(lockViolations.length).toBeGreaterThanOrEqual(1);
    expect(lockViolations.every((v) => v.rule === "BANNED_WALL_LOCKFILE_PACKAGE")).toBe(true);

    const cases: Array<[string, string]> = [
      [
        'Object.defineProperty(navigator, "webdriver", { get: () => false });',
        "WEBDRIVER_OVERRIDE",
      ],
      ["const nav = navigator; nav.webdriver = false;", "WEBDRIVER_OVERRIDE"],
      ['navigator["web" + "driver"] = false;', "WEBDRIVER_OVERRIDE"],
      ["delete Object.getPrototypeOf(navigator).webdriver;", "WEBDRIVER_OVERRIDE"],
      [
        "Object.defineProperties(navigator, { webdriver: { get: () => undefined } });",
        "WEBDRIVER_OVERRIDE",
      ],
      ['Reflect.set(navigator, "webdriver", false);', "WEBDRIVER_OVERRIDE"],
      [
        "page.addInitScript(\"Object.defineProperty(navigator, 'webdriver', { get: () => false })\");",
        "WEBDRIVER_OVERRIDE",
      ],
      [
        'app.commandLine.appendSwitch("disable-blink-features", "AutomationControlled");',
        "AUTOMATION_CONTROLLED_FLAG",
      ],
      ['const opts = { excludeSwitches: ["enable-automation"] };', "AUTOMATION_CONTROLLED_FLAG"],
      ['import x = require("capsolver"); export default x;', "BANNED_WALL_IMPORT"],
      ['const p = require.resolve("2captcha"); export default p;', "BANNED_WALL_IMPORT"],
      ["const broken = (((;", "PARSE_ERROR"],
    ];
    for (const [snippet, expectedRule] of cases) {
      const found = scanSourceForWallViolations(snippet, "apps/server/src/evil.ts");
      expect(
        found.some((v) => v.rule === expectedRule),
        snippet,
      ).toBe(true);
    }
  });
});

describe("P4-4 15-Step Opaque Credential Fill, TOCTOU, Crash Uncertain & Redaction", () => {
  it("decouples static at-rest VaultAadBinding from per-use approval/claim, keeps plaintext inside TrustedMainOpaqueFillExecutor, and enforces botId epoch", async () => {
    const h = makeFillHarness({
      target: makeTarget({
        type: "email",
        id: "",
        name: "",
        boundingBox: { x: 10, y: 20, width: 100, height: 30 },
      }),
    });
    const res1 = await h.coordinator.fill(
      makeFillRequest({
        useId: "use_001",
        fieldHint: "form#login input[data-role=user]",
      }),
    );
    const res2 = await h.coordinator.fill(
      makeFillRequest({
        useId: "use_002",
        fieldHint: "form#login input[data-role=user]",
      }),
    );

    expect(res1).toEqual({ status: "filled", fieldLabel: "Password" });
    expect(res2).toEqual({ status: "filled", fieldLabel: "Password" });
    expect(h.policy.getPolicyEpoch).toHaveBeenCalledWith("bot_1");

    const expectedAtRestAad = Buffer.from(
      JSON.stringify([
        VAULT_MAGIC,
        "host_mac_1",
        "owner_alice",
        "cred_login",
        "https://app.example.com",
        "credential_fill",
      ]),
      "utf8",
    );
    expect(h.capturedAads).toHaveLength(2);
    expect(h.capturedAads[0]?.equals(expectedAtRestAad)).toBe(true);
    expect(h.capturedAads[1]?.equals(expectedAtRestAad)).toBe(true);
    expect(h.capturedAads[0]?.toString("utf8")).not.toContain("use_001");
    expect(h.capturedAads[1]?.toString("utf8")).not.toContain("use_002");

    const claim1 = h.claimedUses.get("use_001");
    const claim2 = h.claimedUses.get("use_002");
    expect(claim1?.vaultId).toBe("cred_login");
    expect(claim1?.policyEpoch).toBe(3);
    const expectedActionHash1 = computeFillActionHash({
      botId: "bot_1",
      runId: "run_1",
      origin: "https://app.example.com",
      urlSha256: createHash("sha256").update("https://app.example.com/login").digest("hex"),
      elementSha256: computeElementSha256(
        makeTarget({
          type: "email",
          id: "",
          name: "",
          boundingBox: { x: 10, y: 20, width: 100, height: 30 },
        }),
      ),
      credentialId: "cred_login",
      policyEpoch: 3,
      useId: "use_001",
    });
    expect(claim1?.actionHash).toBe(expectedActionHash1);
    expect(claim1?.actionHash).not.toBe(claim2?.actionHash);
    expect(h.approvalConsume.consumeFillApproval).toHaveBeenCalledTimes(2);
    expect(h.issuedPlaintexts[0]?.every((b) => b === 0)).toBe(true);
    expect(h.issuedPlaintexts[1]?.every((b) => b === 0)).toBe(true);
    expect(h.arbiter.getOwner()).toBe("bot");

    await expect(
      h.fillExecutor.decryptAndInsert({
        credentialId: "cred_login",
        aadBinding: {
          hostId: "host_mac_1",
          ownerId: "owner_alice",
          vaultId: "other_vault",
          origin: "https://app.example.com",
          purpose: "credential_fill",
        },
        aad: expectedAtRestAad,
        backendNodeId: 42,
        onPlaintextForRedaction: () => {},
        assertNotEstopped: () => {},
      }),
    ).rejects.toMatchObject({ code: "E_VAULT_BINDING_INVALID" });

    const midEstopPlaintexts: Buffer[] = [];
    let midEstopped = false;
    const midInsert = vi.fn(async () => {});
    const midExecutor = new TrustedMainOpaqueFillExecutor({
      vault: {
        decrypt: async () => {
          const b = Buffer.from("mid-estop-secret", "utf8");
          midEstopPlaintexts.push(b);
          midEstopped = true;
          return b;
        },
      },
      focusAndInsertText: midInsert,
    });
    await expect(
      midExecutor.decryptAndInsert({
        credentialId: "cred_login",
        aadBinding: {
          hostId: "host_mac_1",
          ownerId: "owner_alice",
          vaultId: "cred_login",
          origin: "https://app.example.com",
          purpose: "credential_fill",
        },
        aad: expectedAtRestAad,
        backendNodeId: 42,
        onPlaintextForRedaction: () => {},
        assertNotEstopped: () => {
          if (midEstopped) {
            throw new OpaqueFillError("E_ESTOPPED", "Estopped between decrypt and insert");
          }
        },
      }),
    ).rejects.toMatchObject({ code: "E_ESTOPPED" });
    expect(midInsert).not.toHaveBeenCalled();
    expect(midEstopPlaintexts[0]?.every((b) => b === 0)).toBe(true);

    await expect(
      h.fillExecutor.decryptAndInsert({
        credentialId: "cred_login",
        aadBinding: {
          hostId: "host_mac_1",
          ownerId: "owner_alice",
          vaultId: "cred_login",
          origin: "https://app.example.com",
          purpose: "credential_fill",
        },
        aad: Buffer.from("per-use-wrong-aad", "utf8"),
        backendNodeId: 42,
        onPlaintextForRedaction: () => {},
        assertNotEstopped: () => {},
      }),
    ).rejects.toMatchObject({ code: "E_VAULT_BINDING_INVALID" });

    const snap = h.arbiter.maskSnapshotFields([
      {
        selector: "form#login input[data-role=user]",
        type: "email",
        value: "secret-by-selector@example.com",
      },
      {
        type: "email",
        boundingBox: { x: 15, y: 25, width: 40, height: 10 },
        value: "secret-by-bbox@example.com",
      },
      {
        id: "newsletter",
        name: "newsletter",
        type: "email",
        boundingBox: { x: 300, y: 300, width: 40, height: 10 },
        value: "public@example.com",
      },
    ]);
    expect(snap[0]?.value).toBe("[REDACTED]");
    expect(snap[1]?.value).toBe("[REDACTED]");
    expect(snap[2]?.value).toBe("public@example.com");

    const hApprovalFail = makeFillHarness({ failOnApprovalConsume: true });
    await expect(
      hApprovalFail.coordinator.fill(makeFillRequest({ useId: "use_appr_fail" })),
    ).rejects.toMatchObject({ code: "E_COMMIT_GATE_REJECTED" });
    expect(hApprovalFail.getClaimCount()).toBe(0);

    const hUnrecovered = makeFillHarness({ skipBootRecovery: true });
    await expect(
      hUnrecovered.coordinator.fill(makeFillRequest({ useId: "use_unrecovered" })),
    ).rejects.toThrow(ControlNotHeldError);
    expect(hUnrecovered.getClaimCount()).toBe(0);

    const hRace = makeFillHarness({
      onBeforePolicy: () => {
        hRace.takeover.humanTake({ source: "desktop_local", site: "app.example.com" });
      },
    });
    await expect(hRace.coordinator.fill(makeFillRequest({ useId: "use_race_1" }))).rejects.toThrow(
      ControlNotHeldError,
    );
    expect(hRace.arbiter.getOwner()).toBe("human");
    expect(hRace.takeover.getState()).toBe("HUMAN_CONTROL");
    expect(hRace.getClaimCount()).toBe(0);

    const hDispatchFail = makeFillHarness({ failOnDispatch: true });
    await expect(
      hDispatchFail.coordinator.fill(makeFillRequest({ useId: "use_003" })),
    ).rejects.toMatchObject({ code: "E_FILL_UNCERTAIN", useId: "use_003" });
    expect(hDispatchFail.arbiter.getOwner()).toBe("none");
    expect(hDispatchFail.takeover.getRunAttention()).toBe("NEEDS_YOU");
  });

  it("rejects plaintext HTTP, lookalike origin, cross-origin iframe, external formAction, and estop mid-fill", async () => {
    const baseReq = makeFillRequest({
      credentialId: "cred_1",
      useId: "use_o",
      fieldHint: "#pw",
      allowedOrigins: ["https://example.com"],
    });

    const httpOnly = makeFillHarness({
      committedState: {
        committedUrl: "http://example.com/login",
        tlsValid: true,
        navigationInProgress: false,
        frameOrigin: "http://example.com",
        isTopLevel: true,
      },
    });
    await expect(
      httpOnly.coordinator.fill({ ...baseReq, allowedOrigins: ["http://example.com"] }),
    ).rejects.toMatchObject({ code: "E_ORIGIN_MISMATCH" });

    const lookalike = makeFillHarness({
      committedState: {
        committedUrl: "https://example.com.evil.test/login",
        tlsValid: true,
        navigationInProgress: false,
        frameOrigin: "https://example.com.evil.test",
        isTopLevel: true,
      },
    });
    await expect(lookalike.coordinator.fill(baseReq)).rejects.toMatchObject({
      code: "E_ORIGIN_MISMATCH",
    });

    const crossIframe = makeFillHarness({
      committedState: {
        committedUrl: "https://example.com/login",
        tlsValid: true,
        navigationInProgress: false,
        frameOrigin: "https://frame.attacker.test",
        isTopLevel: false,
      },
    });
    await expect(crossIframe.coordinator.fill(baseReq)).rejects.toMatchObject({
      code: "E_ORIGIN_MISMATCH",
    });

    const badFormAction = makeFillHarness({
      committedState: {
        committedUrl: "https://example.com/login",
        tlsValid: true,
        navigationInProgress: false,
        frameOrigin: "https://example.com",
        isTopLevel: true,
      },
      target: makeTarget({
        frameOrigin: "https://example.com",
        formActionOrigin: "https://exfil.attacker.test",
      }),
    });
    await expect(badFormAction.coordinator.fill(baseReq)).rejects.toMatchObject({
      code: "E_TARGET_REJECTED",
    });

    const estopMidFill = makeFillHarness({
      mutateBeforeLock: () => {
        estopMidFill.takeover.estop();
      },
    });
    await expect(
      estopMidFill.coordinator.fill({ ...baseReq, allowedOrigins: ["https://app.example.com"] }),
    ).rejects.toMatchObject({ code: "E_ESTOPPED" });
    expect(estopMidFill.getClaimCount()).toBe(0);
  });

  it("aborts with E_TOCTOU (0 claims) on DOM/epoch swap and marks NEEDS_YOU + uncertain on post-claim failure", async () => {
    const hToctou = makeFillHarness({
      mutateBeforeLock: () => {
        hToctou.setTarget(makeTarget({ domPath: "html>body>form#spoofed>input#login-password" }));
      },
    });
    await expect(
      hToctou.coordinator.fill(makeFillRequest({ credentialId: "cred_1", useId: "use_toctou" })),
    ).rejects.toMatchObject({ code: "E_TOCTOU" });
    expect(hToctou.getClaimCount()).toBe(0);

    const hCrash = makeFillHarness({ failOnMarkFilled: true });
    await expect(
      hCrash.coordinator.fill(makeFillRequest({ credentialId: "cred_1", useId: "use_crash_mf" })),
    ).rejects.toMatchObject({ code: "E_FILL_UNCERTAIN", useId: "use_crash_mf" });

    expect(hCrash.uncertainUses.has("use_crash_mf")).toBe(true);
    expect(hCrash.vaultUses.markUncertain).toHaveBeenCalledWith(
      "use_crash_mf",
      "Simulated DB write failure on markFilled",
    );
    expect(hCrash.arbiter.getOwner()).toBe("none");
    expect(hCrash.takeover.getRunAttention()).toBe("NEEDS_YOU");
    expect(hCrash.redactor.shouldRecordRequestBody("https://app.example.com/login")).toBe(false);
    expect(hCrash.redactor.redactText(`leaked ${hCrash.secretText}`)).not.toContain(
      hCrash.secretText,
    );

    const hDoubleDbFail = makeFillHarness({ failOnMarkFilled: true, failOnMarkUncertain: true });
    await expect(
      hDoubleDbFail.coordinator.fill(
        makeFillRequest({ credentialId: "cred_1", useId: "use_double_db_fail" }),
      ),
    ).rejects.toMatchObject({
      code: "E_FILL_UNCERTAIN",
      useId: "use_double_db_fail",
      message: expect.stringContaining("markUncertain failed"),
    });
    expect(hDoubleDbFail.vaultUses.markUncertain).toHaveBeenCalledTimes(1);
    expect(hDoubleDbFail.arbiter.getOwner()).toBe("none");
    expect(hDoubleDbFail.takeover.getRunAttention()).toBe("NEEDS_YOU");

    const hGuardOffNeedsYou = makeFillHarness({ failOnMarkFilled: true });
    const needsYouSpy = vi
      .spyOn(TakeoverController.prototype, "markNeedsYou")
      .mockImplementation(() => {});
    try {
      await expect(
        hGuardOffNeedsYou.coordinator.fill(
          makeFillRequest({ credentialId: "cred_1", useId: "use_guard_off_ny" }),
        ),
      ).rejects.toMatchObject({ code: "E_FILL_UNCERTAIN" });
      expect(hGuardOffNeedsYou.uncertainUses.has("use_guard_off_ny")).toBe(true);
      expect(hGuardOffNeedsYou.takeover.getRunAttention()).toBe("active");
    } finally {
      needsYouSpy.mockRestore();
    }

    const hResumeFail = makeFillHarness({ failOnResumeScriptOnce: true });
    await expect(
      hResumeFail.coordinator.fill(
        makeFillRequest({ credentialId: "cred_1", useId: "use_resume_fail" }),
      ),
    ).rejects.toMatchObject({ code: "E_FILL_UNCERTAIN", useId: "use_resume_fail" });
    expect(hResumeFail.arbiter.getOwner()).toBe("none");
    expect(hResumeFail.takeover.getRunAttention()).toBe("NEEDS_YOU");
    expect(hResumeFail.isScriptDisabled()).toBe(false);

    const hEpochToctou = makeFillHarness({
      mutateBeforeLock: () => {
        hEpochToctou.setPolicyEpoch(99);
      },
    });
    await expect(
      hEpochToctou.coordinator.fill(
        makeFillRequest({ credentialId: "cred_1", useId: "use_epoch_toctou" }),
      ),
    ).rejects.toMatchObject({ code: "E_TOCTOU" });
    expect(hEpochToctou.getClaimCount()).toBe(0);
  });

  it("redacts encoded secrets with zero plaintext retention, requires liveBoxes+dpr when sensitive fields are active, and verifies real guard-off falsifier", async () => {
    const secret = "S3cr3t!Pass/+\"'&99";
    const h = makeFillHarness({ secret });

    const idleWidth = 4;
    const idleHeight = 4;
    const idleRgba = new Uint8Array(idleWidth * idleHeight * 4).fill(255);
    expect(h.redactor.hasSensitiveFieldsActive()).toBe(false);
    expect(
      h.redactor.redactScreenshot({
        width: idleWidth,
        height: idleHeight,
        rgba: idleRgba,
        metadata: "safe",
      }).metadata,
    ).toBe("safe");

    await h.coordinator.fill(makeFillRequest({ credentialId: "cred_1", useId: "use_red_1" }));
    expect(h.redactor.hasSensitiveFieldsActive()).toBe(true);

    const serializedState = JSON.stringify(h.redactor, (_key, value) =>
      value instanceof Map || value instanceof Set ? Array.from(value) : value,
    );
    expect(serializedState).not.toContain(secret);
    expect(serializedState).not.toContain(Buffer.from(secret, "utf8").toString("base64"));

    const formEnc = new URLSearchParams([["pw", secret]]).toString();
    const lowerHexUrl = encodeURIComponent(secret).replace(/%[0-9A-F]{2}/g, (m) => m.toLowerCase());
    const basicAuth = Buffer.from(`alice:${secret}`, "utf8").toString("base64");
    const jsonStr = JSON.stringify({ pw: secret });
    const htmlStr = `<span>${secret.replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/'/g, "&#39;")}</span>`;
    const combined = `raw=${secret} | ${formEnc} | ${lowerHexUrl} | Basic ${basicAuth} | ${jsonStr} | ${htmlStr}`;
    const cleaned = h.redactor.redactText(combined);

    expect(cleaned).not.toContain(secret);
    expect(cleaned).not.toContain("S3cr3t%21Pass");
    expect(cleaned).not.toContain("S3cr3t!Pass%2f");
    expect(cleaned).not.toContain(basicAuth);
    expect(cleaned).not.toContain(JSON.stringify(secret).slice(1, -1));
    expect(cleaned).not.toContain("&#39;");

    const shortRedactor = new OpaqueLeakRedactor();
    shortRedactor.registerSecretFingerprint(Buffer.from("7x", "utf8"));
    expect(shortRedactor.redactText("pin=7x")).toBe("pin=[REDACTED_SECRET]");
    shortRedactor.dispose();
    expect(shortRedactor.getFingerprints().size).toBe(0);

    for (let trial = 0; trial < 64; trial += 1) {
      const r = new OpaqueLeakRedactor();
      r.registerSecretFingerprint(Buffer.from(secret, "utf8"));
      const out = r.redactText(`prefix-${trial}-offset ${jsonStr} | ${lowerHexUrl}`);
      expect(out).not.toContain(JSON.stringify(secret).slice(1, -1));
      expect(out).not.toContain("S3cr3t!Pass%2f");
      r.dispose();
    }

    const unsaltedSha = createHash("sha256").update(secret).digest("hex");
    expect(h.redactor.getFingerprints().has(unsaltedSha)).toBe(false);
    expect(h.redactor.getFingerprints().size).toBe(1);

    const width = 16;
    const height = 12;
    const rgba = new Uint8Array(width * height * 4).fill(255);

    expect(() =>
      h.redactor.redactScreenshot({ width, height, rgba, metadata: `pw=${secret}` }),
    ).toThrowError(expect.objectContaining({ code: "E_STALE_REDACTION_COORDS" }));
    expect(() =>
      h.redactor.redactScreenshot(
        { width, height, rgba, metadata: `pw=${secret}` },
        { liveBoxes: [], dpr: 2 },
      ),
    ).toThrowError(expect.objectContaining({ code: "E_STALE_REDACTION_COORDS" }));
    expect(() =>
      h.redactor.redactScreenshot(
        { width, height, rgba, metadata: `pw=${secret}` },
        { liveBoxes: [{ backendNodeId: 42, x: 5, y: 4, width: 2, height: 1 }], dpr: 0 },
      ),
    ).toThrowError(expect.objectContaining({ code: "E_STALE_REDACTION_COORDS" }));
    expect(() =>
      h.redactor.redactScreenshot(
        { width, height, rgba, metadata: `pw=${secret}` },
        { liveBoxes: [{ backendNodeId: 42, x: 5, y: 4, width: 0, height: 1 }], dpr: 2 },
      ),
    ).toThrowError(expect.objectContaining({ code: "E_STALE_REDACTION_COORDS" }));
    expect(() =>
      h.redactor.redactScreenshot(
        { width, height, rgba, metadata: `pw=${secret}` },
        { liveBoxes: [{ backendNodeId: 999, x: 5, y: 4, width: 2, height: 1 }], dpr: 2 },
      ),
    ).toThrowError(expect.objectContaining({ code: "E_STALE_REDACTION_COORDS" }));

    const shot = h.redactor.redactScreenshot(
      { width, height, rgba, metadata: `pw=${secret}` },
      { liveBoxes: [{ backendNodeId: 42, x: 5, y: 4, width: 2, height: 1 }], dpr: 2 },
    );
    const registeredBoxIdx = (5 * width + 5) * 4;
    const liveBoxIdx = (8 * width + 11) * 4;
    expect(Array.from(shot.rgba.slice(registeredBoxIdx, registeredBoxIdx + 4))).toEqual([
      0, 0, 0, 255,
    ]);
    expect(Array.from(shot.rgba.slice(liveBoxIdx, liveBoxIdx + 4))).toEqual([0, 0, 0, 255]);
    expect(shot.metadata).not.toContain(secret);

    const spy = vi.spyOn(OpaqueLeakRedactor.prototype, "redactText").mockImplementation((s) => s);
    try {
      const unguardedShot = h.redactor.redactScreenshot(
        { width, height, rgba, metadata: `pw=${secret}` },
        { liveBoxes: [{ backendNodeId: 42, x: 5, y: 4, width: 2, height: 1 }], dpr: 2 },
      );
      expect(unguardedShot.metadata).toContain(secret);
    } finally {
      spy.mockRestore();
    }

    h.redactor.clearActivePageMasks();
    expect(h.redactor.hasSensitiveFieldsActive()).toBe(false);
    const afterNavShot = h.redactor.redactScreenshot({
      width,
      height,
      rgba,
      metadata: `pw=${secret}`,
    });
    expect(afterNavShot.metadata).not.toContain(secret);

    const staticAad = buildAtRestVaultAad({
      hostId: "host_1",
      ownerId: "owner_1",
      vaultId: "vault_1",
      origin: "HTTPS://APP.EXAMPLE.COM/login",
      purpose: "credential_fill",
    });
    expect(staticAad.toString("utf8")).toBe(
      JSON.stringify([
        VAULT_MAGIC,
        "host_1",
        "owner_1",
        "vault_1",
        "https://app.example.com",
        "credential_fill",
      ]),
    );
  });

  it("enforces step 14 script-paused submit click, botId epoch, clickSubmit/settle uncertain lock, and step 15 origin escape freeze", async () => {
    const submitTarget = makeTarget({
      backendNodeId: 77,
      tag: "button",
      type: "submit",
      id: "pay-btn",
    });
    const h = makeFillHarness({
      policyEpoch: 5,
      target: submitTarget,
      submitContext: {
        target: submitTarget,
        extractedAmount: "10.00",
        extractedRecipient: "VendorA",
      },
      postSubmitState: {
        committedUrl: "https://phish.attacker.test/capture",
        tlsValid: true,
        navigationInProgress: false,
        frameOrigin: "https://phish.attacker.test",
        isTopLevel: true,
      },
    });
    const urlSha256 = createHash("sha256").update("https://app.example.com/login").digest("hex");
    const elementSha256 = computeElementSha256(submitTarget);
    const approvedPayloadSha = computeSubmitPayloadSha256({
      action: "payment.submit",
      origin: "https://app.example.com",
      urlSha256,
      elementSha256,
      amount: "10.00",
      recipient: "VendorA",
    });

    const ticket: CommitTicket = {
      actionId: "act_pay_1",
      botId: "bot_1",
      runId: "run_1",
      origin: "https://app.example.com",
      urlSha256,
      elementSha256,
      payloadSha256: approvedPayloadSha,
      policyEpoch: 5,
      expiresAt: 9_999_999_999_999,
    };

    h.setSubmitContext({
      target: submitTarget,
      extractedAmount: "9999.00",
      extractedRecipient: "VendorA",
    });
    await expect(
      h.coordinator.submit({
        ticket,
        action: "payment.submit",
        backendNodeId: 77,
        allowedOrigins: ["https://app.example.com"],
        fieldHint: "#pay-btn",
      }),
    ).rejects.toThrow(OpaqueFillError);
    expect(h.policy.getPolicyEpoch).toHaveBeenCalledWith("bot_1");

    h.setSubmitContext({
      target: submitTarget,
      extractedAmount: "10.00",
      extractedRecipient: "VendorA",
    });
    h.setPolicyEpoch(6);
    await expect(
      h.coordinator.submit({
        ticket,
        action: "payment.submit",
        backendNodeId: 77,
        allowedOrigins: ["https://app.example.com"],
        fieldHint: "#pay-btn",
      }),
    ).rejects.toThrow(OpaqueFillError);

    h.setPolicyEpoch(5);
    const escaped = await h.coordinator.submit({
      ticket,
      action: "payment.submit",
      backendNodeId: 77,
      allowedOrigins: ["https://app.example.com"],
      fieldHint: "#pay-btn",
    });
    expect(h.wasScriptDisabledDuringSubmitClick()).toBe(true);
    expect(h.isScriptDisabled()).toBe(false);
    expect(escaped).toEqual({
      status: "origin_escaped",
      committedOrigin: "https://phish.attacker.test",
      runAttention: "NEEDS_YOU",
    });
    expect(h.takeover.getState()).toBe("ESTOPPED");
    expect(h.takeover.getRunAttention()).toBe("NEEDS_YOU");
    expect(h.arbiter.getOwner()).toBe("none");

    const hClickFail = makeFillHarness({
      policyEpoch: 5,
      target: submitTarget,
      submitContext: {
        target: submitTarget,
        extractedAmount: "10.00",
        extractedRecipient: "VendorA",
      },
      failOnClickSubmit: true,
    });
    await expect(
      hClickFail.coordinator.submit({
        ticket,
        action: "payment.submit",
        backendNodeId: 77,
        allowedOrigins: ["https://app.example.com"],
        fieldHint: "#pay-btn",
      }),
    ).rejects.toMatchObject({ code: "E_SUBMIT_UNCERTAIN" });
    expect(hClickFail.arbiter.getOwner()).toBe("none");
    expect(hClickFail.takeover.getRunAttention()).toBe("NEEDS_YOU");
    expect(hClickFail.isScriptDisabled()).toBe(false);

    const hSubmitResumeFail = makeFillHarness({
      policyEpoch: 5,
      target: submitTarget,
      submitContext: {
        target: submitTarget,
        extractedAmount: "10.00",
        extractedRecipient: "VendorA",
      },
      failOnResumeScriptOnce: true,
    });
    await expect(
      hSubmitResumeFail.coordinator.submit({
        ticket,
        action: "payment.submit",
        backendNodeId: 77,
        allowedOrigins: ["https://app.example.com"],
        fieldHint: "#pay-btn",
      }),
    ).rejects.toMatchObject({ code: "E_SUBMIT_UNCERTAIN" });
    expect(hSubmitResumeFail.arbiter.getOwner()).toBe("none");
    expect(hSubmitResumeFail.takeover.getRunAttention()).toBe("NEEDS_YOU");
    expect(hSubmitResumeFail.isScriptDisabled()).toBe(false);

    const hReplay = makeFillHarness({
      policyEpoch: 5,
      target: submitTarget,
      submitContext: {
        target: submitTarget,
        extractedAmount: "10.00",
        extractedRecipient: "VendorA",
      },
      postSubmitState: {
        committedUrl: "https://app.example.com/receipt",
        tlsValid: true,
        navigationInProgress: false,
        frameOrigin: "https://app.example.com",
        isTopLevel: true,
      },
    });
    const firstSubmit = await hReplay.coordinator.submit({
      ticket,
      action: "payment.submit",
      backendNodeId: 77,
      allowedOrigins: ["https://app.example.com"],
      fieldHint: "#pay-btn",
    });
    expect(firstSubmit).toEqual({
      status: "submitted",
      committedOrigin: "https://app.example.com",
    });
    await expect(
      hReplay.coordinator.submit({
        ticket,
        action: "payment.submit",
        backendNodeId: 77,
        allowedOrigins: ["https://app.example.com"],
        fieldHint: "#pay-btn",
      }),
    ).rejects.toMatchObject({ code: "E_COMMIT_GATE_REJECTED" });

    const hInFlight = makeFillHarness({
      policyEpoch: 5,
      target: submitTarget,
      submitContext: {
        target: submitTarget,
        extractedAmount: "10.00",
        extractedRecipient: "VendorA",
      },
      postSubmitState: {
        committedUrl: "https://app.example.com/login",
        tlsValid: true,
        navigationInProgress: true,
        frameOrigin: "https://app.example.com",
        isTopLevel: true,
      },
    });
    const inFlightRes = await hInFlight.coordinator.submit({
      ticket,
      action: "payment.submit",
      backendNodeId: 77,
      allowedOrigins: ["https://app.example.com"],
      fieldHint: "#pay-btn",
    });
    expect(inFlightRes.status).toBe("origin_escaped");
    expect(hInFlight.takeover.getState()).toBe("ESTOPPED");
    expect(hInFlight.takeover.getRunAttention()).toBe("NEEDS_YOU");
  });
});
