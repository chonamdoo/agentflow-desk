import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { AgentEvent, ItemOf, RuntimeResponse, SessionOptions } from "@codeden/contracts";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { type ProviderSession, ProviderSessionError } from "../src/adapter";
import {
  detectGrok,
  fallbackGrokModels,
  GROK_ACP_ARGS,
  GROK_AGENT,
  GROK_AUTH_METHOD_API_KEY,
  GROK_AUTH_METHOD_CACHED,
  GROK_KEEP_PLANNING,
  GROK_PROVIDER_ID,
  GrokAdapter,
  grokConfigDir,
  grokExtensions,
  grokModelInfos,
  grokPlanMarkdown,
  grokQuestionAnswer,
  grokToolFacts,
  normalizeGrokQuestions,
  probeGrok,
  readGrokAuth,
  resolveGrokAuthMethod,
  scrubGrokSecrets,
} from "../src/grok";
import { validateEventStream } from "../src/replay/validate";
import type { ResolvedCommand } from "../src/util/exec";
import { clearExecutableCache } from "../src/util/locate";

interface FakeGrokConfig {
  version?: string;
  logFile: string;
  failAcp?: boolean;
  failAcpStderr?: string;
  failAuth?: string;
  authMethods?: Array<{ id: string; name?: string }>;
  agentCapabilities?: Record<string, unknown>;
  models?: Array<{ modelId: string; name?: string; description?: string }>;
  modes?: Array<{ id: string }>;
  steps?: Array<Record<string, unknown>>;
}

interface LoggedEntry {
  kind: string;
  method?: string;
  params?: Record<string, unknown>;
  argv?: string[];
  hasXaiApiKey?: boolean;
  xaiApiKeyValue?: string | null;
}

const isTurnEnd = (event: AgentEvent) =>
  event.type === "turn.completed" ||
  event.type === "turn.failed" ||
  event.type === "turn.interrupted";

type PromptRequestItem = ItemOf<"approval_request"> | ItemOf<"user_question">;

class EventReader {
  readonly all: AgentEvent[] = [];
  private readonly iterator: AsyncIterator<AgentEvent>;
  answer: (item: PromptRequestItem) => RuntimeResponse | undefined = () => ({
    kind: "approval",
    decision: "allow_once",
  });

  constructor(private readonly session: ProviderSession) {
    this.iterator = session.events[Symbol.asyncIterator]();
  }

  async until(match: (event: AgentEvent) => boolean): Promise<AgentEvent> {
    for (;;) {
      const next = await this.iterator.next();
      if (next.done) throw new Error("event stream ended");
      const event = next.value;
      this.all.push(event);
      if (
        event.type === "item.started" &&
        (event.item.kind === "approval_request" || event.item.kind === "user_question")
      ) {
        const response = this.answer(event.item);
        if (response) await this.session.respond(event.item.requestId, response);
      }
      if (match(event)) return event;
    }
  }

  async turn(text: string): Promise<AgentEvent[]> {
    const startIndex = this.all.length;
    await this.session.send({ text, attachments: [] });
    await this.until(isTurnEnd);
    return this.all.slice(startIndex);
  }
}

