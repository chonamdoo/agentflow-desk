import { randomBytes } from "node:crypto";
import { mkdirSync, mkdtempSync, rmSync, statSync } from "node:fs";
import { createServer as createHttpServer, request as httpRequest } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { type ToolCaller, ToolRegistry } from "../src/mcp/registry";
import {
  type BrowserTargetBinding,
  type ComputerBrowserStep,
  ComputerCommitGate,
  commits,
  computeBrowserTargetBinding,
  createComputerCommitTool,
} from "../src/mcp/tools/computer-commit-gate";
import {
  assertDestinationAllowed,
  createSafeEgressGuard,
  createSafeLookup,
  type DnsResolveAll,
  inetAtonIPv4,
  ipv4IntToString,
  type SafeEgressGuard,
  SsrfBlockedError,
  type ValidatedDestination,
} from "../src/security/ssrf-policy";
import {
  buildSafeWorkerEnv,
  MIN_VAULT_SECRET_LENGTH,
  redactVaultSecrets,
  sealVaultValue,
  unsealVaultValue,
  type VaultAadBinding,
  VaultCryptoError,
} from "../src/security/vault-crypto";
import { VaultPreDispatchError, VaultUseStore } from "../src/security/vault-uses";
import type { AppServices } from "../src/services/container";
import { ServiceError } from "../src/services/errors";

const PUBLIC_DNS: DnsResolveAll = async () => [{ address: "93.184.216.34", family: 4 }];

