import { mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import {
  type AfScope,
  type AgentEvent,
  type ItemOf,
  ProviderStatus,
  type SessionOptions,
} from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import {
  AcpFlavorAdapter,
  AGY_ACP_ARGS,
  AGY_ENV_DEFAULTS,
  AGY_INSTALL_COMMAND,
  AGY_LOGIN_COMMAND,
  AGY_PROVIDER_ID,
  AGY_STRIP_ENV_KEYS,
  AgyAdapter,
  agyClientInfo,
  agyExtensions,
  agyModelInfos,
  detectAgy,
  fallbackAgyModels,
  fetchAgyModels,
  knownLocations,
  type ProviderSession,
  ProviderSessionError,
  parseAgyModelsOutput,
  probeAgy,
  type ResolvedCommand,
  readAgyAuth,
} from "../src";
import { commandOf } from "../src/acp/items";

const SAMPLE_TSV = [
  "Fetching available models...",
  "ID\tName",
  "id\tlabel",
  "gemini-4-neon-high\tGemini 4 Neon (High)",
  "gemini-4-neon-xhigh\tGemini 4 Neon (XHigh)",
  "claude-opus-5-5-medium\tClaude Opus 5.5 (Medium)",
  "claude-opus-5-5-medium\tDuplicate Ignored",
  "gpt-oss-120b-medium\tGPT-OSS 120B (Medium)\tOpen-weight reasoning",
  "malformed line without tab",
  "",
].join("\n");

const FAKE_AGY_SCRIPT = `
import { appendFileSync, writeFileSync } from "node:fs";
import { createInterface } from "node:readline";

const args = process.argv.slice(2);
const env = process.env;

if (env.AGY_TEST_SPAWN_MARKER) {
  writeFileSync(env.AGY_TEST_SPAWN_MARKER, args.join(" "));
}

if (args[0] === "--version") {
  console.log(env.FAKE_AGY_VERSION || "1.5.17");
  process.exit(0);
}

if (args[0] === "models") {
  if (env.FAKE_AGY_MODELS_FAIL === "1") {
    console.error("Authentication required. Run agy acp --login");
    process.exit(1);
  }
  process.stdout.write(${JSON.stringify(SAMPLE_TSV)});
  process.exit(0);
}

if (env.AGY_TEST_ENV_OUT) {
  writeFileSync(env.AGY_TEST_ENV_OUT, JSON.stringify(env));
}

const log = (entry) => {
  if (env.AGY_TEST_LOG) appendFileSync(env.AGY_TEST_LOG, JSON.stringify(entry) + "\\n");
};

const send = (msg) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", ...msg }) + "\\n");
let nextReqId = 100;
const pending = new Map();

createInterface({ input: process.stdin }).on("line", (line) => {
  const msg = JSON.parse(line);
  if (msg.id !== undefined && !msg.method && pending.has(msg.id)) {
    const resolve = pending.get(msg.id);
    pending.delete(msg.id);
    resolve(msg);
    return;
  }
  log({ method: msg.method, params: msg.params, args });
  switch (msg.method) {
    case "initialize":
      return send({
        id: msg.id,
        result: {
          protocolVersion: 1,
          agentCapabilities: {
            loadSession: true,
            promptCapabilities: { image: true },
            mcpCapabilities: { http: true },
            sessionCapabilities: { resume: {} },
          },
        },
      });
    case "session/new":
      if (env.FAKE_AGY_AUTH_ERROR === "1") {
        return send({ id: msg.id, error: { code: -32001, message: "Authentication required" } });
      }
      return send({
        id: msg.id,
        result: {
          sessionId: "agy-sess-1",
          modes: {
            currentModeId: "default",
            availableModes: [{ id: "default" }, { id: "plan" }],
          },
          models: {
            currentModelId: "gemini-4-neon-high",
            availableModels: [
              { modelId: "gemini-4-neon-high", name: "Gemini 4 Neon (High)" },
              { modelId: "claude-opus-5-5-high", name: "Claude Opus 5.5 (High)" },
            ],
          },
        },
      });
    case "session/resume":
      return send({
        id: msg.id,
        result: {
          sessionId: msg.params.sessionId,
          modes: {
            currentModeId: "default",
            availableModes: [{ id: "default" }, { id: "plan" }],
          },
        },
      });
    case "session/set_mode":
      return send({ id: msg.id, result: {} });
    case "session/prompt": {
      if (env.FAKE_AGY_ASK_INTERACTION === "1") {
        const reqId = nextReqId++;
        pending.set(reqId, (resp) => {
          const chosen = resp.result?.outcome?.optionId || "none";
          send({
            method: "session/update",
            params: {
              sessionId: msg.params.sessionId,
              update: {
                sessionUpdate: "agent_message_chunk",
                content: { type: "text", text: "Chosen:" + chosen },
              },
            },
          });
          send({ id: msg.id, result: { stopReason: "end_turn" } });
        });
        send({
          id: reqId,
          method: "session/request_permission",
          params: {
            sessionId: msg.params.sessionId,
            toolCall: {
              toolCallId: "interaction_choice_1",
              title: "Confirm deployment target",
              rawInput: { question: "Which target should be used?" },
            },
            options: [
              { optionId: "opt_staging", name: "Staging", kind: "allow_once" },
              { optionId: "opt_prod", name: "Production", kind: "allow_once" },
            ],
          },
        });
        return;
      }
      send({
        method: "session/update",
        params: {
          sessionId: msg.params.sessionId,
          update: {
            sessionUpdate: "agent_message_chunk",
            content: { type: "text", text: "Hello from fake agy" },
          },
        },
      });
      return send({ id: msg.id, result: { stopReason: "end_turn" } });
    }
    default:
      return send({ id: msg.id, error: { code: -32601, message: "Method not found" } });
  }
});
`;

const SAMPLE_AF_SCOPE: AfScope = {
  run: "run-agy",
  attempt: 0,
  statusFile: "/tmp/af-agy-status.json",
  afPath: "/usr/local/bin/af",
};

const tempDirs: string[] = [];
const openSessions: ProviderSession[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(path.join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function createFakeAgyExecutable(): { dir: string; exe: ResolvedCommand } {
  const dir = makeTempDir("codeden-fake-agy-");
  const script = path.join(dir, "fake-agy.mjs");
  writeFileSync(script, FAKE_AGY_SCRIPT, "utf8");
  return {
    dir,
    exe: { kind: "node-script", path: process.execPath, script },
  };
}

function baseSessionOptions(cwd: string, extra: Partial<SessionOptions> = {}): SessionOptions {
  return {
    sessionId: "sess-agy-1",
    role: "agent",
    cwd,
    autonomy: "auto",
    mcpServers: [],
    additionalDirectories: [],
    planMode: false,
    ...extra,
  };
}

afterEach(async () => {
  await Promise.all(openSessions.splice(0).map((s) => s.close()));
  for (const key of [
    "FAKE_AGY_VERSION",
    "FAKE_AGY_MODELS_FAIL",
    "FAKE_AGY_AUTH_ERROR",
    "FAKE_AGY_ASK_INTERACTION",
    "AGY_HOME",
    "AGY_ACP_FORCE_FILE_STORAGE",
    "AGY_ACP_CCPA_PROJECT",
    "AGY_ACP_ENABLE_OAUTH",
    "CHROME_CRASHPAD_PIPE_NAME",
  ]) {
    delete process.env[key];
  }
  for (const dir of tempDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

describe("agy ACP provider", () => {
  it("resolves knownLocations for agy on darwin, linux, and win32", () => {
    const darwin = knownLocations("agy", { platform: "darwin", home: "/Users/dev", env: {} });
    expect(darwin).toContain("/Users/dev/.local/bin/agy");
    expect(darwin).toContain("/Users/dev/.gemini/antigravity-cli/bin/agy");
    expect(darwin).toContain("/opt/homebrew/bin/agy");
    expect(darwin).toContain("/usr/local/bin/agy");

    const linux = knownLocations("agy", { platform: "linux", home: "/home/dev", env: {} });
    expect(linux).toContain("/home/dev/.local/bin/agy");
    expect(linux).toContain("/home/dev/.gemini/antigravity-cli/bin/agy");
    expect(linux).toContain("/usr/local/bin/agy");

    const win = knownLocations("agy", { platform: "win32", home: "C:\\Users\\dev", env: {} });
    expect(win).toContain("C:\\Users\\dev\\.local\\bin\\agy.exe");
    expect(win).toContain("C:\\Users\\dev\\.gemini\\antigravity-cli\\bin\\agy.exe");
  });

  it("selects clientInfo based on agy version (>= 1.5.1 uses agentflow-desk, older/unknown falls back to zed)", () => {
    expect(agyClientInfo("1.5.17")).toMatchObject({
      name: "agentflow-desk",
      title: "AgentFlow Desk",
    });
    expect(agyClientInfo("1.5.1")).toMatchObject({
      name: "agentflow-desk",
      title: "AgentFlow Desk",
    });
    expect(agyClientInfo("1.5.0")).toEqual({ name: "zed", version: "0.0.0" });
    expect(agyClientInfo(null)).toEqual({ name: "zed", version: "0.0.0" });
    expect(agyClientInfo(undefined)).toEqual({ name: "zed", version: "0.0.0" });
  });

  it("parses agy models TSV output and builds catalog entries cleanly", () => {
    const parsed = parseAgyModelsOutput(SAMPLE_TSV);
    expect(parsed).toEqual([
      { id: "gemini-4-neon-high", label: "Gemini 4 Neon (High)", efforts: [] },
      { id: "gemini-4-neon-xhigh", label: "Gemini 4 Neon (XHigh)", efforts: [] },
      { id: "claude-opus-5-5-medium", label: "Claude Opus 5.5 (Medium)", efforts: [] },
      {
        id: "gpt-oss-120b-medium",
        label: "GPT-OSS 120B (Medium)",
        description: "Open-weight reasoning",
        efforts: [],
      },
    ]);
    expect(parseAgyModelsOutput("Fetching available models...\n")).toEqual([]);
    expect(parseAgyModelsOutput("")).toEqual([]);

    const fallback = fallbackAgyModels();
    expect(fallback[0]?.isDefault).toBe(true);
    expect(agyModelInfos(parsed).map((m) => m.id)).toEqual([
      "default",
      "gemini-4-neon-high",
      "gemini-4-neon-xhigh",
      "claude-opus-5-5-medium",
      "gpt-oss-120b-medium",
    ]);
  });

  it("reads only safe local config metadata and never exposes env secrets", () => {
    const dir = makeTempDir("codeden-agy-auth-");
    expect(readAgyAuth({ home: dir, env: {} })).toEqual({
      loggedIn: false,
      authMethod: null,
      account: null,
    });

    const cfgDir = path.join(dir, ".gemini", "antigravity-cli");
    mkdirSync(cfgDir, { recursive: true });
    writeFileSync(path.join(cfgDir, "installation_id"), "install-123", "utf8");
    writeFileSync(
      path.join(cfgDir, "settings.json"),
      JSON.stringify({ authMethod: "oauth", account: "dev@example.com" }),
      "utf8",
    );
    const localAuth = readAgyAuth({ home: dir, env: { AGY_API_KEY: "dummy-secret" } });
    expect(localAuth.loggedIn).toBeNull();
    expect(localAuth.authMethod).toBe("oauth");
    expect(localAuth.account).toBe("dev@example.com");
    expect(JSON.stringify(localAuth)).not.toContain("dummy-secret");
  });

  it("normalizes agy toolCall cwd, CommandLine, and MCP naming conventions", () => {
    expect(
      commandOf({
        rawInput: { CommandLine: "git status --short" },
        title: "run",
      }),
    ).toBe("git status --short");
    expect(
      commandOf({
        rawInput: { command_line: "ls -la" },
      }),
    ).toBe("ls -la");
    expect(
      agyExtensions.toolCall?.({
        toolCallId: "tc-1",
        rawInput: { Cwd: "/tmp/repo" },
      }),
    ).toEqual({ cwd: "/tmp/repo" });
    expect(
      agyExtensions.toolCall?.({
        toolCallId: "tc-2",
        rawInput: { WorkingDirectory: "/tmp/work", ServerName: "linear", ToolName: "list_issues" },
      }),
    ).toEqual({ cwd: "/tmp/work", mcp: { server: "linear", tool: "list_issues" } });
    expect(
      agyExtensions.toolCall?.({
        toolCallId: "tc-3",
        title: "Run mcp_github_create_issue",
      }),
    ).toEqual({ mcp: { server: "github", tool: "create_issue" } });
  });

  it("probes ACP, discovers models, runs turns, enforces env policy, and routes interaction_ prompts to user questions", async () => {
    expect(AGY_PROVIDER_ID).toBe("agy");
    expect(AGY_ACP_ARGS).toEqual(["acp", "--stdio", "--process-per-session"]);
    expect(AGY_LOGIN_COMMAND).toEqual(["agy", "acp", "--login"]);
    expect(AGY_ENV_DEFAULTS).toEqual({ AGY_CLI_DISABLE_AUTO_UPDATE: "true" });
    expect(AGY_STRIP_ENV_KEYS).toContain("AGY_ACP_FORCE_FILE_STORAGE");

    const { dir, exe } = createFakeAgyExecutable();
    const probe = await probeAgy(exe, { version: "1.5.17", timeoutMs: 5_000 });
    expect(probe.acp).toBe(true);

    const fetched = await fetchAgyModels(exe, { timeoutMs: 5_000 });
    expect(fetched.ok).toBe(true);
    expect(parseAgyModelsOutput(fetched.stdout).length).toBe(4);

    const adapter = new AgyAdapter({ executable: exe, probeTimeoutMs: 5_000 });
    expect(adapter).toBeInstanceOf(AcpFlavorAdapter);
    expect(adapter.capabilities()).toMatchObject({
      resume: true,
      interrupt: true,
      approvals: true,
      userQuestions: true,
      images: true,
      planMode: true,
      mcp: true,
      liveAutonomy: true,
      readOnly: true,
      oneShot: true,
    });

    const status = await adapter.detect();
    expect(ProviderStatus.safeParse(status).success).toBe(true);
    expect(status).toMatchObject({
      providerId: "agy",
      installed: true,
      version: "1.5.17",
      supported: true,
      loggedIn: true,
      issues: [],
    });
    expect(adapter.models().map((m) => m.id)).toContain("gemini-4-neon-xhigh");

    const spawnMarker = path.join(dir, "afscope-spawn.txt");
    await expect(
      adapter.openSession(
        baseSessionOptions(dir, {
          afScope: SAMPLE_AF_SCOPE,
          env: { AGY_TEST_SPAWN_MARKER: spawnMarker },
        }),
      ),
    ).rejects.toMatchObject({ code: "unsupported", kind: "setup" });
    expect(readFileSync).toBeDefined();
    expect(() => readFileSync(spawnMarker)).toThrow();

    process.env.AGY_HOME = path.join(dir, "custom-agy-home");
    process.env.AGY_ACP_FORCE_FILE_STORAGE = "1";
    process.env.AGY_ACP_CCPA_PROJECT = "p";
    process.env.AGY_ACP_ENABLE_OAUTH = "1";
    process.env.CHROME_CRASHPAD_PIPE_NAME = "pipe";

    const envOut = path.join(dir, "env.json");
    const logOut = path.join(dir, "rpc.log");
    const session = await adapter.openSession(
      baseSessionOptions(dir, {
        autonomy: "full",
        env: {
          AGY_TEST_ENV_OUT: envOut,
          AGY_TEST_LOG: logOut,
          FAKE_AGY_ASK_INTERACTION: "1",
        },
      }),
    );
    openSessions.push(session);

    const spawnedEnv = JSON.parse(readFileSync(envOut, "utf8")) as Record<string, string>;
    expect(spawnedEnv.AGY_CLI_DISABLE_AUTO_UPDATE).toBe("true");
    expect(spawnedEnv.AGY_HOME).toBe(path.join(dir, "custom-agy-home"));
    expect(spawnedEnv).not.toHaveProperty("AGY_ACP_FORCE_FILE_STORAGE");
    expect(spawnedEnv).not.toHaveProperty("AGY_ACP_CCPA_PROJECT");
    expect(spawnedEnv).not.toHaveProperty("AGY_ACP_ENABLE_OAUTH");
    expect(spawnedEnv).not.toHaveProperty("CHROME_CRASHPAD_PIPE_NAME");

    const rpcEntries = readFileSync(logOut, "utf8")
      .trim()
      .split("\n")
      .map((line) => JSON.parse(line) as { method: string; params: Record<string, unknown> });
    expect(rpcEntries[0]?.method).toBe("initialize");
    expect(rpcEntries[0]?.params.clientInfo).toMatchObject({
      name: "agentflow-desk",
      title: "AgentFlow Desk",
    });

    const events: AgentEvent[] = [];
    const iter = session.events[Symbol.asyncIterator]();
    await session.send({ text: "Deploy?", attachments: [] });
    for (;;) {
      const next = await iter.next();
      if (next.done) break;
      const ev = next.value;
      events.push(ev);
      if (ev.type === "item.started" && ev.item.kind === "user_question") {
        await session.respond(ev.item.requestId, {
          kind: "answer",
          answers: { q1: ["Staging"] },
        });
      }
      if (ev.type === "turn.completed" || ev.type === "turn.failed") break;
    }
    const questions = events.filter(
      (e) => e.type === "item.started" && e.item.kind === "user_question",
    );
    expect(questions).toHaveLength(1);
    const messages = events.flatMap((e) =>
      e.type === "item.completed" && e.item.kind === "assistant_message"
        ? [e.item as ItemOf<"assistant_message">]
        : [],
    );
    expect(messages.map((m) => m.text)).toEqual(["Chosen:opt_staging"]);
  });

  it("maps auth errors on start to not_logged_in and reports missing or broken installs", async () => {
    const missing = await detectAgy({
      locate: { pathEnv: "", knownLocations: [] },
    });
    expect(ProviderStatus.safeParse(missing).success).toBe(true);
    expect(missing.installed).toBe(false);
    expect(missing.supported).toBe(false);
    expect(missing.issues).toEqual([
      {
        code: "not_installed",
        message: "Antigravity (agy) is not installed (no `agy` on PATH).",
        fix: { kind: "install", command: AGY_INSTALL_COMMAND },
      },
    ]);

    const brokenDir = makeTempDir("codeden-agy-broken-");
    symlinkSync(path.join(brokenDir, "missing-target"), path.join(brokenDir, "agy"));
    const broken = await detectAgy({
      locate: { pathEnv: brokenDir, knownLocations: [] },
    });
    expect(broken.installed).toBe(false);
    expect(broken.broken).toHaveLength(1);
    expect(broken.issues[0]?.code).toBe("broken_install");

    const { dir, exe } = createFakeAgyExecutable();
    const adapter = new AgyAdapter({ executable: exe, probeTimeoutMs: 5_000 });
    await expect(
      adapter.openSession(baseSessionOptions(dir, { env: { FAKE_AGY_AUTH_ERROR: "1" } })),
    ).rejects.toMatchObject({
      code: "not_logged_in",
      kind: "auth",
    });
    await expect(
      adapter.openSession(baseSessionOptions(dir, { env: { FAKE_AGY_AUTH_ERROR: "1" } })),
    ).rejects.toBeInstanceOf(ProviderSessionError);
  });
});
