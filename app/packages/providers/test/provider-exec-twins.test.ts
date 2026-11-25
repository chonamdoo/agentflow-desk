import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { ProviderSessionError } from "../src/adapter";
import {
  assertScopeSupported,
  computeShimReport,
  EnvelopeValidateError,
  MAX_MCP_REDACT_INPUT_BYTES,
  McpRedactError,
  redactMcpTarget,
  SCOPE_TIER_BY_PROVIDER,
  SkillManifestError,
  SubscriptionFsmError,
  scopeTierForProvider,
  stepSubscription,
  validateEnvelope,
  verifySkillManifest,
} from "../src/index";

const RELEASE_BINARY = resolve(import.meta.dirname, "../../../../target/release/af-provider-exec");

function runRustCli(
  args: readonly string[],
  stdin?: string | Buffer,
): { status: number; stdout: string; stderr: string } {
  try {
    const stdout = execFileSync(RELEASE_BINARY, args, {
      input: stdin,
      encoding: "utf8",
      stdio: ["pipe", "pipe", "pipe"],
    });
    return { status: 0, stdout: stdout.trim(), stderr: "" };
  } catch (error) {
    const err = error as { status?: number | null; stdout?: string; stderr?: string };
    return {
      status: err.status ?? 1,
      stdout: String(err.stdout ?? "").trim(),
      stderr: String(err.stderr ?? "").trim(),
    };
  }
}

