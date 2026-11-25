import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { AfScope, SessionOptions } from "@codeden/contracts";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { AcpAgentSpec } from "../src/acp/extensions";
import { AcpFlavorAdapter } from "../src/acp/flavor-adapter";
import { sanitizeAcpEnv, startAgent } from "../src/acp/process";
import { AcpRpc, AcpRpcError, MAX_ACP_STDERR_BYTES, METHOD_NOT_FOUND } from "../src/acp/rpc";
import { AcpSession } from "../src/acp/session";
import { setModel } from "../src/acp/setup";
import type { ProviderSession } from "../src/adapter";
import { CursorAdapter } from "../src/cursor/adapter";
import { parseCursorStatus, readCursorLogin } from "../src/cursor/detect";
import { GeminiAdapter } from "../src/gemini/adapter";
import { parseGeminiAuth, readGeminiAuth } from "../src/gemini/auth";
import { type ResolvedCommand, spawnResolved } from "../src/util/exec";
import { assertScopeSupported } from "../src/util/execution-envelope";

const SAMPLE_AF_SCOPE: AfScope = {
  run: "run-1",
  attempt: 0,
  statusFile: "/tmp/af-status.json",
  afPath: "/usr/local/bin/af",
};

const HARNESS_SCRIPT = `
import { appendFileSync, writeFileSync } from "node:fs";
import { createInterface } from "node:readline";

const env = process.env;
if (env.HARNESS_SPAWN_MARKER) {
  writeFileSync(env.HARNESS_SPAWN_MARKER, "spawned");
}
if (env.HARNESS_ENV_OUT) {
  writeFileSync(env.HARNESS_ENV_OUT, JSON.stringify(env));
}
const record = (entry) => {
  if (env.HARNESS_LOG) appendFileSync(env.HARNESS_LOG, JSON.stringify(entry) + "\\n");
};
const send = (msg) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", ...msg }) + "\\n");

if (env.HARNESS_STDERR_BYTES) {
  process.stderr.write("e".repeat(Number(env.HARNESS_STDERR_BYTES)));
}

let currentModel = env.HARNESS_INITIAL_MODEL || "auto";
const useConfigOptions = env.HARNESS_MODEL_MODE === "config";

const makeSetup = (model) =>
  useConfigOptions
    ? {
        modes: { currentModeId: "default", availableModes: [{ id: "default" }] },
        configOptions: [
          {
            id: "model",
            category: "model",
            type: "select",
            currentValue: model,
            options: [
              { value: "auto", name: "Auto" },
              { value: "good-model", name: "Good" },
            ],
          },
        ],
      }
    : {
        modes: { currentModeId: "default", availableModes: [{ id: "default" }] },
        models: {
          currentModelId: model,
          availableModels: [
            { modelId: "auto", name: "Auto" },
            { modelId: "good-model", name: "Good" },
          ],
        },
      };

createInterface({ input: process.stdin }).on("line", (line) => {
  const msg = JSON.parse(line);
  record({ method: msg.method, params: msg.params });
  switch (msg.method) {
    case "initialize": {
      const version = Number(env.HARNESS_PROTOCOL_VERSION ?? "1");
      return send({
        id: msg.id,
        result: {
          protocolVersion: version,
          agentCapabilities: {
            loadSession: env.HARNESS_CAN_LOAD !== "0",
            promptCapabilities: { image: false },
            mcpCapabilities: { http: false },
            sessionCapabilities: env.HARNESS_CAN_RESUME === "1" ? { resume: {} } : {},
          },
        },
      });
    }
    case "session/new":
      return send({
        id: msg.id,
        result: { sessionId: "new-sess-1", ...makeSetup(currentModel) },
      });
    case "session/resume":
      if (env.HARNESS_RESUME_BEHAVIOR === "method_not_found") {
        return send({ id: msg.id, error: { code: -32601, message: "Method not found" } });
      }
      if (env.HARNESS_RESUME_BEHAVIOR === "fail") {
        return send({ id: msg.id, error: { code: -32002, message: "Resume denied" } });
      }
      return send({
        id: msg.id,
        result: { sessionId: msg.params.sessionId, ...makeSetup(currentModel) },
      });
    case "session/load":
      if (env.HARNESS_LOAD_BEHAVIOR === "fail") {
        return send({ id: msg.id, error: { code: -32002, message: "Load failed" } });
      }
      return send({
        id: msg.id,
        result: makeSetup(currentModel),
      });
    case "session/set_model":
      if (env.HARNESS_SET_MODEL === "fail") {
        return send({ id: msg.id, error: { code: -32602, message: "Unknown model" } });
      }
      if (env.HARNESS_SET_MODEL === "mismatch") {
        return send({ id: msg.id, result: { currentModelId: "forced-fallback" } });
      }
      if (env.HARNESS_SET_MODEL === "empty") {
        currentModel = msg.params.modelId;
        return send({ id: msg.id, result: {} });
      }
      currentModel = msg.params.modelId;
      return send({ id: msg.id, result: { currentModelId: currentModel } });
    case "session/set_config_option":
      if (env.HARNESS_SET_MODEL === "fail") {
        return send({ id: msg.id, error: { code: -32602, message: "Config rejected" } });
      }
      if (env.HARNESS_SET_MODEL === "mismatch") {
        return send({ id: msg.id, result: makeSetup("forced-fallback") });
      }
      currentModel = msg.params.value;
      return send({ id: msg.id, result: makeSetup(currentModel) });
    case "session/prompt":
      return send({ id: msg.id, result: { stopReason: "end_turn" } });
    case "test/oversized": {
      const pad = "x".repeat(Number(env.HARNESS_OVERSIZED_BYTES || "4096"));
      return send({ id: msg.id, result: { pad } });
    }
    case "test/exit":
      process.exit(2);
      return;
    default:
      return send({ id: msg.id, error: { code: -32601, message: "Method not found" } });
  }
});
`;