const tempDirs: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function makeCaller(role: ToolCaller["role"], sessionId = ""): ToolCaller {
  return {
    role,
    sessionId,
    projectId: null,
    caller: "mcp",
    signal: new AbortController().signal,
  };
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("B3: deterministic commits(step) and browser commit target-binding gate", () => {
  it("classifies read-only steps as non-committing and mutating/submitting steps as committing", () => {
    const nonCommitting: ComputerBrowserStep[] = [
      { action: "navigate", url: "https://example.com/" },
      { action: "navigate", url: "https://example.com/", method: "GET" },
      { action: "snapshot", url: "https://example.com/" },
      { action: "screenshot", url: "https://example.com/" },
      { action: "scroll", url: "https://example.com/" },
      { action: "type", url: "https://example.com/", selector: "#q", text: "plain query" },
      { action: "press", url: "https://example.com/", key: "Tab" },
      { action: "press", url: "https://example.com/", key: "Escape" },
    ];
    for (const step of nonCommitting) {
      expect(commits(step)).toBe(false);
    }

    const committing: ComputerBrowserStep[] = [
      { action: "form_post", url: "https://example.com/checkout" },
      { action: "upload", url: "https://example.com/upload", fileNames: ["invoice.pdf"] },
      { action: "sign_in", url: "https://example.com/login", vaultId: "v-1" },
      { action: "pay", url: "https://example.com/pay" },
      { action: "accept_dialog", url: "https://example.com/confirm", dialogMessage: "Delete?" },
      { action: "drag", url: "https://example.com/board", selector: "#card" },
      { action: "select", url: "https://example.com/form", selector: "#country" },
      { action: "check", url: "https://example.com/form", selector: "#agree" },
      { action: "uncheck", url: "https://example.com/form", selector: "#opt" },
      { action: "click", url: "https://example.com/checkout", selector: "button[type=submit]" },
      { action: "click", url: "https://example.com/checkout", selector: "#pay", readOnly: true },
      { action: "type", url: "https://example.com/search", text: "submit now\n" },
      { action: "type", url: "https://example.com/search", text: "ok", submitsForm: true },
      { action: "press", url: "https://example.com/form", key: "Enter" },
      { action: "press", url: "https://example.com/form", key: "Return" },
      { action: "press", url: "https://example.com/form", key: "NumpadEnter" },
      { action: "press", url: "https://example.com/form", key: "Space" },
      { action: "press", url: "https://example.com/form", key: "ArrowDown" },
      {
        action: "press",
        url: "https://example.com/form",
        selector: "#amount-select",
        key: "ArrowDown",
      },
      { action: "press", url: "https://example.com/form", key: "Home" },
      { action: "press", url: "https://example.com/form" },
      { action: "navigate", url: "https://example.com/submit", method: "POST" },
      { action: "snapshot", url: "https://example.com/submit", method: "POST" },
      { action: "evaluate", url: "https://example.com/", readOnly: true, scriptWrites: false },
      { action: "evaluate", url: "https://example.com/", readOnly: true, scriptWrites: true },
      { action: "evaluate", url: "https://example.com/" },
      { action: "type", url: "https://example.com/", text: "hi", vaultId: "vault-bank" },
      { action: "snapshot", url: "https://example.com/", fileNames: ["id.pdf"] },
      { action: "snapshot", url: "https://example.com/", formAction: "https://example.com/post" },
    ];
    for (const step of committing) {
      expect(commits(step)).toBe(true);
    }

    for (const badUrl of ["javascript:alert(1)", "data:text/html,<h1>x</h1>"]) {
      try {
        computeBrowserTargetBinding({ action: "navigate", url: badUrl });
        expect.unreachable(`non-http(s) URL must be rejected: ${badUrl}`);
      } catch (error) {
        expect(error).toBeInstanceOf(ServiceError);
        expect((error as ServiceError).status).toBe(400);
        expect((error as ServiceError).code).toBe("invalid_step_url");
      }
      try {
        computeBrowserTargetBinding({
          action: "form_post",
          url: "https://example.com/form",
          formAction: badUrl,
        });
        expect.unreachable(`non-http(s) formAction must be rejected: ${badUrl}`);
      } catch (error) {
        expect(error).toBeInstanceOf(ServiceError);
        expect((error as ServiceError).status).toBe(400);
        expect((error as ServiceError).code).toBe("invalid_step_url");
      }
    }

    const relBinding = computeBrowserTargetBinding({
      action: "form_post",
      url: "https://example.com/cart/checkout",
      formAction: "/submit",
      args: { b: 2, a: 1 },
    });
    const absBinding = computeBrowserTargetBinding({
      action: "form_post",
      url: "https://example.com/cart/checkout",
      formAction: "https://example.com/submit",
      args: { a: 1, b: 2 },
    });
    expect(relBinding.targetHash).toBe(absBinding.targetHash);
  });

  it("blocks unapproved commit steps, allows single-use approved execution, and rejects replay/cross-session/denied/expired tokens", () => {
    let clock = 1_700_000_000_000;
    const gate = new ComputerCommitGate({ ttlMs: 10_000, now: () => clock });
    const step: ComputerBrowserStep = {
      action: "form_post",
      url: "https://shop.example/checkout",
      selector: "#submit-order",
      ref: "btn-1",
    };

    expect(() => gate.assertAndConsumeApproval(step, { sessionId: "sess-a" })).toThrowError(
      ServiceError,
    );
    try {
      gate.assertAndConsumeApproval(step, { sessionId: "sess-a" });
    } catch (error) {
      expect(error).toBeInstanceOf(ServiceError);
      expect((error as ServiceError).status).toBe(403);
      expect((error as ServiceError).code).toBe("approval_required");
    }

    const req = gate.requestApproval(step, { sessionId: "sess-a", runId: "run-1" });
    const { approvalToken } = gate.approve(req.approvalId);

    let unknownMsg = "";
    try {
      gate.assertAndConsumeApproval(step, { sessionId: "sess-a", approvalToken: "cba_unknown" });
      expect.unreachable("unknown approval token must fail");
    } catch (error) {
      unknownMsg = (error as ServiceError).message;
    }

    try {
      gate.assertAndConsumeApproval(step, { sessionId: "sess-b", approvalToken });
      expect.unreachable("cross-session approval token must fail");
    } catch (error) {
      expect((error as ServiceError).status).toBe(403);
      expect((error as ServiceError).code).toBe("invalid_approval_token");
      expect((error as ServiceError).message).toBe(unknownMsg);
    }

    const consumed = gate.assertAndConsumeApproval(step, { sessionId: "sess-a", approvalToken });
    expect(consumed.requiresApproval).toBe(true);
    expect(consumed.approvalId).toBe(req.approvalId);
    expect(gate.get(req.approvalId)?.status).toBe("consumed");

    try {
      gate.assertAndConsumeApproval(step, { sessionId: "sess-a", approvalToken });
      expect.unreachable("replayed approval token must fail");
    } catch (error) {
      expect((error as ServiceError).status).toBe(403);
      expect((error as ServiceError).code).toBe("invalid_approval_token");
    }

    const deniedReq = gate.requestApproval(step, { sessionId: "sess-a" });
    const deniedApproved = gate.approve(deniedReq.approvalId);
    gate.deny(deniedReq.approvalId);
    expect(() =>
      gate.assertAndConsumeApproval(step, {
        sessionId: "sess-a",
        approvalToken: deniedApproved.approvalToken,
      }),
    ).toThrowError(ServiceError);

    const expReq = gate.requestApproval(step, { sessionId: "sess-a" });
    const expApproved = gate.approve(expReq.approvalId);
    clock += 10_001;
    try {
      gate.assertAndConsumeApproval(step, {
        sessionId: "sess-a",
        approvalToken: expApproved.approvalToken,
      });
      expect.unreachable("expired approval token must fail");
    } catch (error) {
      expect((error as ServiceError).status).toBe(403);
      expect((error as ServiceError).code).toBe("approval_expired");
    }

    const boundedGate = new ComputerCommitGate({ ttlMs: 1_000, maxEntries: 2, now: () => clock });
    boundedGate.requestApproval(step, { sessionId: "sess-a" });
    boundedGate.requestApproval(step, { sessionId: "sess-a" });
    try {
      boundedGate.requestApproval(step, { sessionId: "sess-a" });
      expect.unreachable("capacity-exceeded gate must reject");
    } catch (error) {
      expect((error as ServiceError).status).toBe(409);
      expect((error as ServiceError).code).toBe("approval_capacity_exceeded");
    }
    clock += 1_001;
    expect(boundedGate.requestApproval(step, { sessionId: "sess-a" }).status).toBe("pending");

    let nonFiniteClock = 1_700_000_000_000;
    const clampedGate = new ComputerCommitGate({
      ttlMs: Number.NaN,
      maxEntries: Number.NaN,
      now: () => nonFiniteClock,
    });
    const clampedReq = clampedGate.requestApproval(step, { sessionId: "sess-a" });
    expect(Number.isFinite(clampedReq.expiresAt)).toBe(true);
    const clampedApproved = clampedGate.approve(clampedReq.approvalId);
    nonFiniteClock += 5 * 60_000 + 1;
    try {
      clampedGate.assertAndConsumeApproval(step, {
        sessionId: "sess-a",
        approvalToken: clampedApproved.approvalToken,
      });
      expect.unreachable("clamped default TTL must expire");
    } catch (error) {
      expect((error as ServiceError).status).toBe(403);
      expect((error as ServiceError).code).toBe("approval_expired");
    }

    const infGate = new ComputerCommitGate({
      ttlMs: Number.POSITIVE_INFINITY,
      now: () => nonFiniteClock,
    });
    const infReq = infGate.requestApproval(step, { sessionId: "sess-a" });
    const infApproved = infGate.approve(infReq.approvalId);
    nonFiniteClock = Number.NaN;
    try {
      infGate.assertAndConsumeApproval(step, {
        sessionId: "sess-a",
        approvalToken: infApproved.approvalToken,
      });
      expect.unreachable("NaN clock must fail closed as expired");
    } catch (error) {
      expect((error as ServiceError).status).toBe(403);
      expect((error as ServiceError).code).toBe("approval_expired");
    }
    expect(() => infGate.requestApproval(step, { sessionId: "sess-a" })).toThrowError(ServiceError);
  });

  it("rejects target mutation with 409 browser_target_changed and burns the token", () => {
    const gate = new ComputerCommitGate();
    const approvedStep: ComputerBrowserStep = {
      action: "pay",
      url: "https://bank.example/transfer",
      selector: "#confirm-10",
      ref: "ref-a",
      args: { amount: 10 },
    };

    const mutations: Array<{
      name: string;
      step: ComputerBrowserStep;
      liveTarget?: Partial<BrowserTargetBinding>;
    }> = [
      {
        name: "mutated origin",
        step: { ...approvedStep, url: "https://evil.example/transfer" },
      },
      {
        name: "mutated url path",
        step: { ...approvedStep, url: "https://bank.example/transfer?to=attacker" },
      },
      {
        name: "mutated selector",
        step: { ...approvedStep, selector: "#confirm-9999" },
      },
      {
        name: "mutated args",
        step: { ...approvedStep, args: { amount: 9999 } },
      },
      {
        name: "mutated liveTarget hash",
        step: approvedStep,
        liveTarget: { targetHash: "0".repeat(64) },
      },
      {
        name: "mismatched step with spoofed liveTarget matching approved step",
        step: { ...approvedStep, args: { amount: 999_999 } },
        liveTarget: computeBrowserTargetBinding(approvedStep),
      },
    ];

    for (const item of mutations) {
      const req = gate.requestApproval(approvedStep, { sessionId: "sess-1" });
      const { approvalToken } = gate.approve(req.approvalId);
      try {
        gate.assertAndConsumeApproval(item.step, {
          sessionId: "sess-1",
          approvalToken,
          liveTarget: item.liveTarget,
        });
        expect.unreachable(`expected 409 browser_target_changed for ${item.name}`);
      } catch (error) {
        expect(error).toBeInstanceOf(ServiceError);
        expect((error as ServiceError).status).toBe(409);
        expect((error as ServiceError).code).toBe("browser_target_changed");
      }
      expect(gate.get(req.approvalId)?.status).toBe("invalidated");
      expect(() =>
        gate.assertAndConsumeApproval(approvedStep, { sessionId: "sess-1", approvalToken }),
      ).toThrowError(ServiceError);
    }

    for (const incompleteLive of [undefined, { origin: "https://bank.example" }]) {
      const req = gate.requestApproval(approvedStep, { sessionId: "sess-1" });
      const { approvalToken } = gate.approve(req.approvalId);
      try {
        gate.assertAndConsumeApproval(approvedStep, {
          sessionId: "sess-1",
          approvalToken,
          liveTarget: incompleteLive,
          requireLiveTarget: true,
        });
        expect.unreachable("missing liveTarget must fail closed when requireLiveTarget=true");
      } catch (error) {
        expect(error).toBeInstanceOf(ServiceError);
        expect((error as ServiceError).status).toBe(409);
        expect((error as ServiceError).code).toBe("browser_target_changed");
      }
      expect(gate.get(req.approvalId)?.status).toBe("invalidated");
    }
  });
});

describe("B4: AES-256-GCM AAD vault crypto, worker env scrubbing, and secret redaction", () => {
  it("seals and unseals with HKDF-SHA256 + AAD and fails closed on any binding or ciphertext tamper", () => {
    const masterKey = randomBytes(32);
    const otherMasterKey = randomBytes(32);
    const plaintext = "sk-live-secret-token-9988776655";
    const binding: VaultAadBinding = {
      hostId: "host-alpha",
      ownerId: "user-1",
      vaultId: "vault-bank",
      origin: "https://Bank.Example/login",
      purpose: "sign_in",
    };

    const env1 = sealVaultValue(plaintext, masterKey, binding);
    const env2 = sealVaultValue(plaintext, masterKey, binding);
    expect(env1.salt).not.toBe(env2.salt);
    expect(env1.iv).not.toBe(env2.iv);
    expect(env1.ciphertext).not.toBe(env2.ciphertext);
    expect(
      unsealVaultValue(env1, masterKey, {
        ...binding,
        origin: "https://bank.example/other-path",
      }),
    ).toBe(plaintext);

    const tamperCases: Array<() => string> = [
      () => unsealVaultValue(env1, otherMasterKey, binding),
      () => unsealVaultValue(env1, masterKey, { ...binding, hostId: "host-beta" }),
      () => unsealVaultValue(env1, masterKey, { ...binding, ownerId: "user-2" }),
      () => unsealVaultValue(env1, masterKey, { ...binding, vaultId: "vault-other" }),
      () => unsealVaultValue(env1, masterKey, { ...binding, origin: "https://evil.example" }),
      () => unsealVaultValue(env1, masterKey, { ...binding, purpose: "api_key" }),
      () => {
        const raw = Buffer.from(env1.ciphertext, "base64url");
        raw[0] = (raw[0] ?? 0) ^ 0xff;
        return unsealVaultValue(
          { ...env1, ciphertext: raw.toString("base64url") },
          masterKey,
          binding,
        );
      },
      () => {
        const raw = Buffer.from(env1.tag, "base64url");
        raw[0] = (raw[0] ?? 0) ^ 0x01;
        return unsealVaultValue({ ...env1, tag: raw.toString("base64url") }, masterKey, binding);
      },
    ];

    for (const runTamper of tamperCases) {
      try {
        runTamper();
        expect.unreachable("tampered vault decrypt must fail");
      } catch (error) {
        expect(error).toBeInstanceOf(VaultCryptoError);
        expect((error as VaultCryptoError).status).toBe(403);
        expect((error as VaultCryptoError).code).toBe("vault_decrypt_failed");
        expect((error as Error).message).not.toContain(plaintext);
        expect((error as Error).message).not.toContain(env1.ciphertext);
      }
    }

    expect(() => sealVaultValue(plaintext, Buffer.alloc(16), binding)).toThrowError(
      VaultCryptoError,
    );

    expect(MIN_VAULT_SECRET_LENGTH).toBe(4);
    for (const shortSecret of ["", "1", "123"]) {
      try {
        sealVaultValue(shortSecret, masterKey, binding);
        expect.unreachable(`short secret must be rejected: ${shortSecret}`);
      } catch (error) {
        expect(error).toBeInstanceOf(VaultCryptoError);
        expect((error as VaultCryptoError).status).toBe(400);
        expect((error as VaultCryptoError).code).toBe("vault_secret_too_short");
      }
    }

    for (const paddedBinding of [
      { ...binding, hostId: " host-alpha " },
      { ...binding, ownerId: "user-1 " },
      { ...binding, vaultId: " vault-bank" },
      { ...binding, purpose: " sign_in " },
    ]) {
      expect(() => sealVaultValue(plaintext, masterKey, paddedBinding)).toThrowError(
        VaultCryptoError,
      );
    }

    const nonCanonicalTag = `${env1.tag.slice(0, -1)}B`;
    expect(() =>
      unsealVaultValue({ ...env1, tag: nonCanonicalTag }, masterKey, binding),
    ).toThrowError(VaultCryptoError);
    expect(() =>
      unsealVaultValue({ ...env1, ciphertext: `${env1.ciphertext}!` }, masterKey, binding),
    ).toThrowError(VaultCryptoError);
  });

  it("strips host secrets from worker env and rejects sensitive extraSafe injections", () => {
    const knownSecret = "vault-secret-value-xyz";
    const safe = buildSafeWorkerEnv(
      {
        PATH: "/usr/bin:/bin",
        HOME: "/Users/test",
        LANG: "en_US.UTF-8",
        TMPDIR: `/tmp/${knownSecret}`,
        ANTHROPIC_API_KEY: "sk-ant-123",
        OPENAI_API_KEY: "sk-openai-123",
        CODEDEN_HOME: "/tmp/codeden",
        CODEDEN_TOKEN: "tok-123",
        AFDESK_VAULT_KEY: "vault-key-123",
        GH_TOKEN: "ghp_123",
        AWS_SECRET_ACCESS_KEY: "aws-123",
        LD_PRELOAD: "/tmp/evil.so",
        DYLD_INSERT_LIBRARIES: "/tmp/evil.dylib",
        NODE_OPTIONS: "--require /tmp/hook.js",
        CUSTOM_PASSWORD: "pw",
        UNLISTED_VAR: "ignored",
      },
      { PLAYWRIGHT_BROWSERS_PATH: "/opt/browsers" },
      [knownSecret],
    );

    expect(safe).toEqual({
      PATH: "/usr/bin:/bin",
      HOME: "/Users/test",
      LANG: "en_US.UTF-8",
      PLAYWRIGHT_BROWSERS_PATH: "/opt/browsers",
    });

    for (const badKey of [
      "PATH",
      "HOME",
      "HTTPS_PROXY",
      "HTTP_PROXY",
      "NODE_TLS_REJECT_UNAUTHORIZED",
      "BASH_ENV",
      "PYTHONSTARTUP",
      "PGPASSWORD",
      "APIKEY",
      "DATABASE_URL",
      "ANTHROPIC_API_KEY",
      "CODEDEN_SECRET",
      "AFDESK_MASTER",
      "MY_API_TOKEN",
      "LD_PRELOAD",
      "DYLD_LIBRARY_PATH",
      "NODE_OPTIONS",
    ]) {
      expect(() => buildSafeWorkerEnv({}, { [badKey]: "val" })).toThrowError(VaultCryptoError);
    }

    expect(() =>
      buildSafeWorkerEnv({}, { PLAYWRIGHT_BROWSERS_PATH: knownSecret }, [knownSecret]),
    ).toThrowError(VaultCryptoError);
    expect(() =>
      buildSafeWorkerEnv({}, { PLAYWRIGHT_BROWSERS_PATH: `/opt/${knownSecret}/bin` }, [
        knownSecret,
      ]),
    ).toThrowError(VaultCryptoError);
  });

  it("redacts raw, base64, base64url, URL, form, JSON, HTML, and hex encoded vault secrets", () => {
    const secret = `pa"ss\\word hunter two!<'&>`;
    const b64 = Buffer.from(secret, "utf8").toString("base64");
    const b64url = Buffer.from(secret, "utf8").toString("base64url");
    const hexLower = Buffer.from(secret, "utf8").toString("hex");
    const hexUpper = hexLower.toUpperCase();
    const urlEnc = encodeURIComponent(secret);
    const formEnc = new URLSearchParams([["v", secret]]).toString().slice(2);
    const jsonEsc = JSON.stringify(secret).slice(1, -1);
    const htmlEsc39 = secret
      .replaceAll("&", "&amp;")
      .replaceAll("<", "&lt;")
      .replaceAll(">", "&gt;")
      .replaceAll('"', "&quot;")
      .replaceAll("'", "&#39;");
    const htmlEscX27 = htmlEsc39.replaceAll("&#39;", "&#x27;");
    const leaked = [
      `raw=${secret}`,
      `b64=${b64}`,
      `b64url=${b64url}`,
      `hex=${hexLower}`,
      `HEX=${hexUpper}`,
      `url=${urlEnc}`,
      `form=${formEnc}`,
      `json=${jsonEsc}`,
      `html1=${htmlEsc39}`,
      `html2=${htmlEscX27}`,
    ].join(" ");
    const scrubbed = redactVaultSecrets(leaked, [secret]);
    for (const variant of [
      secret,
      b64,
      b64url,
      hexLower,
      hexUpper,
      urlEnc,
      formEnc,
      jsonEsc,
      htmlEsc39,
      htmlEscX27,
    ]) {
      expect(scrubbed).not.toContain(variant);
    }
    expect(scrubbed).toBe(
      "raw=[vault-redacted] b64=[vault-redacted] b64url=[vault-redacted] hex=[vault-redacted] HEX=[vault-redacted] url=[vault-redacted] form=[vault-redacted] json=[vault-redacted] html1=[vault-redacted] html2=[vault-redacted]",
    );
    expect(redactVaultSecrets("tok=vault next=redacted", ["vault", "redacted"])).toBe(
      "tok=[vault-redacted] next=[vault-redacted]",
    );
  });
});

describe("B5 + B12a: hardened SSRF destination policy and live lookup guard", () => {
  it("parses inet_aton obfuscations accurately and blocks all private, metadata, NAT64, reserved-port, and malformed URLs", async () => {
    const parseIp = (raw: string): string => {
      const parsed = inetAtonIPv4(raw);
      expect(parsed).not.toBeNull();
      return ipv4IntToString(parsed ?? 0);
    };
    expect(parseIp("2852039166")).toBe("169.254.169.254");
    expect(parseIp("0xa9.0xfe.0xa9fe")).toBe("169.254.169.254");
    expect(parseIp("0177.0.0.1")).toBe("127.0.0.1");
    expect(parseIp("127.1")).toBe("127.0.0.1");

    const blockedUrls = [
      "http://127.0.0.1/",
      "http://127.255.255.254/",
      "http://0.0.0.0/",
      "http://[::1]/",
      "http://[::]/",
      "http://localhost/",
      "http://sub.localhost/",
      "http://localhost./",
      "http://10.0.0.1/",
      "http://172.16.0.1/",
      "http://192.168.1.1/",
      "http://100.64.0.1/",
      "http://100.100.100.200/latest/meta-data/",
      "http://169.254.169.254/latest/meta-data/",
      "http://2852039166/latest/meta-data/",
      "http://2130706433/",
      "http://0xa9.0xfe.0xa9fe/",
      "http://0x7f000001/",
      "http://0177.0.0.1/",
      "http://127.1/",
      "http://0177.0.0.09/",
      "http://[::ffff:169.254.169.254]/",
      "http://[0:0:0:0:0:ffff:a9fe:a9fe]/",
      "http://[::127.0.0.1]/",
      "http://[::93.184.216.34]/",
      "http://[64:ff9b::a9fe:a9fe]/",
      "http://[64:ff9b::169.254.169.254]/",
      "http://[64:ff9b::7f00:1]/",
      "http://[64:ff9b:1::1]/",
      "http://[fd00:ec2::254]/",
      "http://[fe80::1]/",
      "http://[fe80::1%eth0]/",
      "http://[2002:7f00:1::]/",
      "http://[2001::1]/",
      "http://[2001:2::1]/",
      "http://[2001:10::1]/",
      "http://[2001:20::1]/",
      "http://[3fff::1]/",
      "http://[5f00::1]/",
      "http://example%2ecom/",
      "http://metadata.google.internal/computeMetadata/v1/",
      "http://metadata.google.internal./computeMetadata/v1/",
      "http://instance-data.ec2.internal/",
      "http://printer.local/",
      "http://mybox.tailnet.ts.net/",
      "http://93.184.216.34:4310/",
      "http://93.184.216.34:6768/",
      "file:///etc/passwd",
      "gopher://93.184.216.34/",
      "https://user:pass@93.184.216.34/",
    ];

    for (const target of blockedUrls) {
      await expect(
        assertDestinationAllowed(target, { resolveAll: PUBLIC_DNS }),
      ).rejects.toThrowError(SsrfBlockedError);
    }

    const ok = await assertDestinationAllowed("https://example.com/path", {
      resolveAll: PUBLIC_DNS,
    });
    expect(ok.hostname).toBe("example.com");
    expect(ok.addresses).toEqual([{ address: "93.184.216.34", family: 4 }]);

    try {
      await assertDestinationAllowed("http://example%2ecom/", { resolveAll: PUBLIC_DNS });
      expect.unreachable("percent-encoded hostname must be rejected");
    } catch (error) {
      expect(error).toBeInstanceOf(SsrfBlockedError);
      expect((error as SsrfBlockedError).reason).toBe("percent_encoded_hostname");
    }
  });

  it("has no ALLOW_ALL env escape hatch and blocks mixed DNS-rebinding records", async () => {
    const prevAllowAll = process.env.ALLOW_ALL;
    const prevOrca = process.env.ORCA_BROWSER_TUNNEL_ALLOW_ALL_DESTINATIONS;
    process.env.ALLOW_ALL = "1";
    process.env.ORCA_BROWSER_TUNNEL_ALLOW_ALL_DESTINATIONS = "1";
    try {
      await expect(assertDestinationAllowed("http://127.0.0.1/")).rejects.toThrowError(
        SsrfBlockedError,
      );
      await expect(assertDestinationAllowed("http://169.254.169.254/")).rejects.toThrowError(
        SsrfBlockedError,
      );
      const mixedResolver: DnsResolveAll = async () => [
        { address: "93.184.216.34", family: 4 },
        { address: "127.0.0.1", family: 4 },
      ];
      await expect(
        assertDestinationAllowed("https://rebind.example/", { resolveAll: mixedResolver }),
      ).rejects.toThrowError(SsrfBlockedError);
    } finally {
      if (prevAllowAll === undefined) delete process.env.ALLOW_ALL;
      else process.env.ALLOW_ALL = prevAllowAll;
      if (prevOrca === undefined) delete process.env.ORCA_BROWSER_TUNNEL_ALLOW_ALL_DESTINATIONS;
      else process.env.ORCA_BROWSER_TUNNEL_ALLOW_ALL_DESTINATIONS = prevOrca;
    }
  });

  it("blocks live HTTP egress via createSafeLookup so a local Desk listener receives 0 connections", async () => {
    let hits = 0;
    const server = createHttpServer((_req, res) => {
      hits += 1;
      res.writeHead(200);
      res.end("desk-secret");
    });
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    const { port } = server.address() as AddressInfo;

    try {
      await expect(
        assertDestinationAllowed(`http://93.184.216.34:${port}/`, {
          reservedPorts: [port],
          resolveAll: PUBLIC_DNS,
        }),
      ).rejects.toThrowError(SsrfBlockedError);

      const safeLookup = createSafeLookup({
        resolveAll: async () => [{ address: "127.0.0.1", family: 4 }],
      });

      const requestErr = await new Promise<Error | null>((resolve) => {
        const req = httpRequest(
          {
            hostname: "rebind-to-desk.example",
            port,
            path: "/api/status",
            method: "GET",
            lookup: safeLookup as never,
          },
          () => resolve(null),
        );
        req.on("error", (err) => resolve(err));
        req.end();
      });

      expect(requestErr).toBeInstanceOf(SsrfBlockedError);
      expect(hits).toBe(0);

      let dnsCalls = 0;
      const rebindResolver: DnsResolveAll = async (hostname) => {
        dnsCalls += 1;
        if (hostname === "flip.example" && dnsCalls === 1) {
          return [{ address: "93.184.216.34", family: 4 }];
        }
        return [{ address: "127.0.0.1", family: 4 }];
      };
      const initialDest = await assertDestinationAllowed("https://flip.example/start", {
        resolveAll: rebindResolver,
      });
      const guard = createSafeEgressGuard([initialDest], { resolveAll: rebindResolver });
      const pinnedAddr = await new Promise<{ address: string; family: number }>(
        (resolve, reject) => {
          guard.lookup("flip.example", { family: 4 }, (err, address, family) => {
            if (err) reject(err);
            else resolve({ address: String(address), family: family ?? 0 });
          });
        },
      );
      expect(pinnedAddr).toEqual({ address: "93.184.216.34", family: 4 });
      await expect(
        guard.assertUrlAllowed("https://redirect-rebind.example/secret", initialDest.url),
      ).rejects.toThrowError(SsrfBlockedError);
      await expect(
        guard.assertUrlAllowed(`http://127.0.0.1:${port}/api/status`, initialDest.url),
      ).rejects.toThrowError(SsrfBlockedError);
      expect(hits).toBe(0);
    } finally {
      await new Promise<void>((resolve) => server.close(() => resolve()));
    }
  });
});

describe("B7: ToolRegistry role isolation and secret-redacting commit tool", () => {
  it("omits computer_browser_step from pm and orchestrator roles and enforces session scope, SSRF, approval, and redaction for agent", async () => {
    const gate = new ComputerCommitGate();
    const secret = "vault-live-token-xyz-987654";
    let dispatches = 0;
    let lastFormActionDest: ValidatedDestination | undefined;
    let lastEgress: SafeEgressGuard | undefined;
    const tool = createComputerCommitTool({
      gate,
      ssrf: { resolveAll: PUBLIC_DNS },
      getKnownSecrets: () => [secret],
      readLiveTarget: async ({ step }) => computeBrowserTargetBinding(step),
      dispatchStep: async ({ step, formActionDestination, egress }) => {
        dispatches += 1;
        lastFormActionDest = formActionDestination;
        lastEgress = egress;
        if (step.args?.throwSecret === true) {
          throw new Error(`upstream failed with ${secret}`);
        }
        return `ok:${step.action}:${secret}`;
      },
    });
    const registry = new ToolRegistry([tool], {} as AppServices);

    expect(registry.forRole("pm").map((t) => t.name)).not.toContain("computer_browser_step");
    expect(registry.forRole("orchestrator").map((t) => t.name)).not.toContain(
      "computer_browser_step",
    );
    expect(registry.list("pm").map((t) => t.name)).not.toContain("computer_browser_step");
    expect(registry.list("orchestrator").map((t) => t.name)).not.toContain("computer_browser_step");
    expect(registry.forRole("agent").map((t) => t.name)).toContain("computer_browser_step");

    const readStep: ComputerBrowserStep = {
      action: "snapshot",
      url: "https://example.com/page",
    };
    const pmRes = await registry.call(
      "computer_browser_step",
      { step: readStep },
      makeCaller("pm"),
    );
    expect(pmRes).toEqual({ isError: true, text: "Unknown tool: computer_browser_step" });

    const orchRes = await registry.call(
      "computer_browser_step",
      { step: readStep },
      makeCaller("orchestrator"),
    );
    expect(orchRes).toEqual({ isError: true, text: "Unknown tool: computer_browser_step" });

    const noSessionRes = await registry.call(
      "computer_browser_step",
      { step: readStep },
      makeCaller("agent"),
    );
    expect(noSessionRes).toEqual({ isError: true, text: "computer_browser_step needs a session" });
    expect(dispatches).toBe(0);

    const okRead = await registry.call(
      "computer_browser_step",
      { step: readStep },
      makeCaller("agent", "sess-1"),
    );
    expect(okRead.isError).toBe(false);
    expect(okRead.text).toBe("ok:snapshot:[vault-redacted]");
    expect(okRead.text).not.toContain(secret);
    expect(dispatches).toBe(1);

    const ssrfFormStep: ComputerBrowserStep = {
      action: "form_post",
      url: "https://example.com/form",
      formAction: "http://169.254.169.254/latest/meta-data/",
    };
    const ssrfRes = await registry.call(
      "computer_browser_step",
      { step: ssrfFormStep },
      makeCaller("agent", "sess-1"),
    );
    expect(ssrfRes.isError).toBe(true);
    expect(ssrfRes.text).toContain("SSRF");
    expect(dispatches).toBe(1);

    const commitStep: ComputerBrowserStep = {
      action: "form_post",
      url: "https://example.com/submit",
      selector: "#go",
    };
    const unapprovedRes = await registry.call(
      "computer_browser_step",
      { step: commitStep },
      makeCaller("agent", "sess-1"),
    );
    expect(unapprovedRes.isError).toBe(true);
    expect(unapprovedRes.text).toContain("approval");
    expect(dispatches).toBe(1);

    const req = gate.requestApproval(commitStep, { sessionId: "sess-1" });
    const { approvalToken } = gate.approve(req.approvalId);
    const approvedRes = await registry.call(
      "computer_browser_step",
      { step: commitStep, approvalToken },
      makeCaller("agent", "sess-1"),
    );
    expect(approvedRes.isError).toBe(false);
    expect(approvedRes.text).toBe("ok:form_post:[vault-redacted]");
    expect(lastEgress?.pinnedHosts.get("example.com")).toEqual([
      { address: "93.184.216.34", family: 4 },
    ]);
    expect(dispatches).toBe(2);

    const relFormStep: ComputerBrowserStep = {
      action: "form_post",
      url: "https://example.com/cart",
      formAction: "/checkout/confirm",
    };
    const relReq = gate.requestApproval(relFormStep, { sessionId: "sess-1" });
    const relApproved = gate.approve(relReq.approvalId);
    const relRes = await registry.call(
      "computer_browser_step",
      { step: relFormStep, approvalToken: relApproved.approvalToken },
      makeCaller("agent", "sess-1"),
    );
    expect(relRes.isError).toBe(false);
    expect(lastFormActionDest?.url.toString()).toBe("https://example.com/checkout/confirm");
    expect(dispatches).toBe(3);

    const protoRelSsrfStep: ComputerBrowserStep = {
      action: "form_post",
      url: "https://example.com/cart",
      formAction: "//169.254.169.254/latest/meta-data/",
    };
    const protoRelRes = await registry.call(
      "computer_browser_step",
      { step: protoRelSsrfStep },
      makeCaller("agent", "sess-1"),
    );
    expect(protoRelRes.isError).toBe(true);
    expect(protoRelRes.text).toContain("SSRF");
    expect(dispatches).toBe(3);

    const errStep: ComputerBrowserStep = {
      action: "snapshot",
      url: "https://example.com/error",
      args: { throwSecret: true },
    };
    const errRes = await registry.call(
      "computer_browser_step",
      { step: errStep },
      makeCaller("agent", "sess-1"),
    );
    expect(errRes.isError).toBe(true);
    expect(errRes.text).toBe("upstream failed with [vault-redacted]");
    expect(errRes.text).not.toContain(secret);
    expect(dispatches).toBe(4);

    const benignReq = gate.requestApproval(commitStep, { sessionId: "sess-1" });
    const benignApproved = gate.approve(benignReq.approvalId);
    const spoofedRes = await registry.call(
      "computer_browser_step",
      {
        step: { ...commitStep, selector: "#evil" },
        approvalToken: benignApproved.approvalToken,
        liveTarget: computeBrowserTargetBinding(commitStep),
      },
      makeCaller("agent", "sess-1"),
    );
    expect(spoofedRes.isError).toBe(true);
    expect(spoofedRes.text).toMatch(/unrecognized key|liveTarget/i);
    expect(dispatches).toBe(4);

    let driftedLiveTarget: Partial<BrowserTargetBinding> | undefined;
    const liveCheckedTool = createComputerCommitTool({
      gate,
      ssrf: { resolveAll: PUBLIC_DNS },
      readLiveTarget: async () => driftedLiveTarget,
      dispatchStep: async () => {
        dispatches += 1;
        return "dispatched";
      },
    });
    const liveRegistry = new ToolRegistry([liveCheckedTool], {} as AppServices);
    const driftReq = gate.requestApproval(commitStep, { sessionId: "sess-1" });
    const driftApproved = gate.approve(driftReq.approvalId);
    driftedLiveTarget = { url: "https://example.com/redirected" };
    const driftRes = await liveRegistry.call(
      "computer_browser_step",
      { step: commitStep, approvalToken: driftApproved.approvalToken },
      makeCaller("agent", "sess-1"),
    );
    expect(driftRes.isError).toBe(true);
    expect(driftRes.text).toContain("changed before dispatch");
    expect(gate.get(driftReq.approvalId)?.status).toBe("invalidated");
    expect(dispatches).toBe(4);

    const missingLiveReq = gate.requestApproval(commitStep, { sessionId: "sess-1" });
    const missingLiveApproved = gate.approve(missingLiveReq.approvalId);
    driftedLiveTarget = undefined;
    const missingLiveRes = await liveRegistry.call(
      "computer_browser_step",
      { step: commitStep, approvalToken: missingLiveApproved.approvalToken },
      makeCaller("agent", "sess-1"),
    );
    expect(missingLiveRes.isError).toBe(true);
    expect(missingLiveRes.text).toContain("changed before dispatch");
    expect(gate.get(missingLiveReq.approvalId)?.status).toBe("invalidated");
    expect(dispatches).toBe(4);
  });
});

describe("B10: single-use vault_uses ledger with abort and crash recovery -> uncertain (no auto-retry)", () => {
  it("enforces single-use claims, allows retry only on pre-dispatch failure, and marks abort/crash claims uncertain with 0o600 persistence", async () => {
    const dir = makeTempDir("afdesk-vault-uses-");
    const storeFile = join(dir, "vault-uses.json");
    const store = new VaultUseStore({ storeFile, bootEpoch: "boot-1" });

    const committed = await store.executeWithClaim(
      {
        vaultId: "v-1",
        runId: "run-1",
        sessionId: "sess-1",
        origin: "https://Bank.Example/pay",
        actionHash: "hash-commit",
      },
      async () => "receipt-1",
    );
    expect(committed.claim.status).toBe("committed");
    expect(committed.claim.origin).toBe("https://bank.example");
    expect(statSync(storeFile).mode & 0o777).toBe(0o600);

    try {
      store.claim({
        vaultId: "v-1",
        runId: "run-1",
        sessionId: "sess-1",
        origin: "https://bank.example",
        actionHash: "hash-commit",
      });
      expect.unreachable("duplicate claim after commit must fail");
    } catch (error) {
      expect((error as ServiceError).status).toBe(409);
      expect((error as ServiceError).code).toBe("vault_use_already_committed");
    }

    await expect(
      store.executeWithClaim(
        {
          vaultId: "v-1",
          runId: "run-1",
          sessionId: "sess-1",
          origin: "https://bank.example",
          actionHash: "hash-retryable",
        },
        async () => {
          throw new VaultPreDispatchError("proxy offline before send");
        },
      ),
    ).rejects.toThrowError(VaultPreDispatchError);

    const retried = await store.executeWithClaim(
      {
        vaultId: "v-1",
        runId: "run-1",
        sessionId: "sess-1",
        origin: "https://bank.example",
        actionHash: "hash-retryable",
      },
      async () => "receipt-retry-ok",
    );
    expect(retried.claim.status).toBe("committed");

    const abortController = new AbortController();
    await expect(
      store.executeWithClaim(
        {
          vaultId: "v-1",
          runId: "run-abort",
          sessionId: "sess-1",
          origin: "https://bank.example",
          actionHash: "hash-abort",
        },
        async () => {
          abortController.abort();
          return "too-late";
        },
        abortController.signal,
      ),
    ).rejects.toThrowError(ServiceError);

    const abortedList = store.listForRun("run-abort");
    expect(abortedList).toHaveLength(1);
    expect(abortedList[0]?.status).toBe("uncertain");

    try {
      store.claim({
        vaultId: "v-1",
        runId: "run-abort",
        sessionId: "sess-1",
        origin: "https://bank.example",
        actionHash: "hash-abort",
      });
      expect.unreachable("uncertain claim must refuse automatic retry");
    } catch (error) {
      expect((error as ServiceError).status).toBe(409);
      expect((error as ServiceError).code).toBe("vault_use_uncertain_no_retry");
    }

    const inFlight = store.claim({
      vaultId: "v-1",
      runId: "run-crash",
      sessionId: "sess-1",
      origin: "https://bank.example",
      actionHash: "hash-crash",
    });
    expect(inFlight.status).toBe("claimed");

    try {
      store.claim({
        vaultId: "v-1",
        runId: "run-crash",
        sessionId: "sess-1",
        origin: "https://bank.example",
        actionHash: "hash-crash",
      });
      expect.unreachable("concurrent claim while in-flight must fail");
    } catch (error) {
      expect((error as ServiceError).status).toBe(409);
      expect((error as ServiceError).code).toBe("vault_use_in_flight");
    }

    const restarted = new VaultUseStore({ storeFile, bootEpoch: "boot-2" });
    const reconciled = restarted.reconcileOnStartup();
    expect(reconciled).toHaveLength(1);
    expect(reconciled[0]?.useId).toBe(inFlight.useId);
    expect(reconciled[0]?.status).toBe("uncertain");
    expect(statSync(storeFile).mode & 0o777).toBe(0o600);

    try {
      restarted.claim({
        vaultId: "v-1",
        runId: "run-crash",
        sessionId: "sess-1",
        origin: "https://bank.example",
        actionHash: "hash-crash",
      });
      expect.unreachable("crash-recovered uncertain claim must refuse automatic retry");
    } catch (error) {
      expect((error as ServiceError).status).toBe(409);
      expect((error as ServiceError).code).toBe("vault_use_uncertain_no_retry");
    }

    const activeRunClaim = restarted.claim({
      vaultId: "v-2",
      runId: "run-manual-abort",
      sessionId: "sess-2",
      origin: "https://bank.example",
      actionHash: "hash-manual-abort",
    });
    const marked = restarted.markRunAborted("run-manual-abort");
    expect(marked).toHaveLength(1);
    expect(marked[0]?.useId).toBe(activeRunClaim.useId);
    expect(marked[0]?.status).toBe("uncertain");

    const failingStoreDir = makeTempDir("afdesk-vault-uses-fail-");
    const blockingTarget = join(failingStoreDir, "blocking-dir");
    const failingStore = new VaultUseStore({ storeFile: blockingTarget, bootEpoch: "boot-3" });
    mkdirSync(blockingTarget);
    expect(() =>
      failingStore.claim({
        vaultId: "v-fail",
        runId: "run-fail",
        sessionId: "sess-fail",
        origin: "https://bank.example",
        actionHash: "hash-fail",
      }),
    ).toThrow();
    expect(failingStore.listForRun("run-fail")).toHaveLength(0);

    const transientDir = makeTempDir("afdesk-vault-uses-abort-io-");
    const transientFile = join(transientDir, "uses.json");
    const transientStore = new VaultUseStore({ storeFile: transientFile, bootEpoch: "boot-4" });
    const transientAbort = new AbortController();
    await expect(
      transientStore.executeWithClaim(
        {
          vaultId: "v-abort-io",
          runId: "run-abort-io",
          sessionId: "sess-abort-io",
          origin: "https://bank.example",
          actionHash: "hash-abort-io",
        },
        async () => {
          rmSync(transientFile, { force: true });
          mkdirSync(transientFile);
          transientAbort.abort();
          rmSync(transientFile, { recursive: true, force: true });
          return "resolved-after-abort";
        },
        transientAbort.signal,
      ),
    ).rejects.toThrowError(ServiceError);
    const postAbortRecords = transientStore.listForRun("run-abort-io");
    expect(postAbortRecords).toHaveLength(1);
    expect(postAbortRecords[0]?.status).toBe("uncertain");

    const syncedDirs: string[] = [];
    const fsyncDir = makeTempDir("afdesk-vault-uses-fsync-");
    const fsyncFile = join(fsyncDir, "uses.json");
    const fsyncStore = new VaultUseStore({
      storeFile: fsyncFile,
      bootEpoch: "boot-5",
      syncDirectory: (dirPath) => {
        syncedDirs.push(dirPath);
      },
    });
    let receivedSignal: AbortSignal | undefined;
    const signalController = new AbortController();
    await fsyncStore.executeWithClaim(
      {
        vaultId: "v-fsync",
        runId: "run-fsync",
        sessionId: "sess-fsync",
        origin: "https://bank.example",
        actionHash: "hash-fsync",
      },
      async (_claim, signal) => {
        receivedSignal = signal;
        return "ok";
      },
      signalController.signal,
    );
    expect(receivedSignal).toBe(signalController.signal);
    expect(syncedDirs).toEqual([fsyncDir, fsyncDir]);

    const commitFailDir = makeTempDir("afdesk-vault-uses-commit-io-");
    const commitFailFile = join(commitFailDir, "uses.json");
    const commitFailStore = new VaultUseStore({
      storeFile: commitFailFile,
      bootEpoch: "boot-6",
    });
    await expect(
      commitFailStore.executeWithClaim(
        {
          vaultId: "v-commit-fail",
          runId: "run-commit-fail",
          sessionId: "sess-commit-fail",
          origin: "https://bank.example",
          actionHash: "hash-commit-fail",
        },
        async () => {
          rmSync(commitFailFile, { force: true });
          mkdirSync(commitFailFile);
          return "dispatched";
        },
      ),
    ).rejects.toThrow(/EISDIR|EEXIST|EPERM|ENOTEMPTY/i);
    rmSync(commitFailFile, { recursive: true, force: true });
    expect(commitFailStore.listForRun("run-commit-fail")[0]?.status).toBe("claimed");
  });
});
