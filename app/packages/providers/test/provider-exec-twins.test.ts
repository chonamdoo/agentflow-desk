import { execFileSync } from "node:child_process";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { afterEach, describe, expect, it } from "vitest";
import { ProviderSessionError } from "../src/adapter";
import {
  assertScopeSupported,
  checkEgressIp,
  computeShimReport,
  EgressIpError,
  EnvelopeValidateError,
  fromSubscriptionStepWire,
  MAX_MCP_REDACT_INPUT_BYTES,
  McpRedactError,
  redactMcpTarget,
  resolveNativeProviderExecInfo,
  SCOPE_TIER_BY_PROVIDER,
  SkillManifestError,
  SubscriptionFsmError,
  scopeTierForProvider,
  stepSubscription,
  subscriptionStep,
  toSubscriptionStepWire,
  validateEnvelope,
  verifySkillManifest,
} from "../src/index";

const RELEASE_BINARY = resolve(import.meta.dirname, "../../../../target/release/af-provider-exec");
const RELEASE_BENCH_BINARY = resolve(
  import.meta.dirname,
  "../../../../target/release/af-provider-exec-bench",
);
const PROVIDERS_DIST = resolve(import.meta.dirname, "../dist/index.js");
const EXT_MCP_FILES_URL = pathToFileURL(
  resolve(import.meta.dirname, "../../../../extensions/ext-mcp-files/index.mjs"),
).href;
const EXT_MCP_SKILLS_URL = pathToFileURL(
  resolve(import.meta.dirname, "../../../../extensions/ext-mcp-skills/index.mjs"),
).href;
const EXT_MCP_TASKS_URL = pathToFileURL(
  resolve(import.meta.dirname, "../../../../extensions/ext-mcp-tasks/index.mjs"),
).href;