function createFakeGrok(dir: string, config: FakeGrokConfig): ResolvedCommand {
  const configFile = join(dir, `fake-grok-cfg-${Math.random().toString(36).slice(2)}.json`);
  const scriptFile = join(dir, `fake-grok-${Math.random().toString(36).slice(2)}.mjs`);
  writeFileSync(configFile, JSON.stringify(config));
  const script = `
import { appendFileSync, readFileSync } from "node:fs";
import { createInterface } from "node:readline";

const cfg = JSON.parse(readFileSync(${JSON.stringify(configFile)}, "utf8"));
const args = process.argv.slice(2);
const record = (entry) => appendFileSync(cfg.logFile, JSON.stringify(entry) + "\\n");

if (args[0] === "--version") {
  console.log(cfg.version ?? "1.2.3");
  process.exit(0);
}

record({
  kind: "spawn",
  argv: args,
  hasXaiApiKey: typeof process.env.XAI_API_KEY === "string" && process.env.XAI_API_KEY.length > 0,
  xaiApiKeyValue: process.env.XAI_API_KEY ?? null,
});

if (cfg.failAcp) {
  process.stderr.write((cfg.failAcpStderr ?? "unknown subcommand") + "\\n");
  process.exit(1);
}

const send = (msg) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", ...msg }) + "\\n");
const waiting = new Map();
let nextId = 500;
const sessionId = "grok-sess-1";

function ask(method, params) {
  const id = nextId++;
  return new Promise((resolve) => {
    waiting.set(id, (answer) => {
      record({ kind: "answer", method, params: answer });
      resolve(answer);
    });
    send({ id, method, params: { sessionId, ...params } });
  });
}

async function runPrompt(msg) {
  let stopReason = "end_turn";
  for (const step of cfg.steps ?? []) {
    if (step.update) {
      send({ method: "session/update", params: { sessionId, update: step.update } });
    } else if (step.request) {
      await ask(step.request, step.params ?? {});
    } else if (step.stopReason) {
      stopReason = step.stopReason;
    }
  }
  send({ id: msg.id, result: { stopReason } });
}

createInterface({ input: process.stdin }).on("line", (line) => {
  const msg = JSON.parse(line);
  if (msg.id !== undefined && !msg.method) {
    const resolve = waiting.get(msg.id);
    waiting.delete(msg.id);
    resolve?.(msg.error ? { error: msg.error } : msg.result);
    return;
  }
  record({ kind: "rpc", method: msg.method, params: msg.params ?? {} });
  switch (msg.method) {
    case "initialize":
      send({
        id: msg.id,
        result: {
          protocolVersion: 1,
          agentCapabilities: cfg.agentCapabilities ?? {
            loadSession: true,
            promptCapabilities: { image: true },
            mcpCapabilities: { http: true },
          },
          authMethods: cfg.authMethods ?? [
            { id: "cached_token", name: "Cached Token" },
            { id: "xai.api_key", name: "xAI API Key" },
          ],
          agentInfo: { name: "grok", version: cfg.version ?? "1.2.3" },
        },
      });
      return;
    case "authenticate":
      if (cfg.failAuth) {
        send({ id: msg.id, error: { code: -32001, message: cfg.failAuth } });
        return;
      }
      send({ id: msg.id, result: {} });
      return;
    case "session/new":
      send({
        id: msg.id,
        result: {
          sessionId,
          modes: {
            currentModeId: "default",
            availableModes: cfg.modes ?? [{ id: "default" }, { id: "plan" }],
          },
          models: {
            currentModelId: "grok-4",
            availableModels: cfg.models ?? [
              { modelId: "grok-4", name: "Grok 4" },
              { modelId: "grok-code-fast-1", name: "Grok Code Fast 1" },
            ],
          },
        },
      });
      return;
    case "session/set_mode":
      send({ id: msg.id, result: {} });
      send({
        method: "session/update",
        params: { sessionId, update: { sessionUpdate: "current_mode_update", currentModeId: msg.params.modeId } },
      });
      return;
    case "session/prompt":
      void runPrompt(msg);
      return;
    default:
      if (msg.id !== undefined) send({ id: msg.id, result: {} });
  }
});
`;
  writeFileSync(scriptFile, script);
  return { kind: "node-script", path: process.execPath, script: scriptFile };
}

function readLog(file: string): LoggedEntry[] {
  if (!existsSync(file)) return [];
  return readFileSync(file, "utf8")
    .trim()
    .split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line) as LoggedEntry);
}

function sessionOptions(dir: string, extra: Partial<SessionOptions> = {}): SessionOptions {
  return {
    sessionId: "grok-test-1",
    role: "agent",
    cwd: dir,
    autonomy: "auto",
    mcpServers: [],
    additionalDirectories: [],
    planMode: false,
    ...extra,
  };
}

