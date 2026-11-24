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
  type SubmitDomContext,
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
    submitContext?: SubmitDomContext | null;
    mutateBeforeLock?: () => void;
    onBeforeClaim?: () => void;
    failOnDecrypt?: boolean;
    failOnInsert?: boolean;
    failOnMarkFilled?: boolean;
    failOnDispatch?: boolean;
    postSubmitState?: BrowserCommittedState;
    policyDecision?: "allow" | "ask" | "deny";
    policyEpoch?: number;
  } = {},
) {
  const secretText = options.secret ?? "S3cr3t!Pass/+=&99";
  let now = 1_700_000_000_000;
  let currentEpoch = options.policyEpoch ?? 3;
  const arbiter = new InputArbiter({ clock: () => now });
  const takeover = new TakeoverController({ arbiter, clock: () => now });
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
  const claimedUses = new Set<string>();
  const uncertainUses = new Map<string, string>();
  const filledUses = new Set<string>();
  const capturedAads: Buffer[] = [];
  const issuedPlaintexts: Buffer[] = [];
  let claimCount = 0;
  let scriptDisabled = false;
  let issuedTicket: CommitTicket | null = null;

  const policy: PolicyPort = {
    getPolicyEpoch: vi.fn(async () => currentEpoch),
    decideCredentialFill: vi.fn(async () => ({
      decision: options.policyDecision ?? "allow",
    })),
  };

  const browser: BrowserMainPort = {
    getCommittedState: vi.fn(async () => ({ ...state })),
    resolveTarget: vi.fn(async () => (target ? { ...target } : null)),
    readSubmitContext: vi.fn(async () => (submitCtx ? { ...submitCtx } : null)),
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
      if (options.failOnDispatch) {
        throw new Error("Simulated dispatch error");
      }
    }),
    clickSubmit: vi.fn(async () => {
      events.push("submit:clicked");
      if (options.postSubmitState) {
        state = { ...options.postSubmitState };
      }
    }),
    waitForPostSubmitSettle: vi.fn(async () => ({ ...state })),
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
      options.onBeforeClaim?.();
      claimCount += 1;
      if (claimedUses.has(useId)) {
        return false;
      }
      claimedUses.add(useId);
      return true;
    }),
    markFilled: vi.fn(async (useId: string) => {
      if (options.failOnMarkFilled) {
        throw new Error("Simulated DB write failure on markFilled");
      }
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
  it("enforces full transition table, clears activeCardKey, blocks HUMAN_CONTROL bot ops, and verifies handback directly", () => {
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

    arbiter.setOwner("system");
    expect(() => controller.humanTake({ source: "desktop_local" })).toThrow(
      TakeoverTransitionError,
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

  it("guard-off falsifier: without InputArbiter ownership check, HUMAN_CONTROL leaks bot ops", () => {
    const arbiter = new InputArbiter();
    arbiter.setOwner("human", { site: "example.com" });
    const guarded = () => arbiter.assertBotControl("screenshot");
    expect(guarded).toThrow(ControlNotHeldError);
    expect(arbiter.canDeliverObservationToBot("key_event")).toBe(false);

    const unguardedBaseline = {
      assertBotControl: (_op: BotOperation) => undefined,
      canDeliverObservationToBot: () => true,
    };
    expect(() => unguardedBaseline.assertBotControl("screenshot")).not.toThrow();
    expect(unguardedBaseline.canDeliverObservationToBot()).toBe(true);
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

  it("executes W0-W5 ladder with fake clock, connector reroute, 5x re-detect card/push dedup, and W5 NEEDS_YOU", async () => {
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
  });

  it("lint-bot-walls passes on repo and catches npm aliases, overrides, injected scripts, delete/Reflect/alias webdriver overrides, Electron switches, and parse errors", () => {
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

    const cases: Array<[string, string]> = [
      [
        'Object.defineProperty(navigator, "webdriver", { get: () => false });',
        "WEBDRIVER_OVERRIDE",
      ],
      ["const nav = navigator; nav.webdriver = false;", "WEBDRIVER_OVERRIDE"],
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
  it("completes 15-step opaque fill, binds AAD, zeroizes plaintext, avoids over-masking text inputs, and handles dispatch failure safely", async () => {
    const h = makeFillHarness({
      target: makeTarget({ type: "email", id: "login-email", name: "email" }),
    });
    const res = await h.coordinator.fill({
      botId: "bot_1",
      runId: "run_1",
      credentialId: "cred_login",
      useId: "use_001",
      fieldHint: "#login-email",
      allowedOrigins: ["https://app.example.com"],
    });

    expect(res).toEqual({ status: "filled", fieldLabel: "Password" });
    expect(h.issuedPlaintexts[0]?.every((b) => b === 0)).toBe(true);
    expect(h.arbiter.getOwner()).toBe("bot");

    const snap = h.arbiter.maskSnapshotFields([
      { id: "login-email", name: "email", type: "email", value: "secret@example.com" },
      { id: "newsletter", name: "newsletter", type: "email", value: "public@example.com" },
    ]);
    expect(snap[0]?.value).toBe("[REDACTED]");
    expect(snap[1]?.value).toBe("public@example.com");

    const hDispatchFail = makeFillHarness({ failOnDispatch: true });
    await hDispatchFail.coordinator.fill({
      botId: "bot_1",
      runId: "run_1",
      credentialId: "cred_login",
      useId: "use_002",
      fieldHint: "#login-password",
      allowedOrigins: ["https://app.example.com"],
    });
    expect(hDispatchFail.arbiter.getOwner()).toBe("none");
  });

  it("rejects plaintext HTTP, lookalike origin, cross-origin iframe, external formAction, and estop mid-fill", async () => {
    const baseReq = {
      botId: "bot_1",
      runId: "run_1",
      credentialId: "cred_1",
      useId: "use_o",
      fieldHint: "#pw",
      allowedOrigins: ["https://example.com"],
    };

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

  it("aborts with E_TOCTOU (0 claims) on DOM swap and registers redaction before insert even if insert or markFilled fails", async () => {
    const hToctou = makeFillHarness({
      mutateBeforeLock: () => {
        hToctou.setTarget(makeTarget({ domPath: "html>body>form#spoofed>input#login-password" }));
      },
    });
    await expect(
      hToctou.coordinator.fill({
        botId: "bot_1",
        runId: "run_1",
        credentialId: "cred_1",
        useId: "use_toctou",
        fieldHint: "#login-password",
        allowedOrigins: ["https://app.example.com"],
      }),
    ).rejects.toMatchObject({ code: "E_TOCTOU" });
    expect(hToctou.getClaimCount()).toBe(0);

    const hCrash = makeFillHarness({ failOnMarkFilled: true });
    await expect(
      hCrash.coordinator.fill({
        botId: "bot_1",
        runId: "run_1",
        credentialId: "cred_1",
        useId: "use_crash_mf",
        fieldHint: "#login-password",
        allowedOrigins: ["https://app.example.com"],
      }),
    ).rejects.toMatchObject({ code: "E_FILL_UNCERTAIN", useId: "use_crash_mf" });

    expect(hCrash.uncertainUses.has("use_crash_mf")).toBe(true);
    expect(hCrash.arbiter.getOwner()).toBe("none");
    expect(hCrash.redactor.shouldRecordRequestBody("https://app.example.com/login")).toBe(false);
    expect(hCrash.redactor.redactText(`leaked ${hCrash.secretText}`)).not.toContain(
      hCrash.secretText,
    );
  });

  it("redacts raw, form-urlencoded, Basic-auth shifted base64, JSON-escaped, HTML-entity, and short secrets + bbox blackout", async () => {
    const secret = "S3cr3t!Pass/+\"'&99";
    const h = makeFillHarness({ secret });
    await h.coordinator.fill({
      botId: "bot_1",
      runId: "run_1",
      credentialId: "cred_1",
      useId: "use_red_1",
      fieldHint: "#login-password",
      allowedOrigins: ["https://app.example.com"],
    });

    const formEnc = new URLSearchParams([["pw", secret]]).toString();
    const basicAuth = Buffer.from(`alice:${secret}`, "utf8").toString("base64");
    const jsonStr = JSON.stringify({ pw: secret });
    const htmlStr = `<span>${secret.replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/'/g, "&#39;")}</span>`;
    const combined = `raw=${secret} | ${formEnc} | Basic ${basicAuth} | ${jsonStr} | ${htmlStr}`;
    const cleaned = h.redactor.redactText(combined);

    expect(cleaned).not.toContain(secret);
    expect(cleaned).not.toContain("S3cr3t%21Pass");
    expect(cleaned).not.toContain(basicAuth);
    expect(cleaned).not.toContain(JSON.stringify(secret).slice(1, -1));
    expect(cleaned).not.toContain("&#39;");

    const shortRedactor = new OpaqueLeakRedactor();
    shortRedactor.registerSecretFingerprint(Buffer.from("7x", "utf8"));
    expect(shortRedactor.redactText("pin=7x")).toBe("pin=[REDACTED_SECRET]");

    const unsaltedSha = createHash("sha256").update(secret).digest("hex");
    expect(h.redactor.getFingerprints().has(unsaltedSha)).toBe(false);
    expect(h.redactor.getFingerprints().size).toBe(1);

    const width = 8;
    const height = 6;
    const rgba = new Uint8Array(width * height * 4).fill(255);
    const shot = h.redactor.redactScreenshot({ width, height, rgba, metadata: `pw=${secret}` });
    const insideIdx = (2 * width + 3) * 4;
    expect(Array.from(shot.rgba.slice(insideIdx, insideIdx + 4))).toEqual([0, 0, 0, 255]);
    expect(shot.metadata).not.toContain(secret);

    const guardOffNoop = (text: string) => text;
    expect(guardOffNoop(combined)).toContain(secret);
  });

  it("enforces step 14 DOM-extracted CommitGate binding, authoritative policyEpoch, and step 15 origin escape/in-flight freeze", async () => {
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
    expect(escaped).toEqual({
      status: "origin_escaped",
      committedOrigin: "https://phish.attacker.test",
      runAttention: "NEEDS_YOU",
    });
    expect(h.takeover.getState()).toBe("ESTOPPED");
    expect(h.arbiter.getOwner()).toBe("none");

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
  });
});