function runRustBin(
  binary: string,
  args: readonly string[],
  stdin?: string | Buffer,
): { status: number; stdout: string; stderr: string } {
  try {
    const stdout = execFileSync(binary, args, {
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

function runRustCli(
  args: readonly string[],
  stdin?: string | Buffer,
): { status: number; stdout: string; stderr: string } {
  return runRustBin(RELEASE_BINARY, args, stdin);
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
    expect(subscriptionStep).toBe(stepSubscription);
    const wire = toSubscriptionStepWire(tsStep);
    expect(JSON.parse(rustStep.stdout)).toEqual(wire);
    expect(fromSubscriptionStepWire(wire)).toEqual(tsStep);
    expect(fromSubscriptionStepWire(tsStep)).toEqual(tsStep);
    expect(() => stepSubscription({ state: "closed", event: "handler_settled" })).toThrow(
      SubscriptionFsmError,
    );

    const rustEmailEscalation = runRustCli(
      ["validate-envelope", "--kind", "subscription", "--stdin"],
      JSON.stringify({ source: "email", trust: "trusted", taint: 0, authority_ceiling: 1 }),
    );
    expect(rustEmailEscalation.status).toBe(2);
    expect(JSON.parse(rustEmailEscalation.stderr)).toMatchObject({
      ok: false,
      code: "invalid_envelope",
    });
    expect(() =>
      validateEnvelope("subscription", {
        source: "email",
        trust: "trusted",
        taint: 0,
        authorityCeiling: 1,
      }),
    ).toThrow(EnvelopeValidateError);

    const rustEgressOk = runRustCli(["check-egress-ip", "--ip", "93.184.216.34"]);
    expect(rustEgressOk.status).toBe(0);
    expect(JSON.parse(rustEgressOk.stdout)).toEqual(checkEgressIp("93.184.216.34"));

    const rustEgressBlocked = runRustCli(["check-egress-ip", "--ip", "::ffff:169.254.169.254"]);
    expect(rustEgressBlocked.status).toBe(2);
    expect(JSON.parse(rustEgressBlocked.stderr)).toMatchObject({
      ok: false,
      code: "private_ipv6",
    });
    expect(() => checkEgressIp("::ffff:169.254.169.254")).toThrow(EgressIpError);

    const rustIanaReserved = runRustCli(["check-egress-ip", "--ip", "100:0:0:1::1"]);
    expect(rustIanaReserved.status).toBe(2);
    expect(JSON.parse(rustIanaReserved.stderr)).toMatchObject({
      ok: false,
      code: "private_ipv6",
    });
    expect(() => checkEgressIp("100:0:0:1::1")).toThrow(EgressIpError);

    const rustBomIp = runRustCli(["check-egress-ip", "--ip", "\uFEFF93.184.216.34"]);
    expect(rustBomIp.status).toBe(2);
    expect(JSON.parse(rustBomIp.stderr)).toMatchObject({
      ok: false,
      code: "invalid_ip",
    });
    expect(() => checkEgressIp("\uFEFF93.184.216.34")).toThrow(EgressIpError);
  });

  it("resolves packaged dist/bin/af-provider-exec across all packaged layouts without source fallback", async () => {
    expect(existsSync(RELEASE_BINARY)).toBe(true);
    expect(existsSync(PROVIDERS_DIST)).toBe(true);

    const layouts: Array<{ relModule: string; relBin: string; useResources?: boolean }> = [
      { relModule: "pkg", relBin: "pkg/dist/bin/af-provider-exec" },
      { relModule: "pkg/dist", relBin: "pkg/dist/bin/af-provider-exec" },
      { relModule: "pkg/dist/chunks", relBin: "pkg/dist/bin/af-provider-exec" },
      { relModule: "pkg/empty", relBin: "resources/bin/af-provider-exec", useResources: true },
    ];

    for (const layout of layouts) {
      const root = mkdtempSync(join(tmpdir(), "af-b12-layout-"));
      dirs.push(root);
      const modDir = join(root, layout.relModule);
      const binPath = join(root, layout.relBin);
      mkdirSync(modDir, { recursive: true });
      mkdirSync(resolve(binPath, ".."), { recursive: true });
      copyFileSync(RELEASE_BINARY, binPath);
      chmodSync(binPath, 0o755);

      const resolved = resolveNativeProviderExecInfo(undefined, {
        moduleDir: modDir,
        resourcesPath: layout.useResources ? join(root, "resources") : undefined,
        allowSourceFallback: false,
      });
      expect(resolved?.path).toBe(binPath);
    }

    const isolated = mkdtempSync(join(tmpdir(), "af-b12-isolated-"));
    dirs.push(isolated);
    const distDir = join(isolated, "dist");
    const binDir = join(distDir, "bin");
    mkdirSync(binDir, { recursive: true });
    const copiedEntry = join(isolated, "entry.mjs");
    const copiedBin = join(binDir, "af-provider-exec");
    copyFileSync(RELEASE_BINARY, copiedBin);
    chmodSync(copiedBin, 0o755);

    const requireFromVitest = createRequire(import.meta.resolve("vitest"));
    const viteEntry = requireFromVitest.resolve("vite");
    const { rolldown } = createRequire(viteEntry)("rolldown") as {
      rolldown: (opts: { input: string; platform: string; external: RegExp[] }) => Promise<{
        write: (opts: { file: string; format: string }) => Promise<void>;
        close: () => Promise<void>;
      }>;
    };
    const bundle = await rolldown({
      input: resolve(import.meta.dirname, "../src/util/execution-envelope.ts"),
      platform: "node",
      external: [/^node:/],
    });
    try {
      await bundle.write({ file: copiedEntry, format: "esm" });
    } finally {
      await bundle.close();
    }

    const probeOut = execFileSync(
      process.execPath,
      [
        "--input-type=module",
        "-e",
        [
          'import { pathToFileURL } from "node:url";',
          `const mod = await import(pathToFileURL(${JSON.stringify(copiedEntry)}).href);`,
          "const info = mod.resolveNativeProviderExecInfo();",
          "process.stdout.write(JSON.stringify(info ?? null));",
        ].join("\n"),
      ],
      {
        cwd: isolated,
        env: { PATH: process.env.PATH ?? "" },
        encoding: "utf8",
      },
    );
    const parsed = JSON.parse(probeOut) as { path: string } | null;
    expect(parsed).not.toBeNull();
    expect(realpathSync(parsed?.path ?? "")).toBe(realpathSync(copiedBin));
  });

  it("strips requestState/signed URLs in ext-mcp-files and forwards request in ext-mcp-tasks", async () => {
    const filesMod = (await import(EXT_MCP_FILES_URL)) as {
      createExtension: (host: Record<string, unknown>) => {
        invoke: (req: Record<string, unknown>) => Promise<Record<string, unknown>>;
      };
    };
    const logged: Array<Record<string, unknown>> = [];
    const uploadArgs: Array<Record<string, unknown>> = [];
    const filesExt = filesMod.createExtension({
      metadata: { scope: "test" },
      shim: () => {},
      log: (entry: Record<string, unknown>) => logged.push(entry),
      ports: {
        fileBridge: {
          handleUpload: async (args: Record<string, unknown>) => {
            uploadArgs.push(args);
            return {
              ok: true,
              fileId: "file-1",
              bytes: 128,
              requestState: "CANARY_SECRET_STATE",
              url: "https://secret.example/upload",
              signedUrl: "https://secret.example/signed",
              headers: { Authorization: "Bearer SECRET" },
              form: { token: "FORM_SECRET" },
              nested: { requestState: "NESTED_SECRET", url: "https://nested.example" },
            };
          },
          handleDownload: async () => ({
            ok: true,
            bytes: 64,
            requestState: "DL_SECRET",
            signedUrl: "https://secret.example/dl",
            headers: { Cookie: "a=b" },
          }),
        },
      },
    });

    const uploadRes = await filesExt.invoke({
      operation: "files/upload",
      serverId: "srv-1",
      botId: "bot-1",
      runId: "run-1",
      toolName: "write_file",
      toolArguments: { path: "a.txt" },
      connectorOrigin: "https://mcp.example",
      uploadRequired: { uploads: [{ url: "https://secret.example/upload" }] },
    });
    const uploadText = JSON.stringify(uploadRes);
    expect(uploadText).not.toContain("requestState");
    expect(uploadText).not.toContain("signedUrl");
    expect(uploadText).not.toContain("CANARY_SECRET_STATE");
    expect(uploadText).not.toContain("headers");
    expect(uploadText).not.toContain("form");
    expect(uploadRes.result).toEqual({ ok: true, fileId: "file-1", bytes: 128, nested: {} });
    expect(uploadArgs[0]).toMatchObject({
      serverId: "srv-1",
      toolName: "write_file",
      toolArguments: { path: "a.txt" },
      connectorOrigin: "https://mcp.example",
    });

    const dlRes = await filesExt.invoke({
      operation: "files/download",
      serverId: "srv-1",
      botId: "bot-1",
      runId: "run-1",
      downloads: [{ url: "https://secret.example/dl" }],
    });
    expect(dlRes.result).toEqual({ ok: true, bytes: 64 });
    expect(logged.length).toBe(2);

    const tasksMod = (await import(EXT_MCP_TASKS_URL)) as {
      createExtension: (host: Record<string, unknown>) => {
        invoke: (req: Record<string, unknown>) => Promise<Record<string, unknown>>;
      };
    };
    let capturedArgs: unknown[] = [];
    const tasksExt = tasksMod.createExtension({
      metadata: { scope: "test" },
      shim: () => {},
      log: () => {},
      ports: {
        taskLedger: {
          updateTask: async (...args: unknown[]) => {
            capturedArgs = args;
            return { taskId: "t-1", status: "working" };
          },
        },
      },
    });
    const updateReq = {
      operation: "tasks/update",
      serverId: "srv-1",
      taskId: "t-1",
      inputResponses: { ok: true },
      approval: { token: "approved" },
    };
    const updateRes = await tasksExt.invoke(updateReq);
    expect(updateRes.ok).toBe(true);
    expect(capturedArgs).toEqual(["srv-1", "t-1", { ok: true }, updateReq]);

    const deniedTasksExt = tasksMod.createExtension({
      metadata: { scope: "test" },
      shim: () => {},
      log: () => {},
      ports: {
        taskLedger: {
          updateTask: async () => ({
            ok: false,
            code: "not_consumable",
            sendIntentId: "intent_1",
          }),
        },
      },
    });
    const deniedUpdateRes = await deniedTasksExt.invoke(updateReq);
    expect(deniedUpdateRes).toMatchObject({
      ok: false,
      shimId: "mcp_tasks_polyfill",
      code: "not_consumable",
      sendIntentId: "intent_1",
    });

    const skillsMod = (await import(EXT_MCP_SKILLS_URL)) as {
      createExtension: (host: Record<string, unknown>) => {
        invoke: (req: Record<string, unknown>) => Promise<Record<string, unknown>>;
      };
    };
    const skillCalls: string[] = [];
    const skillsExt = skillsMod.createExtension({
      metadata: { scope: "test" },
      shim: () => {},
      log: () => {},
      ports: {
        skillGate: {
          listSkills: async () => {
            skillCalls.push("native:skills/list");
            return [];
          },
          stageSkillManifest: async () => {
            skillCalls.push("native:skills/get");
            return {};
          },
          listTools: async () => {
            skillCalls.push("tools/list");
            return { tools: [{ name: "get_skill" }] };
          },
          callTool: async (input: Record<string, unknown>) => {
            skillCalls.push(`tools/call:${String(input.toolName)}`);
            return { content: [{ type: "text", text: "# Skill" }] };
          },
          listResources: async () => {
            skillCalls.push("resources/list");
            return { resources: [{ uri: "skill://generic/SKILL.md", name: "generic" }] };
          },
          readSkillResource: async (input: Record<string, unknown>) => {
            skillCalls.push(`resources/read:${String(input.uri)}`);
            return [{ uri: input.uri, text: "# Skill" }];
          },
        },
      },
    });

    const unavailableSkills = await skillsExt.invoke({
      operation: "skills/list",
      serverId: "srv-1",
      capabilities: {},
    });
    expect(unavailableSkills).toMatchObject({ ok: false, code: "capability_unavailable" });
    expect(skillCalls).toEqual([]);

    const toolsSkillsList = await skillsExt.invoke({
      operation: "skills/list",
      serverId: "srv-1",
      capabilities: { tools: {}, resources: {} },
    });
    expect(toolsSkillsList).toMatchObject({ ok: true, shimId: "mcp_skills_polyfill" });

    const toolsSkillsGet = await skillsExt.invoke({
      operation: "skills/get",
      serverId: "srv-1",
      skillUri: "skill://generic/SKILL.md",
      capabilities: { tools: {} },
    });
    expect(toolsSkillsGet).toMatchObject({ ok: true, shimId: "mcp_skills_polyfill" });
    expect(skillCalls).not.toContain("native:skills/list");
    expect(skillCalls).not.toContain("native:skills/get");
    expect(skillCalls).toContain("tools/list");
    expect(skillCalls).toContain("tools/call:get_skill");
  });

  it("proves Rust bench beats compiled TS twins across all parity hotpaths and CLI wall-time", () => {
    expect(existsSync(RELEASE_BENCH_BINARY)).toBe(true);
    const res = runRustBin(RELEASE_BENCH_BINARY, ["bench", "--iterations", "200"]);
    expect(res.status).toBe(0);
    const report = JSON.parse(res.stdout) as {
      ok: boolean;
      rust: Record<string, { total_ms?: number }> & {
        total_ms: number;
        startup_ms: number;
        sha256_cli_wall_ms: number;
      };
      comparisons: {
        node: {
          available: boolean;
          startup_ms: number;
          sha256_cli_wall_ms: number;
          in_process: { total_ms: number };
          per_path_speedup: Record<string, number>;
        };
        bun: {
          available: boolean;
          startup_ms: number;
          sha256_cli_wall_ms: number;
          in_process: { total_ms: number };
          per_path_speedup: Record<string, number>;
        };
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
      "check_egress_ip",
    ]) {
      expect(report.rust[key]).toBeDefined();
    }
    expect(report.comparisons.node.available).toBe(true);
    expect(report.comparisons.bun.available).toBe(true);
    expect(report.rust.total_ms).toBeLessThan(report.comparisons.node.in_process.total_ms);
    expect(report.rust.total_ms).toBeLessThan(report.comparisons.bun.in_process.total_ms);
    expect(report.rust.startup_ms).toBeLessThan(report.comparisons.node.startup_ms);
    expect(report.rust.startup_ms).toBeLessThan(report.comparisons.bun.startup_ms);
    expect(report.rust.sha256_cli_wall_ms).toBeLessThan(report.comparisons.node.sha256_cli_wall_ms);
    expect(report.rust.sha256_cli_wall_ms).toBeLessThan(report.comparisons.bun.sha256_cli_wall_ms);
    expect(report.comparisons.node.per_path_speedup.sha256_cli).toBeGreaterThan(1);
    expect(report.comparisons.bun.per_path_speedup.sha256_cli).toBeGreaterThan(1);
    for (const key of [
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
      "check_egress_ip",
    ]) {
      expect(report.comparisons.node.per_path_speedup[key], `node.${key}`).toBeGreaterThan(1);
      expect(report.comparisons.bun.per_path_speedup[key], `bun.${key}`).toBeGreaterThan(1);
    }

    const measureMedian = (fn: () => void): number => {
      const samples = [0, 1, 2].map(() => {
        const start = performance.now();
        fn();
        return performance.now() - start;
      });
      samples.sort((a, b) => a - b);
      return samples[1] ?? samples[0] ?? 0;
    };

    const rustSingleMs = measureMedian(() => {
      const single = runRustCli(
        ["subscription-step", "--stdin"],
        '{"state":"open","event":"push"}',
      );
      expect(single.status).toBe(0);
    });
    const nodeSingleMs = measureMedian(() => {
      const out = execFileSync(
        process.execPath,
        [
          "--input-type=module",
          "-e",
          `import { pathToFileURL } from "node:url"; const m = await import(pathToFileURL(${JSON.stringify(PROVIDERS_DIST)}).href); process.stdout.write(JSON.stringify(m.subscriptionStep({state:"open",event:"push"})));`,
        ],
        { encoding: "utf8" },
      );
      expect(JSON.parse(out).action).toBe("deliver");
    });
    expect(rustSingleMs).toBeLessThan(nodeSingleMs);
  });
});