let tempDir: string;
const openSessions: ProviderSession[] = [];
const originalXaiKey = process.env.XAI_API_KEY;

beforeEach(() => {
  tempDir = mkdtempSync(join(tmpdir(), "codeden-grok-test-"));
  delete process.env.XAI_API_KEY;
});

afterEach(async () => {
  await Promise.all(openSessions.splice(0).map((session) => session.close()));
  clearExecutableCache();
  if (originalXaiKey === undefined) delete process.env.XAI_API_KEY;
  else process.env.XAI_API_KEY = originalXaiKey;
  rmSync(tempDir, { recursive: true, force: true });
});

describe("GrokAdapter launch args, auth, scope governance, and secret scrubbing", () => {
  it("uses --permission-mode default agent stdio and never --always-approve", () => {
    expect(GROK_ACP_ARGS).toEqual(["--permission-mode", "default", "agent", "stdio"]);
    expect(GROK_AGENT.args).toEqual(["--permission-mode", "default", "agent", "stdio"]);
    expect(GROK_AGENT.args).not.toContain("--always-approve");
    expect(GROK_PROVIDER_ID).toBe("grok");
  });

  it("rejects afScope fail-closed with unsupported setup error before spawning", async () => {
    const logFile = join(tempDir, "spawn.log");
    const exe = createFakeGrok(tempDir, { logFile });
    const adapter = new GrokAdapter({ executable: exe });

    await expect(
      adapter.openSession(
        sessionOptions(tempDir, {
          afScope: { run: "run-1", attempt: 0, statusFile: join(tempDir, "status.json") },
        }),
      ),
    ).rejects.toMatchObject({
      name: "ProviderSessionError",
      code: "unsupported",
      kind: "setup",
    });

    expect(existsSync(logFile)).toBe(false);
  });

  it("authenticates with cached_token by default and never leaks ambient XAI_API_KEY", async () => {
    process.env.XAI_API_KEY = "xai-ambient-secret-token-123456";
    const logFile = join(tempDir, "cached.log");
    const exe = createFakeGrok(tempDir, {
      logFile,
      steps: [
        {
          update: {
            sessionUpdate: "agent_message_chunk",
            content: { type: "text", text: "Hello from Grok." },
          },
        },
        { stopReason: "end_turn" },
      ],
    });
    const adapter = new GrokAdapter({ executable: exe });
    expect(adapter.id).toBe("grok");
    expect(adapter.displayName).toBe("Grok");

    const changedModels: string[][] = [];
    const unsubscribe = adapter.onModelsChanged(() => {
      changedModels.push(adapter.models().map((model) => model.id));
    });

    const session = await adapter.openSession(sessionOptions(tempDir));
    openSessions.push(session);
    unsubscribe();

    const reader = new EventReader(session);
    const events = await reader.turn("Hi");

    const log = readLog(logFile);
    const spawnEntry = log.find((entry) => entry.kind === "spawn");
    expect(spawnEntry?.argv).toEqual(["--permission-mode", "default", "agent", "stdio"]);
    expect(spawnEntry?.hasXaiApiKey).toBe(false);

    const authEntry = log.find((entry) => entry.kind === "rpc" && entry.method === "authenticate");
    expect(authEntry?.params).toEqual({ methodId: GROK_AUTH_METHOD_CACHED });

    expect(changedModels.length).toBeGreaterThan(0);
    expect(adapter.models().map((model) => model.id)).toEqual([
      "default",
      "grok-4",
      "grok-code-fast-1",
    ]);
    expect(adapter.capabilities()).toMatchObject({
      resume: true,
      images: true,
      mcp: true,
      userQuestions: true,
      planMode: true,
      approvals: true,
      liveAutonomy: true,
      readOnly: true,
    });
    expect(validateEventStream(reader.all)).toEqual([]);
    expect(events.some((event) => event.type === "turn.completed")).toBe(true);
  });

  it("uses xai.api_key only when XAI_API_KEY is explicitly opt-in provided", async () => {
    const logFile = join(tempDir, "apikey.log");
    const secret = "xai-explicit-optin-998877665544";
    const exe = createFakeGrok(tempDir, { logFile });
    const adapter = new GrokAdapter({ executable: exe });

    const session = await adapter.openSession(
      sessionOptions(tempDir, { env: { XAI_API_KEY: secret } }),
    );
    openSessions.push(session);

    const log = readLog(logFile);
    const spawnEntry = log.find((entry) => entry.kind === "spawn");
    expect(spawnEntry?.hasXaiApiKey).toBe(true);
    expect(spawnEntry?.xaiApiKeyValue).toBe(secret);

    const authEntry = log.find((entry) => entry.kind === "rpc" && entry.method === "authenticate");
    expect(authEntry?.params).toEqual({ methodId: GROK_AUTH_METHOD_API_KEY });
  });

  it("scrubs API keys from session auth errors and probe errors", async () => {
    const secret = "xai-supersecret-leak-1122334455";
    const logFile = join(tempDir, "auth-fail.log");
    const exe = createFakeGrok(tempDir, {
      logFile,
      failAuth: `Unauthorized API key ${secret} (XAI_API_KEY=${secret})`,
    });
    const adapter = new GrokAdapter({ executable: exe, xaiApiKey: secret });

    let caught: unknown;
    try {
      await adapter.openSession(sessionOptions(tempDir));
    } catch (error) {
      caught = error;
    }

    expect(caught).toBeInstanceOf(ProviderSessionError);
    const sessionError = caught as ProviderSessionError;
    expect(sessionError.code).toBe("not_logged_in");
    expect(sessionError.kind).toBe("auth");
    expect(sessionError.message).not.toContain(secret);
    expect(sessionError.message).toContain("[redacted]");

    const probeFailLog = join(tempDir, "probe-fail.log");
    const failingExe = createFakeGrok(tempDir, {
      logFile: probeFailLog,
      failAcp: true,
      failAcpStderr: `fatal: invalid Bearer ${secret} key ${secret}`,
    });
    const probe = await probeGrok(failingExe, { env: { XAI_API_KEY: secret } });
    expect(probe.acp).toBe(false);
    expect(probe.error).toBeDefined();
    expect(probe.error).not.toContain(secret);
    expect(probe.error).toContain("[redacted]");
  });
});