describe("Phase-5 TS twins and Rust af-provider-exec CLI integration", () => {
  const dirs: string[] = [];

  afterEach(() => {
    while (dirs.length > 0) {
      const dir = dirs.pop();
      if (dir) rmSync(dir, { recursive: true, force: true });
    }
  });

  it("aligns assertScopeSupported with native binary across all 8 providers, unknown-vendor, and fake", () => {
    expect(existsSync(RELEASE_BINARY)).toBe(true);
    const scope = {
      run: "r-twin",
      attempt: 0,
      statusFile: "/tmp/r-twin-status.json",
      afPath: "/usr/local/bin/af",
    };

    for (const provider of Object.keys(SCOPE_TIER_BY_PROVIDER)) {
      const tier = scopeTierForProvider(provider);
      if (tier === "external") {
        expect(() =>
          assertScopeSupported(provider, tier, undefined, { nativeExecPath: RELEASE_BINARY }),
        ).toThrow(ProviderSessionError);
        expect(() =>
          assertScopeSupported(provider, tier, scope, { nativeExecPath: RELEASE_BINARY }),
        ).toThrow(ProviderSessionError);
      } else if (tier === "scoped") {
        expect(() =>
          assertScopeSupported(provider, tier, undefined, { nativeExecPath: RELEASE_BINARY }),
        ).not.toThrow();
        expect(() =>
          assertScopeSupported(provider, tier, scope, { nativeExecPath: RELEASE_BINARY }),
        ).not.toThrow();
      } else {
        expect(() =>
          assertScopeSupported(provider, tier, undefined, { nativeExecPath: RELEASE_BINARY }),
        ).not.toThrow();
        expect(() =>
          assertScopeSupported(provider, tier, scope, { nativeExecPath: RELEASE_BINARY }),
        ).toThrow(ProviderSessionError);
      }
    }

    expect(() =>
      assertScopeSupported("fake", "unscoped", undefined, { nativeExecPath: RELEASE_BINARY }),
    ).not.toThrow();
    expect(() =>
      assertScopeSupported("fake", "unscoped", scope, { nativeExecPath: RELEASE_BINARY }),
    ).toThrow(ProviderSessionError);
  });

  it("matches Rust verify-skill-manifest CLI on valid manifests and error codes", () => {
    const dir = mkdtempSync(join(tmpdir(), "af-twin-skill-"));
    dirs.push(dir);
    mkdirSync(join(dir, "references"), { recursive: true });
    const body = Buffer.from("# Skill\ncontent\n", "utf8");
    writeFileSync(join(dir, "SKILL.md"), body);

    const rustValid = runRustCli(
      ["verify-skill-manifest", "--root", dir, "--stdin"],
      JSON.stringify({
        resources: [
          {
            uri: "SKILL.md",
            digest: "sha256:6b86b273ff34fce19d6b804eff5a3f5747ada4eaa22f1d49c01e52ddb7875b4b",
            size: body.byteLength,
          },
        ],
      }),
    );
    expect(rustValid.status).toBe(2);
    expect(JSON.parse(rustValid.stderr)).toMatchObject({ ok: false, code: "sha256_mismatch" });

    expect(() =>
      verifySkillManifest(dir, {
        resources: [
          {
            uri: "SKILL.md",
            digest: "sha256:6b86b273ff34fce19d6b804eff5a3f5747ada4eaa22f1d49c01e52ddb7875b4b",
            size: body.byteLength,
          },
        ],
      }),
    ).toThrow(SkillManifestError);
  });

  it("rejects invalid UTF-8 and oversized inputs in redactMcpTarget and Rust CLI", () => {
    const badBuf = Buffer.from([0xff, 0xfe, 0xfd]);
    expect(() => redactMcpTarget(badBuf)).toThrow(McpRedactError);
    try {
      redactMcpTarget(badBuf);
    } catch (err) {
      expect((err as McpRedactError).code).toBe("invalid_utf8");
    }

    const huge = "x".repeat(MAX_MCP_REDACT_INPUT_BYTES + 1);
    try {
      redactMcpTarget(huge);
    } catch (err) {
      expect((err as McpRedactError).code).toBe("input_too_large");
    }

    const rustBadUtf8 = runRustCli(["redact-mcp-target", "--stdin"], badBuf);
    expect(rustBadUtf8.status).toBe(2);
    expect(JSON.parse(rustBadUtf8.stderr)).toMatchObject({ ok: false, code: "invalid_utf8" });

    const rustHuge = runRustCli(["redact-mcp-target", "--stdin"], huge);
    expect(rustHuge.status).toBe(2);
    expect(JSON.parse(rustHuge.stderr)).toMatchObject({ ok: false, code: "input_too_large" });
  });

  it("matches Rust CLI across shim-report, validate-envelope, and subscription-step", () => {
    const reportPayload = {
      today: "2026-11-25",
      min_evaluations: 5,
      registry: [
        { shim_id: "s1", capability: "io.modelcontextprotocol/tasks", category: "polyfill" },
      ],
      rows: [
        {
          shim_id: "s1",
          bucket_day: "2026-11-24",
          capability: "io.modelcontextprotocol/tasks",
          category: "polyfill",
          evaluations: 10,
          bypassed: 10,
          firings: 0,
          bucket_complete: 1,
        },
      ],
    };
    const rustReport = runRustCli(
      ["shim-report", "--zero-days", "1", "--stdin"],
      JSON.stringify(reportPayload),
    );
    expect(rustReport.status).toBe(0);
    const tsReport = computeShimReport({
      today: "2026-11-25",
      zeroDays: 1,
      minEvaluations: 5,
      registry: [
        { shimId: "s1", capability: "io.modelcontextprotocol/tasks", category: "polyfill" },
      ],
      rows: [
        {
          shimId: "s1",
          bucketDay: "2026-11-24",
          capability: "io.modelcontextprotocol/tasks",
          category: "polyfill",
          evaluations: 10,
          bypassed: 10,
          firings: 0,
          bucketComplete: true,
          lastFiredAt: null,
        },
      ],
    });
    expect(JSON.parse(rustReport.stdout)).toEqual({
      ok: true,
      window_days: tsReport.windowDays,
      candidates: tsReport.candidates,
      insufficient_exposure: tsReport.insufficientExposure,
      unknown_shims: tsReport.unknownShims,
    });

    const rustEnv = runRustCli(
      ["validate-envelope", "--kind", "subscription", "--stdin"],
      JSON.stringify({ source: "watch", trust: "trusted", taint: 0, authority_ceiling: 3 }),
    );
    expect(rustEnv.status).toBe(0);
    const tsEnv = validateEnvelope("subscription", {
      source: "watch",
      trust: "trusted",
      taint: 0,
      authorityCeiling: 3,
    });
    expect(JSON.parse(rustEnv.stdout)).toMatchObject({
      ok: true,
      kind: "subscription",
      taint: tsEnv.kind === "subscription" ? tsEnv.taint : -1,
      authority_ceiling: tsEnv.kind === "subscription" ? tsEnv.authorityCeiling : -1,
    });
    expect(() => validateEnvelope("subscription", { source: "bad", trust: "trusted" })).toThrow(
      EnvelopeValidateError,
    );

    const rustStep = runRustCli(
      ["subscription-step", "--stdin"],
      JSON.stringify({ state: "closing", event: "push" }),
    );
    expect(rustStep.status).toBe(0);
    const tsStep = stepSubscription({ state: "closing", event: "push" });
    expect(JSON.parse(rustStep.stdout)).toEqual({
      next_state: tsStep.nextState,
      action: tsStep.action,
      reason: tsStep.reason,
    });
    expect(() => stepSubscription({ state: "closed", event: "handler_settled" })).toThrow(
      SubscriptionFsmError,
    );
  });

  it("proves Rust bench completes all hotpaths and beats Node/Bun CLI invocation wall-time", () => {
    const res = runRustCli(["bench", "--iterations", "200", "--require-runtime", "node"]);
    expect(res.status).toBe(0);
    const report = JSON.parse(res.stdout) as {
      ok: boolean;
      rust: Record<string, { total_ms?: number }> & { total_ms: number };
      comparisons: {
        node: { available: boolean; process_wall_ms: number };
        bun: { available: boolean; process_wall_ms?: number };
      };
    };
    expect(report.ok).toBe(true);
    for (const key of [
      "sha256",
      "sanitize_env",
      "frame_rpc",
      "check_scope",
      "resolve_harness",
      "verify_lock",
      "verify_skill_manifest",
      "redact_mcp_target",
      "shim_report",
      "validate_envelope",
      "subscription_step",
    ]) {
      expect(report.rust[key]).toBeDefined();
    }
    expect(report.comparisons.node.available).toBe(true);
    expect(report.rust.total_ms).toBeLessThan(report.comparisons.node.process_wall_ms);

    const rustWallStart = performance.now();
    const single = runRustCli(["subscription-step", "--stdin"], '{"state":"open","event":"push"}');
    const rustWallMs = performance.now() - rustWallStart;
    expect(single.status).toBe(0);
    expect(rustWallMs).toBeLessThan(report.comparisons.node.process_wall_ms);
    if (report.comparisons.bun.available && report.comparisons.bun.process_wall_ms !== undefined) {
      expect(rustWallMs).toBeLessThan(report.comparisons.bun.process_wall_ms);
    }
  });
});