let dir = "";
let harness: ResolvedCommand;
const sessions: ProviderSession[] = [];

function logFile(): string {
  return join(dir, "acp.log");
}

function logged(method?: string): Array<{ method: string; params: Record<string, unknown> }> {
  if (!existsSync(logFile())) return [];
  return readFileSync(logFile(), "utf8")
    .trim()
    .split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line) as { method: string; params: Record<string, unknown> })
    .filter((entry) => !method || entry.method === method);
}

function baseSessionOptions(extra: Partial<SessionOptions> = {}): SessionOptions {
  return {
    sessionId: "s1",
    role: "agent",
    cwd: dir,
    autonomy: "auto",
    mcpServers: [],
    additionalDirectories: [],
    planMode: false,
    ...extra,
    env: {
      HARNESS_LOG: logFile(),
      ...extra.env,
    },
  };
}

function baseSpec(extra: Partial<AcpAgentSpec> = {}): AcpAgentSpec {
  return {
    label: "TestACP",
    args: [],
    modes: { agent: "default" },
    ...extra,
  };
}

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "codeden-acp-gov-"));
  const scriptPath = join(dir, "harness.mjs");
  writeFileSync(scriptPath, HARNESS_SCRIPT);
  harness = { kind: "node-script", path: process.execPath, script: scriptPath };
});

afterEach(async () => {
  await Promise.all(sessions.splice(0).map((s) => s.close()));
  rmSync(dir, { recursive: true, force: true });
});