describe("grokExtensions", () => {
  it("handles AskUserQuestion, ExitPlanMode, and rejects unknown extension methods over ACP", async () => {
    const logFile = join(tempDir, "ext.log");
    const exe = createFakeGrok(tempDir, {
      logFile,
      steps: [
        {
          request: "AskUserQuestion",
          params: {
            toolCallId: "q1",
            questions: [
              {
                id: "target",
                header: "Target",
                question: "Which module should we update?",
                options: [
                  { id: "opt-a", label: "Providers" },
                  { id: "opt-b", label: "Server" },
                ],
                multiSelect: false,
              },
            ],
          },
        },
        {
          request: "ExitPlanMode",
          params: {
            toolCallId: "p1",
            title: "Grok Rollout",
            plan: "1. Add adapter\n2. Add tests",
          },
        },
        {
          request: "xai/unknown_method",
          params: { foo: "bar" },
        },
        { stopReason: "end_turn" },
      ],
    });

    const adapter = new GrokAdapter({ executable: exe });
    const session = await adapter.openSession(sessionOptions(tempDir, { planMode: true }));
    openSessions.push(session);

    const reader = new EventReader(session);
    reader.answer = (item) => {
      if (item.kind === "user_question") {
        return { kind: "answer", answers: { target: ["Providers"] } };
      }
      return { kind: "approval", decision: "allow_once" };
    };

    const events = await reader.turn("Plan the change");
    const log = readLog(logFile);

    const questionAnswerEntry = log.find(
      (entry) => entry.kind === "answer" && entry.method === "AskUserQuestion",
    );
    expect(questionAnswerEntry?.params).toMatchObject({
      outcome: { outcome: "answered" },
      answers: { "Which module should we update?": "Providers" },
    });

    const exitPlanAnswer = log.find(
      (entry) => entry.kind === "answer" && entry.method === "ExitPlanMode",
    );
    expect(exitPlanAnswer?.params).toMatchObject({
      outcome: { outcome: "accepted" },
      approved: true,
    });

    const unknownAnswer = log.find(
      (entry) => entry.kind === "answer" && entry.method === "xai/unknown_method",
    );
    expect(unknownAnswer?.params).toMatchObject({
      error: { code: -32601 },
    });

    expect(
      events.some((event) => event.type === "session.updated" && event.planMode === false),
    ).toBe(true);
    expect(
      events.some((event) => event.type === "item.completed" && event.item.kind === "plan"),
    ).toBe(true);
  });

  it("keeps planning when ExitPlanMode is denied and returns user feedback", async () => {
    const logFile = join(tempDir, "ext-deny.log");
    const exe = createFakeGrok(tempDir, {
      logFile,
      steps: [
        {
          request: "xai/ExitPlanMode",
          params: { toolCallId: "p2", plan: "Draft plan" },
        },
        { stopReason: "end_turn" },
      ],
    });
    const adapter = new GrokAdapter({ executable: exe });
    const session = await adapter.openSession(sessionOptions(tempDir, { planMode: true }));
    openSessions.push(session);

    const reader = new EventReader(session);
    reader.answer = () => ({ kind: "approval", decision: "deny", message: "Add rollback step" });

    const events = await reader.turn("Draft a plan");
    const log = readLog(logFile);
    const exitPlanAnswer = log.find(
      (entry) => entry.kind === "answer" && entry.method === "xai/ExitPlanMode",
    );
    expect(exitPlanAnswer?.params).toEqual({
      outcome: { outcome: "rejected", reason: "Add rollback step" },
      approved: false,
      feedback: "Add rollback step",
    });
    expect(
      events.some((event) => event.type === "session.updated" && event.planMode === false),
    ).toBe(false);
  });

  it("returns undefined directly for unknown methods and normalizes tool call facts", () => {
    const dummyHost = {} as Parameters<NonNullable<typeof grokExtensions.request>>[2];
    expect(grokExtensions.request?.("xai/not_real", {}, dummyHost)).toBeUndefined();

    expect(
      grokToolFacts({
        toolCallId: "t1",
        kind: "other",
        _meta: { xai: { mcp: { server_name: "codeden", tool_name: "read_card" } } },
      }),
    ).toEqual({ mcp: { server: "codeden", tool: "read_card" } });

    expect(
      grokToolFacts({
        toolCallId: "t2",
        kind: "other",
        title: "mcp__github__list_issues",
      }),
    ).toEqual({ mcp: { server: "github", tool: "list_issues" } });

    expect(
      grokToolFacts({
        toolCallId: "t3",
        kind: "execute",
        rawInput: { cwd: "packages/providers" },
      }),
    ).toEqual({ cwd: "packages/providers" });

    expect(grokToolFacts({ toolCallId: "t4", kind: "read" })).toBeUndefined();
  });

  it("normalizes questions, handles plan file path traversal guard, and formats denials", () => {
    const questions = normalizeGrokQuestions({
      questions: [
        {
          id: "q1",
          prompt: "Continue?",
          options: ["Yes", { id: "no", label: "No" }],
          allowMultiple: false,
        },
      ],
    });
    expect(questions).toHaveLength(1);
    expect(grokQuestionAnswer(questions, { kind: "cancel" })).toEqual({
      outcome: { outcome: "cancelled" },
    });

    const planFile = join(tempDir, "plan.md");
    writeFileSync(planFile, "# Plan\nShip it.");
    expect(grokPlanMarkdown({ planFile: "plan.md" }, tempDir)).toBe("# Plan\nShip it.");

    const outside = join(tempDir, "..", "outside.md");
    expect(grokPlanMarkdown({ planFile: outside }, tempDir)).toContain("Grok's plan is in");

    if (process.platform !== "win32") {
      const workDir = join(tempDir, "worktree");
      const externalDir = join(tempDir, "external");
      mkdirSync(workDir, { recursive: true });
      mkdirSync(externalDir, { recursive: true });
      const escapedTarget = join(externalDir, "secret.md");
      writeFileSync(escapedTarget, "LEAKED_EXTERNAL_SECRET");
      symlinkSync(escapedTarget, join(workDir, "escaped.md"));
      expect(grokPlanMarkdown({ planFile: "escaped.md" }, workDir)).toContain("Grok's plan is in");
      expect(grokPlanMarkdown({ planFile: "escaped.md" }, workDir)).not.toContain(
        "LEAKED_EXTERNAL_SECRET",
      );

      const envTarget = join(workDir, ".env");
      writeFileSync(envTarget, "API_KEY=leaked");
      symlinkSync(envTarget, join(workDir, "env-link.md"));
      expect(grokPlanMarkdown({ planFile: "env-link.md" }, workDir)).toContain("Grok's plan is in");
      expect(grokPlanMarkdown({ planFile: "env-link.md" }, workDir)).not.toContain(
        "API_KEY=leaked",
      );
    }

    expect(GROK_KEEP_PLANNING).toContain("keep planning");
  });
});

