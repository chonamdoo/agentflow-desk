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
import type { AfScope, SessionOptions } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { ProviderSessionError } from "../src/adapter";
import {
  getHarnessEntry,
  isSpawnableHarness,
  resolveProviderIdForHarness,
} from "../src/harness-map";
import { isSecretPath } from "../src/policy/paths";
import { isProviderLoginFile } from "../src/policy/provider-logins";
import { resolveAfProvider } from "../src/util/af-provider";
import { agentEnv } from "../src/util/agent-env";
import {
  assertScopeSupported,
  buildProviderEnv,
  scopeTierForProvider,
} from "../src/util/execution-envelope";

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
  skillManifestCases: unknown[];
  mcpRedactCases: unknown[];
  shimReportCases: unknown[];
  envelopeValidateCases: unknown[];
  subscriptionStepCases: unknown[];
  scopeUnknownCases: Array<{
    provider: string;
    scoped: boolean;
    rustErrorCode: string;
    tsTier: string;
    tsAllowed: boolean;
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

function replacePlaceholders(value: unknown, map: Record<string, string>): unknown {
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
    expect(Array.isArray(FIXTURE.skillManifestCases)).toBe(true);
    expect(Array.isArray(FIXTURE.mcpRedactCases)).toBe(true);
    expect(Array.isArray(FIXTURE.shimReportCases)).toBe(true);
    expect(Array.isArray(FIXTURE.envelopeValidateCases)).toBe(true);
    expect(Array.isArray(FIXTURE.subscriptionStepCases)).toBe(true);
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

  it("matches all scopeCases in scopeTierForProvider and assertScopeSupported", () => {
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
});