describe("P0 afScope fail-closed governance", () => {
  it("rejects afScope in AcpSession.start() and assertScopeSupported() before spawning any process for non-scoped providers", async () => {
    expect(() => assertScopeSupported("unregistered-provider", "scoped", SAMPLE_AF_SCOPE)).toThrow(
      /does not support afScope/,
    );
    const marker = join(dir, "spawned.marker");
    const session = new AcpSession(
      baseSessionOptions({
        afScope: SAMPLE_AF_SCOPE,
        env: { HARNESS_SPAWN_MARKER: marker },
      }),
      { executable: harness, spec: baseSpec() },
    );
    sessions.push(session);

    await expect(session.start()).rejects.toMatchObject({
      code: "unsupported",
      kind: "setup",
    });
    expect(existsSync(marker)).toBe(false);
  });

  it("rejects afScope in GeminiAdapter and CursorAdapter without spawning", async () => {
    const marker = join(dir, "adapter-spawned.marker");
    const gemini = new GeminiAdapter({ executable: harness });
    const cursor = new CursorAdapter({ executable: harness });

    expect(gemini).toBeInstanceOf(AcpFlavorAdapter);
    expect(cursor).toBeInstanceOf(AcpFlavorAdapter);

    await expect(
      gemini.openSession(
        baseSessionOptions({
          afScope: SAMPLE_AF_SCOPE,
          env: { HARNESS_SPAWN_MARKER: marker },
        }),
      ),
    ).rejects.toMatchObject({ code: "unsupported", kind: "setup" });

    await expect(
      cursor.openSession(
        baseSessionOptions({
          afScope: SAMPLE_AF_SCOPE,
          env: { HARNESS_SPAWN_MARKER: marker },
        }),
      ),
    ).rejects.toMatchObject({ code: "unsupported", kind: "setup" });

    expect(existsSync(marker)).toBe(false);
  });
});

describe("ACP protocol version set negotiation", () => {
  it("accepts negotiated versions in protocolVersions set and rejects outside versions", async () => {
    const v2 = new AcpSession(baseSessionOptions({ env: { HARNESS_PROTOCOL_VERSION: "2" } }), {
      executable: harness,
      spec: baseSpec({ protocolVersions: [1, 2] }),
    });
    sessions.push(v2);
    await v2.start();
    expect(logged("initialize")[0]?.params.protocolVersion).toBe(2);

    const v1Fallback = new AcpSession(
      baseSessionOptions({ env: { HARNESS_PROTOCOL_VERSION: "1" } }),
      { executable: harness, spec: baseSpec({ protocolVersions: [1, 2] }) },
    );
    sessions.push(v1Fallback);
    await v1Fallback.start();

    const rejected = new AcpSession(
      baseSessionOptions({ env: { HARNESS_PROTOCOL_VERSION: "1" } }),
      { executable: harness, spec: baseSpec({ protocolVersions: [2] }) },
    );
    sessions.push(rejected);
    await expect(rejected.start()).rejects.toThrow(/speaks ACP version 1/);
  });
});

describe("ACP resumeMethod and fail-closed resume", () => {
  it("supports session/resume directly when advertised and falls back to session/load on METHOD_NOT_FOUND", async () => {
    const direct = new AcpSession(
      baseSessionOptions({
        resumeToken: "tok-resume-1",
        env: { HARNESS_CAN_RESUME: "1" },
      }),
      { executable: harness, spec: baseSpec({ resumeMethod: "resume" }) },
    );
    sessions.push(direct);
    await direct.start();
    expect(direct.resumeToken()).toBe("tok-resume-1");
    expect(logged("session/resume")).toHaveLength(1);
    expect(logged("session/load")).toHaveLength(0);

    const fallback = new AcpSession(
      baseSessionOptions({
        resumeToken: "tok-resume-2",
        env: { HARNESS_RESUME_BEHAVIOR: "method_not_found" },
      }),
      { executable: harness, spec: baseSpec({ resumeMethod: "resume" }) },
    );
    sessions.push(fallback);
    await fallback.start();
    expect(fallback.resumeToken()).toBe("tok-resume-2");
    expect(logged("session/resume")).toHaveLength(2);
    expect(logged("session/load")).toHaveLength(1);
    expect(logged("session/new")).toHaveLength(0);
  });

  it("refuses session/load fallback when strictResume is true", async () => {
    const strict = new AcpSession(
      baseSessionOptions({
        resumeToken: "tok-strict",
        env: { HARNESS_RESUME_BEHAVIOR: "method_not_found" },
      }),
      { executable: harness, spec: baseSpec({ resumeMethod: "resume", strictResume: true }) },
    );
    sessions.push(strict);
    await expect(strict.start()).rejects.toMatchObject({ code: "resume_failed" });
    expect(logged("session/load")).toHaveLength(0);
    expect(logged("session/new")).toHaveLength(0);
  });

  it("fails closed on resume failure when afScope is active instead of falling back to session/new", async () => {
    const fakeAf = join(dir, "fake-af.sh");
    writeFileSync(
      fakeAf,
      [
        "#!/bin/sh",
        'while [ "$#" -gt 0 ]; do',
        '  if [ "$1" = "--" ]; then shift; break; fi',
        "  shift",
        "done",
        'exec "$@"',
      ].join("\n"),
      { mode: 0o755 },
    );
    chmodSync(fakeAf, 0o755);
    const scoped = new AcpSession(
      baseSessionOptions({
        afScope: {
          ...SAMPLE_AF_SCOPE,
          statusFile: join(dir, "af-status.json"),
          afPath: fakeAf,
        },
        resumeToken: "tok-scoped-lost",
        env: { HARNESS_LOAD_BEHAVIOR: "fail" },
      }),
      { providerId: "claude", executable: harness, spec: baseSpec() },
    );
    sessions.push(scoped);
    await expect(scoped.start()).rejects.toMatchObject({ code: "resume_failed" });
    expect(logged("session/load")).toHaveLength(1);
    expect(logged("session/new")).toHaveLength(0);
  });
});

