import { createHash } from "node:crypto";
import {
  chmodSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type {
  AfScope,
  SessionOptions,
  ShimReportInput,
  ShimReportOutput,
  SubscriptionEvent,
  SubscriptionState,
} from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { ProviderSessionError } from "../src/adapter";
import {
  getHarnessEntry,
  isHttpEndpointHarness,
  isLocalEndpointHarness,
  isSpawnableHarness,
  resolveProviderIdForHarness,
} from "../src/harness-map";
import { isSecretPath } from "../src/policy/paths";
import { isProviderLoginFile } from "../src/policy/provider-logins";
import { resolveAfProvider } from "../src/util/af-provider";
import { agentEnv } from "../src/util/agent-env";
import { checkEgressIp, EgressIpError } from "../src/util/egress-ip";
import {
  type EnvelopeKind,
  EnvelopeValidateError,
  validateEnvelope,
} from "../src/util/envelope-validate";
import {
  assertScopeSupported,
  buildProviderEnv,
  scopeTierForProvider,
} from "../src/util/execution-envelope";
import { FrameRpcError, frameRpcLines } from "../src/util/frame-rpc";
import { redactMcpTarget } from "../src/util/mcp-redact";
import { computeShimReport, ShimReportError } from "../src/util/shim-report";
import { SkillManifestError, verifySkillManifest } from "../src/util/skill-manifest";
import { SubscriptionFsmError, stepSubscription } from "../src/util/subscription-fsm";

interface ParityFixture {
  version: number;
  envCases: Array<{
    name: string;
    base: Record<string, string>;
    allowKeys: string[];
    stripKeys: string[];
    expected: Record<string, string>;
  }>;
  lockCases: Array<{
    name: string;
    provider: "claude" | "codex";
    lock: unknown;
    expectOk: boolean;
    rustErrorCode: string | null;
  }>;
  secretPathCases: Array<{
    path: string;
    forbidden: boolean;
  }>;
  scopeCases: Array<{
    provider: string;
    scoped: boolean;
    allowed: boolean;
    tier: string;
  }>;
  harnessCases: Array<{
    input: string;
    harness: string;
    providerId: string | null;
    kind: string;
    spawnable: boolean;
  }>;
  skillManifestCases: Array<{
    name: string;
    manifest: unknown;
    expectOk: boolean;
    expectedUris: string[];
    errorCode: string | null;
  }>;
  mcpRedactCases: Array<{
    name: string;
    input: Record<string, unknown>;
    expected: Record<string, unknown>;
  }>;
  shimReportCases: Array<{
    name: string;
    input: ShimReportInput;
    expectOk: boolean;
    expected: ShimReportOutput | null;
    errorCode: string | null;
  }>;
  envelopeValidateCases: Array<{
    name: string;
    kind: EnvelopeKind;
    input: Record<string, unknown>;
    expectOk: boolean;
    expected: Record<string, unknown> | null;
    errorCode: string | null;
  }>;
  subscriptionStepCases: Array<{
    name: string;
    state: string;
    event: string;
    expectOk: boolean;
    nextState: string | null;
    action: string | null;
    reason: string | null;
    errorCode: string | null;
  }>;
  scopeUnknownCases: Array<{
    provider: string;
    scoped: boolean;
    rustErrorCode: string;
    tsTier: string;
    tsAllowed: boolean;
  }>;
  frameRpcCases: Array<{
    name: string;
    raw: string;
    maxLineBytes: number;
    expectOk: boolean;
    expectedFrames: unknown[];
    errorCode: string | null;
  }>;
  envFakeBoundaryCases: Array<{
    name: string;
    base: Record<string, string>;
    allowKeys: string[];
    stripKeys: string[];
    expectedRust: Record<string, string>;
    expectedTsNonVitest: Record<string, string>;
    expectedTsVitest: Record<string, string>;
  }>;
  egressIpCases: Array<{
    name: string;
    ip: string;
    allowLoopback: boolean;
    expectOk: boolean;
    expectedAddress: string | null;
    expectedFamily: 4 | 6 | null;
    errorCode: string | null;
  }>;
}

const FIXTURE = JSON.parse(
  readFileSync(join(import.meta.dirname, "parity/provider-exec-parity.json"), "utf8"),
) as ParityFixture;

const SAMPLE_SCOPE: AfScope = {
  run: "run-parity",
  attempt: 0,
  statusFile: "/tmp/af-parity-status.json",
  afPath: "/usr/local/bin/af",
};

function sha256Hex(file: string): string {
  return createHash("sha256").update(readFileSync(file)).digest("hex");
}

function replacePlaceholders(value: unknown, map: Record<string, string | number>): unknown {
  if (typeof value === "string") return map[value] ?? value;
  if (Array.isArray(value)) return value.map((item) => replacePlaceholders(item, map));
  if (value && typeof value === "object") {
    const out: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(value)) {
      out[k] = replacePlaceholders(v, map);
    }
    return out;
  }
  return value;
}

