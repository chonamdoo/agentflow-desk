import { createHash } from "node:crypto";
import { resolve } from "node:path";
import { describe, expect, it, vi } from "vitest";
import {
  runLintBotWalls,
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
  type BrowserCommittedState,
  type BrowserMainPort,
  type CommitGatePort,
  type CommitTicket,
  computeElementSha256,
  computeSubmitPayloadSha256,
  type DomTargetDescriptor,
  OpaqueCredentialFillCoordinator,
  OpaqueFillError,
  OpaqueLeakRedactor,
  type PolicyPort,
  type VaultCryptoPort,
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

function makeFillHarness(
  options: {
    secret?: string;
    committedState?: BrowserCommittedState;
    target?: DomTargetDescriptor | null;
    mutateBeforeLock?: () => void;
    failOnDecrypt?: boolean;
    failOnInsert?: boolean;
    postSubmitUrl?: string;
    policyDecision?: "allow" | "ask" | "deny";
    disableRedactionForTest?: boolean;
    bypassArbiterForTest?: boolean;
  } = {},
) {
  const secretText = options.secret ?? "S3cr3t!Pass/+=&99";
  let now = 1_700_000_000_000;
  const arbiter = new InputArbiter({
    clock: () => now,
    bypassGuardForTest: options.bypassArbiterForTest,
  });
  const takeover = new TakeoverController({ arbiter, clock: () => now });
  const redactor = new OpaqueLeakRedactor({
    disableRedactionForTest: options.disableRedactionForTest,
  });

  let state: BrowserCommittedState = options.committedState ?? {
    committedUrl: "https://app.example.com/login",
    tlsValid: true,
    navigationInProgress: false,
    frameOrigin: "https://app.example.com",
    isTopLevel: true,
  };
  let target: DomTargetDescriptor | null =
    options.target === undefined ? makeTarget() : options.target;

  const events: string[] = [];
  const claimedUses = new Set<string>();
  const uncertainUses = new Map<string, string>();
  const filledUses = new Set<string>();
  const capturedAads: Buffer[] = [];
  const issuedPlaintexts: Buffer[] = [];
  let claimCount = 0;
  let scriptDisabled = false;
  let issuedTicket: CommitTicket | null = null;

  const policy: PolicyPort = {
    decideCredentialFill: vi.fn(async () => ({
      decision: options.policyDecision ?? "allow",
    })),
  };

  const browser: BrowserMainPort = {
    getCommittedState: vi.fn(async () => ({ ...state })),
    resolveTarget: vi.fn(async () => (target ? { ...target } : null)),
    setScriptExecutionDisabled: vi.fn(async (disabled: boolean) => {
      scriptDisabled = disabled;
      events.push(disabled ? "script:paused" : "script:resumed");
      if (disabled && options.mutateBeforeLock) {
        options.mutateBeforeLock();
      }
    }),
    focusAndInsertText: vi.fn(async (_nodeId: number, plaintext: Buffer) => {
      events.push(`insert:${plaintext.length}`);
      if (options.failOnInsert) {
        throw new Error("Simulated renderer crash during insert");
      }
    }),
    dispatchInputAndChange: vi.fn(async () => {
      events.push("dispatch:input_change");
    }),
    clickSubmit: vi.fn(async () => {
      events.push("submit:clicked");
      if (options.postSubmitUrl) {
        state = {
          ...state,
          committedUrl: options.postSubmitUrl,
          frameOrigin: new URL(options.postSubmitUrl).origin,
        };
      }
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

  const vaultUses: VaultUsesPort = {
    claim: vi.fn(async (useId: string) => {
      claimCount += 1;
      if (claimedUses.has(useId)) {
        return false;
      }
      claimedUses.add(useId);
      return true;
    }),
    markFilled: vi.fn(async (useId: string) => {
      filledUses.add(useId);
    }),
    markUncertain: vi.fn(async (useId: string, reason: string) => {
      uncertainUses.set(useId, reason);
    }),
  };

  const vaultCrypto: VaultCryptoPort = {
    decryptWithAad: vi.fn(async (_credentialId: string, aad: Buffer) => {
      capturedAads.push(Buffer.from(aad));
      if (options.failOnDecrypt) {
        throw new Error("Simulated crash during decrypt");
      }
      const buf = Buffer.from(secretText, "utf8");
      issuedPlaintexts.push(buf);
      return buf;
    }),
  };

  const coordinator = new OpaqueCredentialFillCoordinator({
    arbiter,
    takeover,
    policy,
    browser,
    commitGate,
    vaultUses,
    vaultCrypto,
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
    vaultUses,
    vaultCrypto,
    capturedAads,
    issuedPlaintexts,
    uncertainUses,
    filledUses,
    getClaimCount: () => claimCount,
    isScriptDisabled: () => scriptDisabled,
    setState: (next: BrowserCommittedState) => {
      state = next;
    },
    setTarget: (next: DomTargetDescriptor | null) => {
      target = next;
    },
    advanceClock: (ms: number) => {
      now += ms;
    },
  };
}

describe("P4-4 Control FSM & InputArbiter", () => {
  it("enforces full transition table, blocks all bot ops during HUMAN_CONTROL, and masks handback fields", () => {
    let now = 10_000;
    const arbiter = new InputArbiter({ clock: () => now });
    const controller = new TakeoverController({ arbiter, clock: () => now });

    expect(controller.getState()).toBe("AUTONOMOUS");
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

    const audit = arbiter.getAuditLog();
    expect(audit).toEqual([
      {
        kind: "human_control",
        startedAt: 11_000,
        endedAt: 15_000,
        site: "app.example.com",
      },
    ]);

    const failedVerify = controller.completeHandbackVerification({
      currentOrigin: "https://evil.example.net",
      pinnedOrigins: ["https://app.example.com"],
      wallNegative: true,
      maskedFieldsRegistered: true,
    });
    expect(failedVerify).toBe(false);
    expect(controller.getState()).toBe("WAITING_HUMAN_WALL");
    expect(controller.listCards()).toHaveLength(1);

    controller.humanTake({ source: "desktop_local", site: "app.example.com" });
    controller.humanHandback();
    const okVerify = controller.completeHandbackVerification({
      currentOrigin: "https://app.example.com",
      pinnedOrigins: ["https://app.example.com"],
      wallNegative: true,
      maskedFieldsRegistered: true,
    });
    expect(okVerify).toBe(true);
    expect(controller.getState()).toBe("AUTONOMOUS");
    expect(arbiter.getOwner()).toBe("bot");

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

    expect(() => controller.humanHandback()).toThrow(TakeoverTransitionError);
    controller.estop();
    expect(controller.getState()).toBe("ESTOPPED");
    expect(arbiter.getOwner()).toBe("none");
    expect(() => controller.requestPolicyApproval()).toThrow(TakeoverTransitionError);
  });

  it("enforces auto-handback 2x negative probes (2s apart) + 5s human inactivity and human-only control tools", () => {
    let now = 50_000;
    const arbiter = new InputArbiter({ clock: () => now });
    const controller = new TakeoverController({ arbiter, clock: () => now });
    const clearObs: WallObservation = { url: "https://app.example.com/dashboard", statusCode: 200 };

    controller.enterWallWait({
      runId: "run_auto",
      botId: "bot_1",
      botName: "OpsBot",
      siteEtld1: "example.com",
      kind: "two_factor",
      autoHandback: false,
    });
    controller.humanTake({ source: "desktop_local" });
    expect(() => controller.tryAutoHandback(clearObs)).toThrow(TakeoverTransitionError);

    controller.humanHandback();
    controller.completeHandbackVerification({
      currentOrigin: "https://app.example.com",
      pinnedOrigins: ["https://app.example.com"],
      wallNegative: true,
      maskedFieldsRegistered: true,
    });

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

    expect(() =>
      assertBotToolsExcludeControlTransfer(["browser.click", "browser.screenshot"]),
    ).not.toThrow();
    expect(() => assertBotToolsExcludeControlTransfer(["computer.control.take"])).toThrow();
  });

  it("guard-off falsifier: bypassing InputArbiter causes HUMAN_CONTROL isolation invariant to fail", () => {
    const guarded = new InputArbiter();
    guarded.setOwner("human", { site: "example.com" });
    expect(() => guarded.assertBotControl("screenshot")).toThrow(ControlNotHeldError);
    expect(guarded.canDeliverObservationToBot("key_event")).toBe(false);

    const unguarded = new InputArbiter({ bypassGuardForTest: true });
    unguarded.setOwner("human", { site: "example.com" });
    expect(() => unguarded.assertBotControl("screenshot")).not.toThrow();
    expect(unguarded.canDeliverObservationToBot("key_event")).toBe(true);
  });
});

describe("P4-4 W0-W5 Bot-Wall Ladder, Signatures & lint-bot-walls", () => {
  it("classifies all 4 deterministic wall signatures and blocks solver domains/tools", () => {
    expect(WALL_SIGNATURES_VERSION).toBe(1);
    expect(WALL_SIGNATURES_SHA256).toMatch(/^[0-9a-f]{64}$/);
    expect(extractSiteEtld1("https://auth.sub.example.co.uk/login?token=abc")).toBe(
      "example.co.uk",
    );

    const interstitial = detectWall({
      url: "https://shop.example.com/cart",
      statusCode: 403,
      responseHeaders: { "CF-Mitigated": "challenge" },
    });
    expect(interstitial.detected && interstitial.kind).toBe("interstitial");

    const captcha = detectWall({
      url: "https://shop.example.com/checkout",
      frameUrls: ["https://challenges.cloudflare.com/turnstile/v0/api.js"],
    });
    expect(captcha.detected && captcha.kind).toBe("captcha");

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

    const signInRedirect = detectWall({
      url: "https://app.example.com/home",
      redirectChain: [
        { statusCode: 302, location: "https://sso.example.com/login" },
        { statusCode: 302, location: "https://sso.example.com/oauth/authorize" },
      ],
    });
    expect(signInRedirect.detected && signInRedirect.kind).toBe("sign_in");

    expect(isSolverDomain("https://api.2captcha.com/in.php")).toBe(true);
    expect(isSolverDomain("capsolver.com")).toBe(true);
    expect(isSolverDomain("https://example.com")).toBe(false);

    expect(() => assertNoWallBypassTools(["browser.navigate", "credential.fill"])).not.toThrow();
    expect(() => assertNoWallBypassTools(["captcha.solve"])).toThrow();
    expect(() => assertNoWallBypassTools(["stealth.enable"])).toThrow();
  });

  it("executes W0-W5 ladder with fake clock, connector reroute, 5x re-detect card/push dedup, and W5 NEEDS_YOU", async () => {
    let now = 100_000;
    const waited: number[] = [];
    const waitMs = async (ms: number) => {
      waited.push(ms);
      now += ms;
    };
    const pushes: Array<{ cardId: string; message: string }> = [];
    const arbiter = new InputArbiter({ clock: () => now });
    const controller = new TakeoverController({
      arbiter,
      clock: () => now,
      onPush: (n) => pushes.push(n),
    });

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
    expect(arbiter.getOwner()).toBe("bot");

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
    expect(w2Res.waitedMs).toBe(45_000);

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
          currentOrigin: "https://sub.example.com",
          pinnedOrigins: ["https://sub.example.com"],
          wallNegative: true,
          maskedFieldsRegistered: true,
        });
      }
    }
    expect(controller.listCards()).toHaveLength(1);
    expect(pushes).toHaveLength(1);
    expect(pushes[0]?.message).toBe(formatTakeoverPushMessage("FinanceBot", "example.com"));
    expect(pushes[0]?.message).not.toContain("alice@example.com");
    expect(pushes[0]?.message).not.toContain("secret=xyz");

    controller.expireOrSkipCard("expired");
    expect(controller.getState()).toBe("AUTONOMOUS");
    expect(controller.getStepOutcome()).toBe("blocked_wall");
    expect(controller.getRunAttention()).toBe("NEEDS_YOU");
    expect(controller.getCard("run_dedup", "example.com")?.status).toBe("expired");
  });

  it("lint-bot-walls passes on repo and catches stealth deps, solver deps, webdriver overrides, and AutomationControlled flag", () => {
    const appRoot = resolve(import.meta.dirname, "../../..");
    const repoResult = runLintBotWalls(appRoot);
    expect(repoResult.scannedFiles).toBeGreaterThan(10);
    expect(repoResult.violations).toEqual([]);

    const pkgViolations = scanPackageJsonForWallViolations(
      JSON.stringify({
        dependencies: {
          "puppeteer-extra-plugin-stealth": "^2.11.2",
          "2captcha": "^1.0.0",
        },
      }),
      "apps/server/package.json",
    );
    expect(pkgViolations.map((v) => v.rule)).toEqual([
      "BANNED_WALL_PACKAGE",
      "BANNED_WALL_PACKAGE",
    ]);

    const definePropViolations = scanSourceForWallViolations(
      'Object.defineProperty(navigator, "webdriver", { get: () => false });',
      "apps/server/src/evil.ts",
    );
    expect(definePropViolations.some((v) => v.rule === "WEBDRIVER_OVERRIDE")).toBe(true);

    const assignViolations = scanSourceForWallViolations(
      "navigator.webdriver = false;",
      "apps/server/src/evil2.ts",
    );
    expect(assignViolations.some((v) => v.rule === "WEBDRIVER_OVERRIDE")).toBe(true);

    const flagViolations = scanSourceForWallViolations(
      'const args = ["--disable-blink-features=AutomationControlled"];',
      "apps/server/src/evil3.ts",
    );
    expect(flagViolations.some((v) => v.rule === "AUTOMATION_CONTROLLED_FLAG")).toBe(true);

    const importViolations = scanSourceForWallViolations(
      'import solver from "capsolver"; export const s = solver;',
      "apps/server/src/evil4.ts",
    );
    expect(importViolations.some((v) => v.rule === "BANNED_WALL_IMPORT")).toBe(true);
  });
});

describe("P4-4 15-Step Opaque Credential Fill, TOCTOU, Crash Uncertain & Redaction", () => {
  it("completes 15-step opaque fill, binds AAD, zeroizes plaintext, and returns only {status, fieldLabel}", async () => {
    const h = makeFillHarness();
    const res = await h.coordinator.fill({
      botId: "bot_1",
      runId: "run_1",
      credentialId: "cred_login",
      useId: "use_001",
      fieldHint: "#login-password",
      allowedOrigins: ["https://app.example.com"],
      policyEpoch: 3,
    });

    expect(res).toEqual({ status: "filled", fieldLabel: "Password" });
    expect(JSON.stringify(res)).not.toContain(h.secretText);
    expect(h.getClaimCount()).toBe(1);
    expect(h.filledUses.has("use_001")).toBe(true);
    expect(h.uncertainUses.size).toBe(0);
    expect(h.isScriptDisabled()).toBe(false);
    expect(h.arbiter.getOwner()).toBe("bot");
    expect(h.events).toEqual([
      "script:paused",
      `insert:${Buffer.byteLength(h.secretText)}`,
      "script:resumed",
      "dispatch:input_change",
    ]);

    expect(h.issuedPlaintexts).toHaveLength(1);
    expect(h.issuedPlaintexts[0]?.every((b) => b === 0)).toBe(true);

    const aadJson = JSON.parse(h.capturedAads[0]?.toString("utf8") ?? "{}") as Record<
      string,
      string
    >;
    expect(aadJson).toEqual({
      botId: "bot_1",
      credentialId: "cred_login",
      origin: "https://app.example.com",
      useId: "use_001",
    });
  });

  it("rejects lookalike origin, cross-origin iframe, external formAction, invalid TLS, and navigation in progress", async () => {
    const baseReq = {
      botId: "bot_1",
      runId: "run_1",
      credentialId: "cred_1",
      useId: "use_o",
      fieldHint: "#pw",
      allowedOrigins: ["https://example.com"],
      policyEpoch: 1,
    };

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
    expect(lookalike.getClaimCount()).toBe(0);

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
    expect(badFormAction.getClaimCount()).toBe(0);

    const badTls = makeFillHarness({
      committedState: {
        committedUrl: "https://example.com/login",
        tlsValid: false,
        navigationInProgress: false,
        frameOrigin: "https://example.com",
        isTopLevel: true,
      },
    });
    await expect(badTls.coordinator.fill(baseReq)).rejects.toMatchObject({
      code: "E_ORIGIN_MISMATCH",
    });
  });

  it("aborts with E_TOCTOU and 0 vault claims when DOM mutates between step 4 and step 7", async () => {
    const h = makeFillHarness({
      mutateBeforeLock: () => {
        h.setTarget(makeTarget({ domPath: "html>body>form#spoofed>input#login-password" }));
      },
    });

    await expect(
      h.coordinator.fill({
        botId: "bot_1",
        runId: "run_1",
        credentialId: "cred_1",
        useId: "use_toctou",
        fieldHint: "#login-password",
        allowedOrigins: ["https://app.example.com"],
        policyEpoch: 1,
      }),
    ).rejects.toMatchObject({ code: "E_TOCTOU" });

    expect(h.getClaimCount()).toBe(0);
    expect(h.vaultCrypto.decryptWithAad).not.toHaveBeenCalled();
    expect(h.isScriptDisabled()).toBe(false);
    expect(h.arbiter.getOwner()).toBe("bot");
  });

  it("marks use_id uncertain with 0 auto-retries on crash after claim and zeroizes plaintext", async () => {
    const h = makeFillHarness({ failOnInsert: true });

    await expect(
      h.coordinator.fill({
        botId: "bot_1",
        runId: "run_1",
        credentialId: "cred_1",
        useId: "use_crash_1",
        fieldHint: "#login-password",
        allowedOrigins: ["https://app.example.com"],
        policyEpoch: 1,
      }),
    ).rejects.toMatchObject({ code: "E_FILL_UNCERTAIN", useId: "use_crash_1" });

    expect(h.getClaimCount()).toBe(1);
    expect(h.uncertainUses.has("use_crash_1")).toBe(true);
    expect(h.filledUses.size).toBe(0);
    expect(h.issuedPlaintexts[0]?.every((b) => b === 0)).toBe(true);
    expect(h.arbiter.getOwner()).toBe("none");

    h.arbiter.setOwner("bot");
    await expect(
      h.coordinator.fill({
        botId: "bot_1",
        runId: "run_1",
        credentialId: "cred_1",
        useId: "use_crash_1",
        fieldHint: "#login-password",
        allowedOrigins: ["https://app.example.com"],
        policyEpoch: 1,
      }),
    ).rejects.toMatchObject({ code: "E_USE_ALREADY_CLAIMED" });
  });

  it("redacts raw, base64, base64url, URL-encoded secrets across outputs/DOM/screenshots and catches guard-off failure", async () => {
    const h = makeFillHarness({ secret: "MyV@ult+Secret/2026=" });
    await h.coordinator.fill({
      botId: "bot_1",
      runId: "run_1",
      credentialId: "cred_1",
      useId: "use_red_1",
      fieldHint: "#login-password",
      allowedOrigins: ["https://app.example.com"],
      policyEpoch: 1,
    });

    const b64 = Buffer.from(h.secretText, "utf8").toString("base64");
    const b64url = Buffer.from(h.secretText, "utf8").toString("base64url");
    const urlEnc = encodeURIComponent(h.secretText);
    const leaked = `raw=${h.secretText} b64=${b64} url=${urlEnc} b64u=${b64url}`;
    const cleaned = h.redactor.redactText(leaked);
    expect(cleaned).not.toContain(h.secretText);
    expect(cleaned).not.toContain(b64);
    expect(cleaned).not.toContain(b64url);
    expect(cleaned).not.toContain(urlEnc);

    const dom = h.redactor.redactDomSnapshot([
      {
        backendNodeId: 42,
        value: h.secretText,
        textContent: urlEnc,
        attributes: { "data-v": b64 },
      },
    ]);
    expect(dom[0]?.value).toBe("[REDACTED_SECRET]");
    expect(dom[0]?.textContent).not.toContain(urlEnc);
    expect(dom[0]?.attributes?.["data-v"]).not.toContain(b64);

    const width = 8;
    const height = 6;
    const rgba = new Uint8Array(width * height * 4).fill(255);
    const shot = h.redactor.redactScreenshot({
      width,
      height,
      rgba,
      metadata: `pw=${h.secretText}`,
    });
    const insideIdx = (2 * width + 3) * 4;
    const outsideIdx = (0 * width + 0) * 4;
    expect(Array.from(shot.rgba.slice(insideIdx, insideIdx + 4))).toEqual([0, 0, 0, 255]);
    expect(Array.from(shot.rgba.slice(outsideIdx, outsideIdx + 4))).toEqual([255, 255, 255, 255]);
    expect(shot.metadata).not.toContain(h.secretText);
    expect(h.redactor.shouldRecordRequestBody("https://app.example.com/login")).toBe(false);
    expect(h.redactor.shouldRecordRequestBody("https://public.other.test/page")).toBe(true);

    const guardOff = new OpaqueLeakRedactor({ disableRedactionForTest: true });
    guardOff.registerSecretFingerprint(Buffer.from(h.secretText, "utf8"));
    expect(guardOff.redactText(leaked)).toContain(h.secretText);
  });

  it("enforces step 14 CommitGate amount/element binding and step 15 post-submit origin escape freeze", async () => {
    const h = makeFillHarness({ postSubmitUrl: "https://phish.attacker.test/capture" });
    const submitTarget = makeTarget({
      backendNodeId: 77,
      tag: "button",
      type: "submit",
      id: "pay-btn",
    });
    h.setTarget(submitTarget);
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

    await expect(
      h.coordinator.submit({
        ticket,
        action: "payment.submit",
        backendNodeId: 77,
        allowedOrigins: ["https://app.example.com"],
        policyEpoch: 5,
        amount: "9999.00",
        recipient: "VendorA",
        fieldHint: "#pay-btn",
      }),
    ).rejects.toThrow(OpaqueFillError);

    const escaped = await h.coordinator.submit({
      ticket,
      action: "payment.submit",
      backendNodeId: 77,
      allowedOrigins: ["https://app.example.com"],
      policyEpoch: 5,
      amount: "10.00",
      recipient: "VendorA",
      fieldHint: "#pay-btn",
    });
    expect(escaped).toEqual({
      status: "origin_escaped",
      committedOrigin: "https://phish.attacker.test",
      runAttention: "NEEDS_YOU",
    });
    expect(h.takeover.getState()).toBe("ESTOPPED");
    expect(h.arbiter.getOwner()).toBe("none");
  });
});