describe("ACP strict model echo verification", () => {
  it("fails openSession when setModel RPC fails for an explicit model", async () => {
    const session = new AcpSession(
      baseSessionOptions({
        model: "good-model",
        env: { HARNESS_SET_MODEL: "fail" },
      }),
      { executable: harness, spec: baseSpec() },
    );
    sessions.push(session);
    await expect(session.start()).rejects.toMatchObject({ code: "model_unavailable" });
  });

  it("fails openSession when reported current model differs from requested model (set_model and configOptions)", async () => {
    const viaSetModel = new AcpSession(
      baseSessionOptions({
        model: "good-model",
        env: { HARNESS_SET_MODEL: "mismatch" },
      }),
      { executable: harness, spec: baseSpec() },
    );
    sessions.push(viaSetModel);
    await expect(viaSetModel.start()).rejects.toMatchObject({ code: "model_unavailable" });

    const viaConfig = new AcpSession(
      baseSessionOptions({
        model: "good-model",
        env: { HARNESS_MODEL_MODE: "config", HARNESS_SET_MODEL: "mismatch" },
      }),
      { executable: harness, spec: baseSpec() },
    );
    sessions.push(viaConfig);
    await expect(viaConfig.start()).rejects.toMatchObject({ code: "model_unavailable" });
  });

  it("does not fake currentModelId when echo is absent and rejects unadvertised silent switches", async () => {
    const okEmpty = new AcpSession(
      baseSessionOptions({
        model: "good-model",
        env: { HARNESS_SET_MODEL: "empty" },
      }),
      { executable: harness, spec: baseSpec() },
    );
    sessions.push(okEmpty);
    await expect(okEmpty.start()).resolves.toBeUndefined();

    const started = await startAgent(
      harness,
      {
        onNotification: () => {},
        onRequest: async () => {
          throw new AcpRpcError(METHOD_NOT_FOUND, "unsupported");
        },
        onExit: () => {},
      },
      { args: [], label: "EmptyEchoACP", env: { HARNESS_SET_MODEL: "empty" } },
    );
    try {
      const initialSetup = {
        models: {
          currentModelId: "auto",
          availableModels: [{ modelId: "auto" }, { modelId: "good-model" }],
        },
      };
      const outcome = await setModel(started.rpc, "s1", initialSetup, "good-model", "EmptyEchoACP");
      expect(outcome.reportedModel).toBeUndefined();
      expect(outcome.setup.models?.currentModelId).toBeUndefined();

      await expect(
        setModel(started.rpc, "s1", initialSetup, "unadvertised-model", "EmptyEchoACP"),
      ).rejects.toMatchObject({ code: "model_unavailable" });
    } finally {
      await started.rpc.close();
    }

    const midMismatch = new AcpSession(
      baseSessionOptions({
        env: { HARNESS_SET_MODEL: "mismatch" },
      }),
      { executable: harness, spec: baseSpec() },
    );
    sessions.push(midMismatch);
    await midMismatch.start();
    await midMismatch.configure({ model: "good-model" });
    await expect(midMismatch.send({ text: "hello", attachments: [] })).rejects.toMatchObject({
      code: "model_unavailable",
    });
  });
});