describe("Rust/TS differential parity (provider-exec-parity.json)", () => {
  const dirs: string[] = [];

  afterEach(() => {
    while (dirs.length > 0) {
      const dir = dirs.pop();
      if (dir) rmSync(dir, { recursive: true, force: true });
    }
  });

  it("matches all envCases in agentEnv and buildProviderEnv", () => {
    expect(FIXTURE.version).toBe(2);
    for (const tc of FIXTURE.envCases) {
      expect(
        agentEnv({}, tc.base, { allowKeys: tc.allowKeys, stripKeys: tc.stripKeys }),
        tc.name,
      ).toEqual(tc.expected);
      expect(
        buildProviderEnv({}, { allowKeys: tc.allowKeys, stripKeys: tc.stripKeys, base: tc.base }),
        tc.name,
      ).toEqual(tc.expected);
    }
  });

  it("matches all secretPathCases across isSecretPath and isProviderLoginFile", () => {
    for (const tc of FIXTURE.secretPathCases) {
      const actual = isSecretPath(tc.path) || isProviderLoginFile(tc.path);
      expect(actual, tc.path).toBe(tc.forbidden);
    }
  });

  it("matches all 14 scopeCases and scopeUnknownCases in scopeTierForProvider and assertScopeSupported", () => {
    expect(FIXTURE.scopeCases.length).toBe(14);
    for (const tc of FIXTURE.scopeCases) {
      const tier = scopeTierForProvider(tc.provider);
      expect(tier, tc.provider).toBe(tc.tier);
      const scope = tc.scoped ? SAMPLE_SCOPE : undefined;
      if (tc.allowed) {
        expect(() => assertScopeSupported(tc.provider, tier, scope)).not.toThrow();
      } else {
        expect(() => assertScopeSupported(tc.provider, tier, scope)).toThrow(ProviderSessionError);
      }
    }
    for (const tc of FIXTURE.scopeUnknownCases) {
      const tier = scopeTierForProvider(tc.provider);
      expect(tier, tc.provider).toBe(tc.tsTier);
      const scope = tc.scoped ? SAMPLE_SCOPE : undefined;
      if (tc.tsAllowed) {
        expect(() => assertScopeSupported(tc.provider, tier, scope)).not.toThrow();
      } else {
        expect(() => assertScopeSupported(tc.provider, tier, scope)).toThrow(ProviderSessionError);
      }
    }
  });

  it("matches all harnessCases in harness-map", () => {
    for (const tc of FIXTURE.harnessCases) {
      const entry = getHarnessEntry(tc.input);
      expect(entry, tc.input).toBeDefined();
      expect(entry?.harness, tc.input).toBe(tc.harness);
      expect(resolveProviderIdForHarness(tc.input) ?? null, tc.input).toBe(tc.providerId);
      expect(entry?.kind, tc.input).toBe(tc.kind);
      expect(isSpawnableHarness(tc.input), tc.input).toBe(tc.spawnable);
      expect(isLocalEndpointHarness(tc.input), tc.input).toBe(tc.kind === "local_endpoint");
      expect(isHttpEndpointHarness(tc.input), tc.input).toBe(tc.kind === "http_endpoint");
    }
  });

  it("matches all lockCases in resolveAfProvider", async () => {
    const root = mkdtempSync(join(tmpdir(), "codeden-parity-lock-"));
    dirs.push(root);
    const binDir = join(root, "bin");
    const secretDir = join(root, ".claude");
    const emptyDir = join(root, "subdir");
    mkdirSync(binDir, { recursive: true });
    mkdirSync(secretDir, { recursive: true });
    mkdirSync(emptyDir, { recursive: true });

    const afBin = join(binDir, "af");
    writeFileSync(afBin, "#!/bin/sh\nexit 0\n", { mode: 0o755 });
    chmodSync(afBin, 0o755);

    const providerBin = join(binDir, "claude");
    writeFileSync(providerBin, "#!/bin/sh\necho 2.9.9\n", { mode: 0o755 });
    chmodSync(providerBin, 0o755);

    const nonExecBin = join(binDir, "non-exec");
    writeFileSync(nonExecBin, "#!/bin/sh\necho 2.9.9\n", { mode: 0o644 });
    chmodSync(nonExecBin, 0o644);

    const secretFile = join(secretDir, ".credentials.json");
    writeFileSync(secretFile, '{"token":"secret"}\n', { mode: 0o755 });
    chmodSync(secretFile, 0o755);

    const afSymlink = join(binDir, "af-link");
    const providerSymlink = join(binDir, "claude-link");
    const secretSymlink = join(binDir, "secret-link");
    symlinkSync(afBin, afSymlink);
    symlinkSync(providerBin, providerSymlink);
    symlinkSync(secretFile, secretSymlink);

    const placeholders: Record<string, string> = {
      $AF_BIN: afBin,
      $AF_SYMLINK: afSymlink,
      $PROVIDER_BIN: providerBin,
      $PROVIDER_SYMLINK: providerSymlink,
      $PROVIDER_SHA256: sha256Hex(providerBin),
      $NON_EXEC_BIN: nonExecBin,
      $NON_EXEC_SHA256: sha256Hex(nonExecBin),
      $SECRET_SYMLINK: secretSymlink,
      $SECRET_SHA256: sha256Hex(secretFile),
      $DIR_PATH: emptyDir,
    };

    for (const tc of FIXTURE.lockCases) {
      const stateRoot = join(root, `state-${tc.name}`);
      mkdirSync(stateRoot, { recursive: true });
      const lockObj = replacePlaceholders(tc.lock, placeholders);
      writeFileSync(join(stateRoot, "tools.lock.json"), JSON.stringify(lockObj));
      const opts: SessionOptions & { afScope: AfScope } = {
        sessionId: `parity-${tc.name}`,
        role: "agent",
        cwd: root,
        autonomy: "auto",
        mcpServers: [],
        additionalDirectories: [],
        planMode: false,
        env: { AGENT_FLOW_STATE_ROOT: stateRoot },
        afScope: {
          run: "run-parity",
          attempt: 0,
          statusFile: join(stateRoot, "status.json"),
        },
      };
      if (tc.expectOk) {
        const resolved = await resolveAfProvider(opts, tc.provider, "1.0.0");
        expect(resolved.executable.kind, tc.name).toBe("native");
      } else {
        await expect(resolveAfProvider(opts, tc.provider, "1.0.0"), tc.name).rejects.toThrow(
          ProviderSessionError,
        );
      }
    }
  });

  it("matches all skillManifestCases in verifySkillManifest", () => {
    const base = mkdtempSync(join(tmpdir(), "af-parity-skill-"));
    dirs.push(base);
    const skillRoot = join(base, "skill");
    mkdirSync(join(skillRoot, "references"), { recursive: true });
    const skillContent = "# Skill\nBody\n";
    const refContent = "Reference guide\n";
    const outsideContent = "outside secret";
    const envContent = "SECRET=1\n";

    writeFileSync(join(skillRoot, "SKILL.md"), skillContent);
    writeFileSync(join(skillRoot, "references", "guide.md"), refContent);
    writeFileSync(join(skillRoot, ".env"), envContent);
    writeFileSync(join(base, "outside.txt"), outsideContent);
    symlinkSync(join(base, "outside.txt"), join(skillRoot, "escape-link.md"));

    const placeholders: Record<string, string | number> = {
      "sha256:$SKILL_MD_SHA256": `sha256:${sha256Hex(join(skillRoot, "SKILL.md"))}`,
      $SKILL_MD_SIZE: Buffer.byteLength(skillContent),
      "sha256:$REF_GUIDE_SHA256": `sha256:${sha256Hex(join(skillRoot, "references", "guide.md"))}`,
      $REF_GUIDE_SIZE: Buffer.byteLength(refContent),
      "sha256:$OUTSIDE_SHA256": `sha256:${sha256Hex(join(base, "outside.txt"))}`,
      $OUTSIDE_SIZE: Buffer.byteLength(outsideContent),
      "sha256:$ENV_SHA256": `sha256:${sha256Hex(join(skillRoot, ".env"))}`,
      $ENV_SIZE: Buffer.byteLength(envContent),
    };

    expect(FIXTURE.skillManifestCases.length).toBeGreaterThan(0);
    for (const tc of FIXTURE.skillManifestCases) {
      const manifestObj = replacePlaceholders(tc.manifest, placeholders) as Record<string, unknown>;
      if (tc.expectOk) {
        const result = verifySkillManifest(skillRoot, manifestObj);
        expect(result.ok, tc.name).toBe(true);
        expect(
          result.verified.map((v) => v.uri),
          tc.name,
        ).toEqual(tc.expectedUris);
      } else {
        let caught: unknown;
        try {
          verifySkillManifest(skillRoot, manifestObj);
        } catch (err) {
          caught = err;
        }
        expect(caught, tc.name).toBeInstanceOf(SkillManifestError);
        expect((caught as SkillManifestError).code, tc.name).toBe(tc.errorCode);
      }
    }
  });

  it("matches all mcpRedactCases in redactMcpTarget", () => {
    expect(FIXTURE.mcpRedactCases.length).toBeGreaterThan(0);
    for (const tc of FIXTURE.mcpRedactCases) {
      const result = redactMcpTarget(tc.input);
      expect(result, tc.name).toEqual(tc.expected);
    }
  });

  it("matches all shimReportCases in computeShimReport", () => {
    expect(FIXTURE.shimReportCases.length).toBeGreaterThan(0);
    for (const tc of FIXTURE.shimReportCases) {
      if (tc.expectOk) {
        expect(computeShimReport(tc.input), tc.name).toEqual(tc.expected);
      } else {
        let caught: unknown;
        try {
          computeShimReport(tc.input);
        } catch (err) {
          caught = err;
        }
        expect(caught, tc.name).toBeInstanceOf(ShimReportError);
        expect((caught as ShimReportError).code, tc.name).toBe(tc.errorCode);
      }
    }
  });

  it("matches all envelopeValidateCases in validateEnvelope", () => {
    expect(FIXTURE.envelopeValidateCases.length).toBeGreaterThan(0);
    const multibyteNames = FIXTURE.envelopeValidateCases
      .filter((tc) => tc.name.includes("utf8_bytes_multibyte"))
      .map((tc) => tc.name);
    expect(multibyteNames).toEqual([
      "accepts_extension_entry_255_utf8_bytes_multibyte",
      "accepts_extension_entry_256_utf8_bytes_multibyte",
      "rejects_extension_entry_259_utf8_bytes_multibyte",
    ]);
    for (const tc of FIXTURE.envelopeValidateCases) {
      if (tc.expectOk) {
        const result = validateEnvelope(tc.kind, tc.input);
        const expected = tc.expected ?? {};
        if (tc.kind === "subscription") {
          expect(result, tc.name).toEqual({
            ok: true,
            kind: "subscription",
            source: expected.source,
            trust: expected.trust,
            taint: expected.taint,
            authorityCeiling: expected.authority_ceiling,
          });
        } else {
          expect(result, tc.name).toEqual(expected);
        }
      } else {
        let caught: unknown;
        try {
          validateEnvelope(tc.kind, tc.input);
        } catch (err) {
          caught = err;
        }
        expect(caught, tc.name).toBeInstanceOf(EnvelopeValidateError);
        expect((caught as EnvelopeValidateError).code, tc.name).toBe(tc.errorCode);
      }
    }
  });

  it("matches all subscriptionStepCases in stepSubscription", () => {
    expect(FIXTURE.subscriptionStepCases.length).toBeGreaterThan(0);
    for (const tc of FIXTURE.subscriptionStepCases) {
      if (tc.expectOk) {
        expect(
          stepSubscription({
            state: tc.state as SubscriptionState,
            event: tc.event as SubscriptionEvent,
          }),
          tc.name,
        ).toEqual({
          nextState: tc.nextState,
          action: tc.action,
          reason: tc.reason,
        });
      } else {
        let caught: unknown;
        try {
          stepSubscription({
            state: tc.state as SubscriptionState,
            event: tc.event as SubscriptionEvent,
          });
        } catch (err) {
          caught = err;
        }
        expect(caught, tc.name).toBeInstanceOf(SubscriptionFsmError);
        expect((caught as SubscriptionFsmError).code, tc.name).toBe(tc.errorCode);
      }
    }
  });

  it("matches all frameRpcCases in frameRpcLines", () => {
    expect(FIXTURE.frameRpcCases.length).toBeGreaterThan(0);
    for (const tc of FIXTURE.frameRpcCases) {
      if (tc.expectOk) {
        const lines = frameRpcLines(tc.raw, tc.maxLineBytes);
        expect(
          lines.map((line) => JSON.parse(line) as unknown),
          tc.name,
        ).toEqual(tc.expectedFrames);
      } else {
        let caught: unknown;
        try {
          frameRpcLines(tc.raw, tc.maxLineBytes);
        } catch (err) {
          caught = err;
        }
        expect(caught, tc.name).toBeInstanceOf(FrameRpcError);
        expect((caught as FrameRpcError).code, tc.name).toBe(tc.errorCode);
      }
    }
  });

  it("enforces FAKE_* boundary across VITEST=true and non-VITEST modes in envFakeBoundaryCases", () => {
    expect(FIXTURE.envFakeBoundaryCases.length).toBeGreaterThan(0);
    const prevVitest = process.env.VITEST;
    try {
      for (const tc of FIXTURE.envFakeBoundaryCases) {
        process.env.VITEST = "true";
        expect(
          agentEnv({}, tc.base, { allowKeys: tc.allowKeys, stripKeys: tc.stripKeys }),
          `${tc.name} (VITEST=true)`,
        ).toEqual(tc.expectedTsVitest);

        delete process.env.VITEST;
        expect(
          agentEnv({}, tc.base, { allowKeys: tc.allowKeys, stripKeys: tc.stripKeys }),
          `${tc.name} (VITEST unset)`,
        ).toEqual(tc.expectedTsNonVitest);
        expect(tc.expectedRust, `${tc.name} matches Rust boundary`).toEqual(tc.expectedTsNonVitest);
      }
    } finally {
      if (prevVitest === undefined) {
        delete process.env.VITEST;
      } else {
        process.env.VITEST = prevVitest;
      }
    }
  });

  it("matches all egressIpCases in checkEgressIp", () => {
    expect(FIXTURE.egressIpCases.length).toBeGreaterThan(0);
    for (const tc of FIXTURE.egressIpCases) {
      if (tc.expectOk) {
        expect(checkEgressIp(tc.ip, tc.allowLoopback), tc.name).toEqual({
          ok: true,
          allowed: true,
          address: tc.expectedAddress,
          family: tc.expectedFamily,
        });
      } else {
        let caught: unknown;
        try {
          checkEgressIp(tc.ip, tc.allowLoopback);
        } catch (err) {
          caught = err;
        }
        expect(caught, tc.name).toBeInstanceOf(EgressIpError);
        expect((caught as EgressIpError).code, tc.name).toBe(tc.errorCode);
      }
    }
  });
});