describe("detectGrok, readGrokAuth, models, and secret helpers", () => {
  it("reports honest ProviderStatus across installed, missing, broken, and ACP failure states", async () => {
    const missing = await detectGrok({
      locate: { pathEnv: join(tempDir, "empty-path") },
    });
    expect(missing.providerId).toBe("grok");
    expect(missing.installed).toBe(false);
    expect(missing.supported).toBe(false);
    expect(missing.issues[0]?.code).toBe("not_installed");

    const homeDir = join(tempDir, "home");
    mkdirSync(join(homeDir, ".grok"), { recursive: true });
    writeFileSync(join(homeDir, ".grok", "config.json"), JSON.stringify({ email: "dev@x.ai" }));
    writeFileSync(join(homeDir, ".grok", "auth.json"), JSON.stringify({ token: "never-read" }));

    const logFile = join(tempDir, "detect.log");
    const exe = createFakeGrok(tempDir, { logFile });
    const adapter = new GrokAdapter({ executable: exe });
    const status = await detectGrok({
      executable: exe,
      home: homeDir,
      env: {},
      probe: (resolved) => probeGrok(resolved),
    });

    expect(status.installed).toBe(true);
    expect(status.version).toBe("1.2.3");
    expect(status.supported).toBe(true);
    expect(status.loggedIn).toBe(true);
    expect(status.authMethod).toBe("cached_token");
    expect(status.account).toBeNull();
    expect(status.issues).toEqual([]);
    expect(JSON.stringify(status)).not.toContain("never-read");
    expect(JSON.stringify(status)).not.toContain("dev@x.ai");

    const unreadableHome = join(tempDir, "unreadable-home");
    mkdirSync(join(unreadableHome, ".grok"), { recursive: true });
    const secretConfig = join(unreadableHome, ".grok", "config.json");
    writeFileSync(secretConfig, JSON.stringify({ apiKey: "xai-must-never-read", email: "a@b.c" }));
    if (process.platform !== "win32") chmodSync(secretConfig, 0o000);
    const configOnlyAuth = readGrokAuth({ home: unreadableHome, env: {} });
    expect(configOnlyAuth.loggedIn).toBeNull();
    expect(configOnlyAuth.account).toBeNull();
    expect(JSON.stringify(configOnlyAuth)).not.toContain("xai-must-never-read");
    if (process.platform !== "win32") chmodSync(secretConfig, 0o600);

    expect(grokConfigDir(unreadableHome, { GROK_HOME: "relative/path" })).toBe(
      join(unreadableHome, ".grok"),
    );
    expect(grokConfigDir(unreadableHome, { GROK_HOME: "/tmp/evil\npath" })).toBe(
      join(unreadableHome, ".grok"),
    );
    expect(grokConfigDir(unreadableHome, { XAI_HOME: "/home/me/.ssh/id_rsa" })).toBe(
      join(unreadableHome, ".grok"),
    );
    const customGrokHome = join(tempDir, "custom-grok-home");
    expect(grokConfigDir(unreadableHome, { GROK_HOME: customGrokHome })).toBe(customGrokHome);

    const adapterStatus = await adapter.detect();
    expect(adapterStatus.installed).toBe(true);
    expect(adapterStatus.supported).toBe(true);

    const failingExe = createFakeGrok(tempDir, {
      logFile: join(tempDir, "detect-acp-fail.log"),
      failAcp: true,
      failAcpStderr: "flag --permission-mode not recognized",
    });
    const unsupported = await detectGrok({
      executable: failingExe,
      home: homeDir,
      env: {},
      probe: (resolved) => probeGrok(resolved),
    });
    expect(unsupported.installed).toBe(true);
    expect(unsupported.supported).toBe(false);
    expect(unsupported.issues.some((issue) => issue.code === "version_unsupported")).toBe(true);

    const missingAdapter = new GrokAdapter({
      locate: { pathEnv: join(tempDir, "empty-path") },
    });
    await expect(missingAdapter.openSession(sessionOptions(tempDir))).rejects.toMatchObject({
      name: "ProviderSessionError",
      code: "not_installed",
      kind: "setup",
    });
  });

  it("does not treat ambient XAI_API_KEY as loggedIn without explicit opt-in", () => {
    const emptyHome = join(tempDir, "no-grok-home");
    mkdirSync(emptyHome, { recursive: true });
    const authWithoutOptIn = readGrokAuth({
      home: emptyHome,
      env: { XAI_API_KEY: "xai-ambient-ignored-999999" },
    });
    expect(authWithoutOptIn.loggedIn).toBe(false);
    expect(authWithoutOptIn.authMethod).toBeNull();
    expect(JSON.stringify(authWithoutOptIn)).not.toContain("xai-ambient-ignored-999999");

    const authWithOptIn = readGrokAuth({
      home: emptyHome,
      env: {},
      xaiApiKey: "xai-explicit-optin-999999",
    });
    expect(authWithOptIn).toEqual({
      loggedIn: true,
      authMethod: "xai.api_key",
      account: null,
    });
    expect(JSON.stringify(authWithOptIn)).not.toContain("xai-explicit-optin-999999");

    expect(resolveGrokAuthMethod({})).toBe("cached_token");
    expect(resolveGrokAuthMethod({ xaiApiKey: "xai-1234567890" })).toBe("xai.api_key");
    expect(resolveGrokAuthMethod({ sessionEnv: { XAI_API_KEY: "xai-1234567890" } })).toBe(
      "xai.api_key",
    );
  });

  it("provides fallback models, deduplicates reported models, and scrubs secrets", () => {
    const fallback = fallbackGrokModels();
    expect(fallback[0]?.id).toBe("default");
    expect(fallback[0]?.isDefault).toBe(true);
    expect(fallback.some((model) => model.id === "grok-4")).toBe(true);

    const mapped = grokModelInfos([
      { id: "default", name: "Ignored Default" },
      { id: "grok-4", name: "Grok 4" },
      { id: "grok-4", name: "Duplicate" },
      { id: "grok-code-fast-1" },
    ]);
    expect(mapped.map((model) => model.id)).toEqual(["default", "grok-4", "grok-code-fast-1"]);

    expect(scrubGrokSecrets("key xai-abc123456789 failed", ["custom-secret-val"])).toBe(
      "key [redacted] failed",
    );
    expect(scrubGrokSecrets("value=custom-secret-val", ["custom-secret-val"])).toBe(
      "value=[redacted]",
    );
  });
});