describe("ACP memory safety and env consistency", () => {
  it("rejects oversized incoming JSON-RPC lines and bounds stderrTail to 4 KiB", async () => {
    let exitStderr = "";
    const started = await startAgent(
      harness,
      {
        onNotification: () => {},
        onRequest: async () => {
          throw new AcpRpcError(METHOD_NOT_FOUND, "unsupported");
        },
        onExit: (_code, stderr) => {
          exitStderr = stderr;
        },
      },
      {
        args: [],
        label: "BoundedACP",
        maxLineBytes: 512,
        env: {
          HARNESS_STDERR_BYTES: "16384",
          HARNESS_OVERSIZED_BYTES: "2048",
        },
      },
    );

    await expect(started.rpc.request("test/oversized", {})).rejects.toThrow(
      /exceeded max ACP line length/,
    );
    expect(started.rpc.isClosed).toBe(true);
    expect(Buffer.byteLength(exitStderr, "utf8")).toBeLessThanOrEqual(MAX_ACP_STDERR_BYTES);
    await started.rpc.close();
  });

  it("enforces envAllowKeys and envStripKeys consistently across spawn and auth detection", async () => {
    const sanitized = sanitizeAcpEnv(
      { EXTRA_PASS: "ok", STRIPPED_EXTRA: "no" },
      {
        envAllowKeys: ["GEMINI_API_KEY", "ELECTRON_RUN_AS_NODE"],
        envStripKeys: ["STRIPPED_EXTRA", "LANG"],
      },
      {
        PATH: "/usr/bin",
        LANG: "en_US.UTF-8",
        GEMINI_API_KEY: "gem-secret",
        CURSOR_API_KEY: "cur-secret",
        ELECTRON_RUN_AS_NODE: "1",
      },
    );
    expect(sanitized.GEMINI_API_KEY).toBe("gem-secret");
    expect(sanitized.EXTRA_PASS).toBe("ok");
    expect(sanitized).not.toHaveProperty("CURSOR_API_KEY");
    expect(sanitized).not.toHaveProperty("ELECTRON_RUN_AS_NODE");
    expect(sanitized).not.toHaveProperty("STRIPPED_EXTRA");
    expect(sanitized).not.toHaveProperty("LANG");

    expect(
      parseGeminiAuth({ selectedType: "gemini-api-key", env: { GEMINI_API_KEY: "k" } }).loggedIn,
    ).toBeNull();
    expect(parseGeminiAuth({ env: { GEMINI_API_KEY: "k" } }).loggedIn).toBe(false);
    expect(
      parseGeminiAuth({
        selectedType: "gemini-api-key",
        env: { GEMINI_API_KEY: "k" },
        envAllowKeys: ["GEMINI_API_KEY"],
      }),
    ).toEqual({ loggedIn: true, authMethod: "gemini-api-key", account: null });

    expect(readGeminiAuth({ home: dir, env: { GEMINI_API_KEY: "k" } }).loggedIn).toBe(false);
    expect(
      readGeminiAuth({ home: dir, env: { GEMINI_API_KEY: "k" }, envAllowKeys: ["GEMINI_API_KEY"] })
        .loggedIn,
    ).toBe(true);

    expect(parseCursorStatus("Not logged in", 1, { CURSOR_API_KEY: "k" }).loggedIn).toBe(false);
    expect(
      parseCursorStatus(
        "Not logged in",
        1,
        { CURSOR_API_KEY: "k" },
        { envAllowKeys: ["CURSOR_API_KEY"] },
      ),
    ).toEqual({ loggedIn: true, authMethod: "cursor_key", account: null });

    const envOut = join(dir, "spawned-env.json");
    const savedGemini = process.env.GEMINI_API_KEY;
    const savedCursor = process.env.CURSOR_API_KEY;
    process.env.GEMINI_API_KEY = "host-gemini-key";
    process.env.CURSOR_API_KEY = "host-cursor-key";
    try {
      const started = await startAgent(
        harness,
        {
          onNotification: () => {},
          onRequest: async () => {
            throw new AcpRpcError(METHOD_NOT_FOUND, "unsupported");
          },
          onExit: () => {},
        },
        {
          args: [],
          label: "EnvACP",
          envAllowKeys: ["GEMINI_API_KEY"],
          envStripKeys: ["BLOCK_ME"],
          env: { HARNESS_ENV_OUT: envOut, BLOCK_ME: "nope" },
        },
      );
      await started.rpc.close();
      const childEnv = JSON.parse(readFileSync(envOut, "utf8")) as Record<string, string>;
      expect(childEnv.GEMINI_API_KEY).toBe("host-gemini-key");
      expect(childEnv).not.toHaveProperty("CURSOR_API_KEY");
      expect(childEnv).not.toHaveProperty("BLOCK_ME");

      const cursorScript = join(dir, "fake-cursor-status.mjs");
      const cursorEnvOut = join(dir, "cursor-status-env.json");
      writeFileSync(
        cursorScript,
        `import { writeFileSync } from "node:fs";
         writeFileSync(${JSON.stringify(cursorEnvOut)}, JSON.stringify(process.env));
         console.log("Logged in as dev@example.com");`,
      );
      const cursorAuth = await readCursorLogin(
        { kind: "node-script", path: process.execPath, script: cursorScript },
        5_000,
        { PATH: process.env.PATH, CURSOR_API_KEY: "cur-secret", GITHUB_TOKEN: "gh-secret" },
        { envAllowKeys: ["CURSOR_API_KEY"] },
      );
      expect(cursorAuth.loggedIn).toBe(true);
      const cursorEnv = JSON.parse(readFileSync(cursorEnvOut, "utf8")) as Record<string, string>;
      expect(cursorEnv.CURSOR_API_KEY).toBe("cur-secret");
      expect(cursorEnv).not.toHaveProperty("GITHUB_TOKEN");
    } finally {
      if (savedGemini === undefined) delete process.env.GEMINI_API_KEY;
      else process.env.GEMINI_API_KEY = savedGemini;
      if (savedCursor === undefined) delete process.env.CURSOR_API_KEY;
      else process.env.CURSOR_API_KEY = savedCursor;
    }
  });

  it("delivers final stdout JSON-RPC lines before onExit and bounds close() when child ignores SIGTERM", async () => {
    const notifications: string[] = [];
    let exited = false;
    const flushChild = spawnResolved(
      { kind: "native", path: process.execPath },
      [
        "-e",
        `process.stdout.write(JSON.stringify({ jsonrpc: "2.0", method: "session/update", params: { finalLine: true } }) + "\\n");
         process.exit(0);`,
      ],
      { stdio: ["pipe", "pipe", "pipe"] },
      { ownedProcessGroup: true },
    );
    await new Promise<void>((resolve) => {
      const rpc = new AcpRpc(
        flushChild,
        {
          onNotification: (msg) => notifications.push(msg.method),
          onRequest: async () => null,
          onExit: () => {
            exited = true;
            resolve();
          },
        },
        "FlushACP",
      );
      void rpc;
    });
    expect(exited).toBe(true);
    expect(notifications).toEqual(["session/update"]);

    if (process.platform === "win32") return;
    const readyFile = join(dir, "ignore-term.ready");
    const stubborn = spawnResolved(
      { kind: "native", path: process.execPath },
      [
        "-e",
        `const { writeFileSync } = require("node:fs");
         process.on("SIGTERM", () => {});
         writeFileSync(${JSON.stringify(readyFile)}, "ok");
         setInterval(() => {}, 1000);`,
      ],
      { stdio: ["pipe", "pipe", "pipe"] },
      { ownedProcessGroup: true },
    );
    await new Promise<void>((resolve) => {
      const check = setInterval(() => {
        if (existsSync(readyFile)) {
          clearInterval(check);
          resolve();
        }
      }, 20);
    });
    const rpc = new AcpRpc(
      stubborn,
      {
        onNotification: () => {},
        onRequest: async () => null,
        onExit: () => {},
      },
      "StubbornACP",
      { maxLineBytes: 64 },
    );
    const closePromise = rpc.close();
    stubborn.stdout?.push(`${"x".repeat(128)}\n`);
    await closePromise;
  });
});
