import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { PassThrough } from "node:stream";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";
import {
  DeskRoClient,
  assertLoopbackHttpUrl,
  type DeskRoToolDescriptor,
} from "../src/desk-ro-client.ts";
import registerReadOnlyDeskExtension from "../src/pi-extension-entry.ts";
import {
  DisallowedActiveToolsError,
  PiRpcRunner,
  PiRpcSession,
  assertAllowedActiveTools,
  assertAllowedRpcCommand,
  assertExperimentGateEnabled,
  attachStrictLfJsonlReader,
  buildMinimalChildEnv,
  buildPiRpcSpawnArgs,
  serializeJsonLine,
} from "../src/pi-rpc-runner.ts";
import {
  BASH_DISABLED_ERROR,
  READONLY_CODEMODE_SENTINEL,
  createReadOnlyDeskExtension,
  loadReadOnlyDeskExtension,
  type PiExtensionApi,
  type PiRegisteredTool,
  type PiToolCallEvent,
  type PiToolCallGuardResult,
  type PiUserBashEvent,
  type UserBashBlockResult,
} from "../src/readonly-extension.ts";
import {
  STAGE2_DEFAULT_MAX_SUB_CALLS,
  STAGE2_DEFAULT_MEMORY_LIMIT_BYTES,
  STAGE2_DEFAULT_TIMEOUT_MS,
  Stage2SandboxBridge,
} from "../src/stage2-sandbox-bridge.ts";

const TEST_DIR = dirname(fileURLToPath(import.meta.url));
const MOCK_RPC_SCRIPT = join(TEST_DIR, "mock-pi-rpc.mjs");
const EXTENSION_ENTRY_PATH = join(TEST_DIR, "../src/pi-extension-entry.ts");
const CONTRACT_SNAPSHOT_PATH = join(TEST_DIR, "../fixtures/afdesk-ro-contract.json");

interface ContractSnapshot {
  schema: string;
  projectId: string;
  observedAt: string;
  tools: DeskRoToolDescriptor[];
  fixtures: {
    get_project_brief: Record<string, unknown>;
    get_qa_status: Record<string, unknown>;
    list_incomplete_items: Record<string, unknown>;
    get_af_runs: Record<string, unknown>;
  };
}

const CONTRACT_SNAPSHOT = JSON.parse(
  readFileSync(CONTRACT_SNAPSHOT_PATH, "utf8"),
) as ContractSnapshot;

interface MockAfdeskRoServer {
  url: string;
  token: string;
  callLog: Array<{ toolName: string; args: Record<string, unknown> }>;
  close(): Promise<void>;
}

function cloneJson<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

function buildContractFixture(toolName: string, projectId: string): Record<string, unknown> | null {
  const afPartialFailure = projectId === "P1_AF_FAIL";
  if (toolName === "get_project_brief") {
    const payload = cloneJson(CONTRACT_SNAPSHOT.fixtures.get_project_brief);
    payload.projectId = projectId;
    if (afPartialFailure) {
      const sources = payload.sources as Record<string, unknown>;
      sources.afCore = {
        status: "error",
        observedAt: CONTRACT_SNAPSHOT.observedAt,
        error: { code: "af_exit_nonzero", message: "af status exited with code 1" },
        evidenceRefs: [],
        data: {},
      };
      const derived = payload.derived as Record<string, unknown>;
      derived.verifiedDoneRuns = 0;
      derived.unverifiedRuns = 0;
      derived.inProgressRuns = 0;
    }
    return payload;
  }
  if (toolName === "get_qa_status") {
    const payload = cloneJson(CONTRACT_SNAPSHOT.fixtures.get_qa_status);
    payload.projectId = projectId;
    return payload;
  }
  if (toolName === "list_incomplete_items") {
    const payload = cloneJson(CONTRACT_SNAPSHOT.fixtures.list_incomplete_items);
    payload.projectId = projectId;
    return payload;
  }
  if (toolName === "get_af_runs") {
    const payload = cloneJson(CONTRACT_SNAPSHOT.fixtures.get_af_runs);
    payload.projectId = projectId;
    if (afPartialFailure) {
      payload.afCore = {
        status: "error",
        observedAt: CONTRACT_SNAPSHOT.observedAt,
        error: { code: "af_exit_nonzero", message: "af status exited with code 1" },
        evidenceRefs: [],
        data: {},
      };
      payload.verifiedDoneRuns = 0;
      payload.unverifiedRuns = 0;
      payload.inProgressRuns = 0;
    }
    return payload;
  }
  return null;
}

async function startMockAfdeskRoServer(options?: {
  oversizedBodyBytes?: number;
}): Promise<MockAfdeskRoServer> {
  const token = "test-loopback-bearer-token-211";
  const callLog: Array<{ toolName: string; args: Record<string, unknown> }> = [];

  const server = createServer((req: IncomingMessage, res: ServerResponse) => {
    const chunks: Buffer[] = [];
    req.on("data", (chunk: Buffer) => chunks.push(chunk));
    req.on("end", () => {
      if (req.headers.authorization !== `Bearer ${token}`) {
        res.statusCode = 401;
        res.setHeader("content-type", "application/json");
        res.end(JSON.stringify({ error: "unauthorized" }));
        return;
      }
      if (options?.oversizedBodyBytes) {
        res.statusCode = 200;
        res.setHeader("content-type", "application/json");
        res.end("x".repeat(options.oversizedBodyBytes));
        return;
      }
      const rpc = JSON.parse(Buffer.concat(chunks).toString("utf8")) as {
        id: number;
        method: string;
        params?: { name?: string; arguments?: Record<string, unknown> };
      };
      if (rpc.method === "tools/list") {
        res.statusCode = 200;
        res.setHeader("content-type", "application/json");
        res.end(
          JSON.stringify({
            jsonrpc: "2.0",
            id: rpc.id,
            result: { tools: CONTRACT_SNAPSHOT.tools },
          }),
        );
        return;
      }
      if (rpc.method === "tools/call") {
        const toolName = rpc.params?.name ?? "";
        const args = rpc.params?.arguments ?? {};
        callLog.push({ toolName, args });
        const projectId = String(args.projectId ?? "");
        if (projectId === "P2") {
          const errorPayload = {
            code: "project_not_readable",
            message: "Project P2 is not readable by this bot",
            projectId: "P2",
          };
          res.statusCode = 200;
          res.setHeader("content-type", "application/json");
          res.end(
            JSON.stringify({
              jsonrpc: "2.0",
              id: rpc.id,
              result: {
                isError: true,
                content: [{ type: "text", text: JSON.stringify(errorPayload) }],
              },
            }),
          );
          return;
        }
        const structured = buildContractFixture(toolName, projectId);
        if (structured === null) {
          res.statusCode = 200;
          res.setHeader("content-type", "application/json");
          res.end(
            JSON.stringify({
              jsonrpc: "2.0",
              id: rpc.id,
              error: { code: -32601, message: `Unknown tool: ${toolName}` },
            }),
          );
          return;
        }
        res.statusCode = 200;
        res.setHeader("content-type", "application/json");
        res.end(
          JSON.stringify({
            jsonrpc: "2.0",
            id: rpc.id,
            result: {
              isError: false,
              structuredContent: structured,
              content: [{ type: "text", text: JSON.stringify(structured) }],
            },
          }),
        );
        return;
      }
      res.statusCode = 404;
      res.end();
    });
  });

  await new Promise<void>((resolve) => {
    server.listen(0, "127.0.0.1", () => resolve());
  });
  const address = server.address();
  if (!address || typeof address === "string") {
    throw new Error("Failed to bind mock loopback server");
  }
  return {
    url: `http://127.0.0.1:${address.port}/mcp`,
    token,
    callLog,
    close: () =>
      new Promise<void>((resolve, reject) => {
        server.close((err) => (err ? reject(err) : resolve()));
      }),
  };
}

describe("LF-only JSONL framing", () => {
  it("preserves U+2028 and U+2029 inside JSON strings across chunk boundaries", () => {
    const stream = new PassThrough();
    const lines: string[] = [];
    const detach = attachStrictLfJsonlReader(stream, (line) => lines.push(line));

    const recordA = { id: "1", text: "line\u2028sep\u2029para" };
    const recordB = { id: "2", text: "second-line" };
    const serialized = `${serializeJsonLine(recordA)}${JSON.stringify(recordB)}\r\n`;
    const bytes = Buffer.from(serialized, "utf8");

    stream.write(bytes.subarray(0, 12));
    stream.write(bytes.subarray(12, 27));
    stream.write(bytes.subarray(27));
    stream.end();
    detach();

    assert.equal(lines.length, 2);
    assert.deepEqual(JSON.parse(lines[0]), recordA);
    assert.deepEqual(JSON.parse(lines[1]), recordB);
  });
});

describe("DeskRoClient security and shared Rust contract fixture", () => {
  it("validates loopback-only URLs and rejects non-loopback or credentialed URLs", () => {
    assert.equal(assertLoopbackHttpUrl("http://127.0.0.1:4010/mcp").hostname, "127.0.0.1");
    assert.equal(assertLoopbackHttpUrl("http://localhost:4010/mcp").hostname, "localhost");
    assert.equal(assertLoopbackHttpUrl("http://[::1]:4010/mcp").hostname, "[::1]");

    assert.throws(() => assertLoopbackHttpUrl("http://example.com/mcp"), /loopback/);
    assert.throws(() => assertLoopbackHttpUrl("http://10.0.0.2:4010/mcp"), /loopback/);
    assert.throws(() => assertLoopbackHttpUrl("https://127.0.0.1:4010/mcp"), /http:/);
    assert.throws(() => assertLoopbackHttpUrl("http://user:pass@127.0.0.1:4010/mcp"), /credentials/);
  });

  it("enforces response size cap before parsing", async () => {
    const mock = await startMockAfdeskRoServer({ oversizedBodyBytes: 4096 });
    try {
      const client = new DeskRoClient({
        url: mock.url,
        token: mock.token,
        maxResponseBytes: 512,
      });
      await assert.rejects(() => client.listTools(), /size cap/);
    } finally {
      await mock.close();
    }
  });

  it("serves shared Rust contract fixture, omits structuredContent on error, and isolates partial af failure", async () => {
    const mock = await startMockAfdeskRoServer();
    try {
      const client = new DeskRoClient({ url: mock.url, token: mock.token });
      const tools = await client.listTools();
      assert.equal(tools.length, 4);
      for (const tool of tools) {
        assert.ok(tool.inputSchema, `${tool.name} must preserve inputSchema`);
        assert.ok(tool.outputSchema, `${tool.name} must preserve outputSchema`);
      }

      const p1Brief = await client.callTool("get_project_brief", { projectId: "proj-p1" });
      assert.equal(p1Brief.isError, false);
      const briefData = p1Brief.structuredContent as {
        schema: string;
        derived: {
          qaAllRequiredPass: boolean;
          incompleteCount: number;
          verifiedDoneRuns: number;
          unverifiedRuns: number;
          inProgressRuns: number;
        };
      };
      assert.equal(briefData.schema, "afdesk.project-brief/1");
      assert.equal(briefData.derived.qaAllRequiredPass, false);
      assert.equal(briefData.derived.incompleteCount, 1);
      assert.equal(briefData.derived.verifiedDoneRuns, 0);
      assert.equal(briefData.derived.unverifiedRuns, 1);
      assert.equal(briefData.derived.inProgressRuns, 0);

      const p2Res = await client.callTool("get_project_brief", { projectId: "P2" });
      assert.equal(p2Res.isError, true);
      assert.equal(p2Res.structuredContent, undefined);
      const parsedErr = JSON.parse(p2Res.content[0].text ?? "{}") as { code: string };
      assert.equal(parsedErr.code, "project_not_readable");

      const partialFail = await client.callTool("get_project_brief", { projectId: "P1_AF_FAIL" });
      assert.equal(partialFail.isError, false);
      const sources = (
        partialFail.structuredContent as {
          sources: { qa: { status: string }; work: { status: string }; afCore: { status: string } };
        }
      ).sources;
      assert.equal(sources.qa.status, "ok");
      assert.equal(sources.work.status, "ok");
      assert.equal(sources.afCore.status, "error");
    } finally {
      await mock.close();
    }
  });
});

describe("ReadOnlyDeskExtension security boundaries and entry module", () => {
  it("registers only 4 read-only Desk tools + hardened codemode with sentinel, blocks user_bash and disallowed tools", async () => {
    const mock = await startMockAfdeskRoServer();
    try {
      const client = new DeskRoClient({ url: mock.url, token: mock.token });
      let codemodeOptionsObserved: { models: boolean; appendEntry: unknown } | null = null;
      const factory = await loadReadOnlyDeskExtension(client, {
        codemodeToolFactory: (input) => {
          codemodeOptionsObserved = { models: input.models, appendEntry: input.appendEntry };
          return {
            name: "codemode",
            label: `Custom Hardened ${READONLY_CODEMODE_SENTINEL}`,
            description: `${READONLY_CODEMODE_SENTINEL}\n${input.declarations}`,
            execute: async () => ({ content: [{ type: "text", text: "ok" }] }),
          };
        },
      });

      const registeredTools: PiRegisteredTool[] = [];
      let userBashHandler: ((event: PiUserBashEvent) => UserBashBlockResult) | null = null;
      let toolCallHandler: ((event: PiToolCallEvent) => PiToolCallGuardResult | undefined) | null = null;
      let appendEntryCalled = false;

      const fakePi: PiExtensionApi = {
        registerTool: (tool) => registeredTools.push(tool),
        on: ((event: string, handler: unknown) => {
          if (event === "user_bash") {
            userBashHandler = handler as (e: PiUserBashEvent) => UserBashBlockResult;
          } else if (event === "tool_call") {
            toolCallHandler = handler as (e: PiToolCallEvent) => PiToolCallGuardResult | undefined;
          }
        }) as PiExtensionApi["on"],
        appendEntry: () => {
          appendEntryCalled = true;
        },
      };

      factory(fakePi);

      assert.deepEqual(
        registeredTools.map((t) => t.name).sort(),
        ["codemode", "get_af_runs", "get_project_brief", "get_qa_status", "list_incomplete_items"],
      );
      assert.deepEqual(codemodeOptionsObserved, { models: false, appendEntry: undefined });
      assert.equal(appendEntryCalled, false);

      assert.ok(userBashHandler);
      const bashResult = (userBashHandler as (e: PiUserBashEvent) => UserBashBlockResult)({
        type: "user_bash",
        command: "whoami",
      });
      assert.deepEqual(bashResult, {
        blocked: true,
        error: BASH_DISABLED_ERROR,
      });

      assert.ok(toolCallHandler);
      const guard = toolCallHandler as (e: PiToolCallEvent) => PiToolCallGuardResult | undefined;
      assert.equal(guard({ type: "tool_call", toolName: "get_qa_status" }), undefined);
      assert.equal(guard({ type: "tool_call", toolName: "codemode" }), undefined);
      for (const forbidden of ["bash", "write", "edit", "approve_request", "exec_workflow"]) {
        const decision = guard({ type: "tool_call", toolName: forbidden });
        assert.equal(decision?.block, true, `${forbidden} must be blocked`);
      }

      assert.throws(
        () =>
          createReadOnlyDeskExtension({
            client,
            tools: [...CONTRACT_SNAPSHOT.tools, { name: "bash", description: "forbidden" }],
          }),
        /non-allowlisted tool 'bash'/,
      );
    } finally {
      await mock.close();
    }
  });

  it("loads hardened extension from pi-extension-entry.ts via env and fails closed when env is missing", async () => {
    const mock = await startMockAfdeskRoServer();
    try {
      const registered: PiRegisteredTool[] = [];
      const fakePi: PiExtensionApi = {
        registerTool: (tool) => registered.push(tool),
        on: (() => undefined) as PiExtensionApi["on"],
      };

      await assert.rejects(
        () => registerReadOnlyDeskExtension(fakePi, {}),
        /AFDESK_RO_URL/,
      );
      await assert.rejects(
        () => registerReadOnlyDeskExtension(fakePi, { AFDESK_RO_URL: mock.url }),
        /AFDESK_RO_TOKEN/,
      );

      await registerReadOnlyDeskExtension(fakePi, {
        AFDESK_RO_URL: mock.url,
        AFDESK_RO_TOKEN: mock.token,
      });
      const codemodeTool = registered.find((t) => t.name === "codemode");
      assert.ok(codemodeTool, "entry module must register hardened codemode tool");
      assert.ok(codemodeTool.label?.includes(READONLY_CODEMODE_SENTINEL));
      assert.ok(codemodeTool.description.includes(READONLY_CODEMODE_SENTINEL));
    } finally {
      await mock.close();
    }
  });
});

describe("PiRpcRunner isolation, command allowlist, sentinel enforcement, and resilience", () => {
  it("requires AFDESK_EXPERIMENT_PI=1, requires extensionPath, and restricts providerApiKeyEnvVar to *_API_KEY", () => {
    assert.throws(() => assertExperimentGateEnabled({}), /AFDESK_EXPERIMENT_PI=1/);
    assert.throws(
      () => assertExperimentGateEnabled({ AFDESK_EXPERIMENT_PI: "0" }),
      /AFDESK_EXPERIMENT_PI=1/,
    );
    assert.doesNotThrow(() => assertExperimentGateEnabled({ AFDESK_EXPERIMENT_PI: "1" }));

    assert.throws(
      () => buildPiRpcSpawnArgs({ agentDir: "/tmp/agent", extensionPath: "   " }),
      /extensionPath is required/,
    );

    assert.throws(
      () =>
        assertAllowedActiveTools({
          codemodeSentinel: READONLY_CODEMODE_SENTINEL,
          activeTools: [{ name: "codemode", label: "Built-in", description: "models enabled" }],
        }),
      /missing hardened sentinel/,
    );
    assert.throws(
      () =>
        assertAllowedActiveTools({
          activeTools: [
            { name: "codemode", label: `Hardened ${READONLY_CODEMODE_SENTINEL}`, description: "" },
            { name: "codemode", label: "Built-in", description: "models enabled" },
          ],
        }),
      /duplicate activeTools entry/,
    );
    assert.throws(
      () =>
        assertAllowedActiveTools({
          activeTools: ["codemode"],
          tools: [
            { name: "codemode", label: `Hardened ${READONLY_CODEMODE_SENTINEL}`, description: "" },
            { name: "codemode", label: "Built-in", description: "models enabled" },
          ],
        }),
      /duplicate tool entries/,
    );
    assert.throws(
      () =>
        assertAllowedActiveTools({
          activeTools: [
            { name: "codemode", label: `Hardened ${READONLY_CODEMODE_SENTINEL}`, description: "" },
          ],
          toolMetadata: {
            codemode: { label: "Built-in", description: "models enabled" },
          },
        }),
      /missing hardened sentinel/,
    );
    assert.throws(
      () =>
        assertAllowedActiveTools({
          activeTools: [
            { name: "codemode", label: `Hardened ${READONLY_CODEMODE_SENTINEL}`, description: "" },
          ],
          tools: [{ name: "codemode", label: "Built-in", description: "models enabled" }],
        }),
      /missing hardened sentinel/,
    );
    assert.deepEqual(
      assertAllowedActiveTools({
        activeTools: [
          { name: "codemode", label: `Hardened ${READONLY_CODEMODE_SENTINEL}`, description: "" },
        ],
        toolMetadata: {
          codemode: { description: `Verified ${READONLY_CODEMODE_SENTINEL}` },
        },
      }),
      ["codemode"],
    );

    assert.throws(
      () =>
        buildMinimalChildEnv({
          tmpDir: "/tmp/isolated",
          afdeskRoUrl: "http://127.0.0.1:4123/mcp",
          afdeskRoToken: "tok-1",
          providerApiKeyEnvVar: "NODE_OPTIONS",
          parentEnv: { NODE_OPTIONS: "--require=/evil.js" },
        }),
      /Invalid providerApiKeyEnvVar/,
    );
    assert.throws(
      () =>
        buildMinimalChildEnv({
          tmpDir: "/tmp/isolated",
          afdeskRoUrl: "http://127.0.0.1:4123/mcp",
          afdeskRoToken: "tok-1",
          providerApiKeyEnvVar: "DYLD_INSERT_LIBRARIES",
          parentEnv: { DYLD_INSERT_LIBRARIES: "/evil.dylib" },
        }),
      /Invalid providerApiKeyEnvVar/,
    );

    const env = buildMinimalChildEnv({
      tmpDir: "/tmp/isolated",
      afdeskRoUrl: "http://127.0.0.1:4123/mcp",
      afdeskRoToken: "tok-1",
      providerApiKeyEnvVar: "OPENAI_API_KEY",
      parentEnv: {
        PATH: "/usr/local/bin:/usr/bin",
        OPENAI_API_KEY: "sk-exp-only",
        AWS_SECRET_ACCESS_KEY: "must-not-leak",
        ANTHROPIC_API_KEY: "must-not-leak",
        GITHUB_TOKEN: "must-not-leak",
      },
    });

    assert.deepEqual(Object.keys(env).sort(), [
      "AFDESK_RO_TOKEN",
      "AFDESK_RO_URL",
      "OPENAI_API_KEY",
      "PATH",
      "TMPDIR",
    ]);
  });

  it("rejects outbound bash and other non-allowlisted RPC commands", async () => {
    assert.throws(() => assertAllowedRpcCommand({ type: "bash" }), /Disallowed outbound RPC command 'bash'/);
    assert.throws(() => assertAllowedRpcCommand({ type: "set_model" }), /Disallowed outbound RPC command/);

    const child = spawn(process.execPath, [MOCK_RPC_SCRIPT], {
      stdio: ["pipe", "pipe", "pipe"],
    });
    const session = new PiRpcSession(child);
    try {
      await assert.rejects(
        () => session.sendCommand({ type: "bash", command: "id" }),
        /Disallowed outbound RPC command 'bash'/,
      );
    } finally {
      await session.close();
    }
  });

  it("aborts immediately on disallowed tools or unhardened built-in codemode and cleans temp dirs", async () => {
    const mock = await startMockAfdeskRoServer();
    const captureDir = await mkdtemp(join(tmpdir(), "afdesk-pi-cap-"));
    const captureFile = join(captureDir, "env.json");
    try {
      const runner = new PiRpcRunner();
      await assert.rejects(
        () =>
          runner.run({
            prompt: "Summarize P1",
            afdeskRoUrl: mock.url,
            afdeskRoToken: mock.token,
            extensionPath: EXTENSION_ENTRY_PATH,
            command: process.execPath,
            commandPrefixArgs: [
              MOCK_RPC_SCRIPT,
              "--mock-mode",
              "disallowed-tool",
              "--capture-env-file",
              captureFile,
            ],
            parentEnv: {
              PATH: process.env.PATH,
              AFDESK_EXPERIMENT_PI: "1",
              LEAKED_PARENT_SECRET: "super-secret",
            },
          }),
        (err: unknown) => {
          assert.ok(err instanceof DisallowedActiveToolsError);
          assert.deepEqual(err.disallowedTools, ["bash", "write"]);
          return true;
        },
      );

      await assert.rejects(
        () =>
          runner.run({
            prompt: "Summarize P1",
            afdeskRoUrl: mock.url,
            afdeskRoToken: mock.token,
            extensionPath: EXTENSION_ENTRY_PATH,
            command: process.execPath,
            commandPrefixArgs: [MOCK_RPC_SCRIPT, "--mock-mode", "unhardened-codemode"],
            parentEnv: {
              PATH: process.env.PATH,
              AFDESK_EXPERIMENT_PI: "1",
            },
          }),
        (err: unknown) => {
          assert.ok(err instanceof DisallowedActiveToolsError);
          assert.ok(err.disallowedTools[0].includes("missing hardened sentinel"));
          return true;
        },
      );

      const captured = JSON.parse(await readFile(captureFile, "utf8")) as {
        argv: string[];
        env: Record<string, string>;
      };
      const agentDirIndex = captured.argv.indexOf("--agent-dir");
      assert.notEqual(agentDirIndex, -1);
      const agentDir = captured.argv[agentDirIndex + 1];
      assert.equal(existsSync(agentDir), false, "ephemeral --agent-dir must be cleaned up on abort");
      assert.equal(existsSync(captured.env.TMPDIR), false, "ephemeral TMPDIR must be cleaned up on abort");
      assert.equal("LEAKED_PARENT_SECRET" in captured.env, false);
    } finally {
      await rm(captureDir, { recursive: true, force: true });
      await mock.close();
    }
  });

  it("enforces deadline timeout on hung get_state and fails closed on malformed stdout JSONL", async () => {
    const mock = await startMockAfdeskRoServer();
    try {
      const runner = new PiRpcRunner();
      await assert.rejects(
        () =>
          runner.run({
            prompt: "Summarize P1",
            afdeskRoUrl: mock.url,
            afdeskRoToken: mock.token,
            extensionPath: EXTENSION_ENTRY_PATH,
            command: process.execPath,
            commandPrefixArgs: [MOCK_RPC_SCRIPT, "--mock-mode", "hang-state"],
            timeoutMs: 250,
            shutdownTimeoutMs: 250,
            parentEnv: {
              PATH: process.env.PATH,
              AFDESK_EXPERIMENT_PI: "1",
            },
          }),
        /timed out/,
      );

      await assert.rejects(
        () =>
          runner.run({
            prompt: "Summarize P1",
            afdeskRoUrl: mock.url,
            afdeskRoToken: mock.token,
            extensionPath: EXTENSION_ENTRY_PATH,
            command: process.execPath,
            commandPrefixArgs: [MOCK_RPC_SCRIPT, "--mock-mode", "malformed-stdout"],
            timeoutMs: 2_000,
            shutdownTimeoutMs: 250,
            parentEnv: {
              PATH: process.env.PATH,
              AFDESK_EXPERIMENT_PI: "1",
            },
          }),
        /Malformed non-JSON stdout line/,
      );
    } finally {
      await mock.close();
    }
  });

  it("runs full controlled mock RPC session against contract-backed afdesk_ro with env isolation and stats extraction", async () => {
    const mock = await startMockAfdeskRoServer();
    const captureDir = await mkdtemp(join(tmpdir(), "afdesk-pi-cap-"));
    const captureFile = join(captureDir, "env.json");
    try {
      const runner = new PiRpcRunner();
      const result = await runner.run({
        prompt: "Report current status for proj-p1",
        afdeskRoUrl: mock.url,
        afdeskRoToken: mock.token,
        extensionPath: EXTENSION_ENTRY_PATH,
        command: process.execPath,
        commandPrefixArgs: [
          MOCK_RPC_SCRIPT,
          "--mock-mode",
          "ok",
          "--capture-env-file",
          captureFile,
        ],
        providerApiKeyEnvVar: "EXPERIMENT_API_KEY",
        parentEnv: {
          PATH: process.env.PATH,
          AFDESK_EXPERIMENT_PI: "1",
          EXPERIMENT_API_KEY: "exp-key-only",
          UNRELATED_SECRET: "must-never-appear",
        },
      });

      assert.equal(result.exitCode, 0);
      assert.equal(result.subtoolCallsReported, 3);
      assert.deepEqual(
        result.reportedNestedCalls.map((c) => `${c.id}:${c.name}`),
        ["tc-1/1:get_qa_status", "tc-1/2:list_incomplete_items", "tc-1/3:get_af_runs"],
      );
      assert.equal(mock.callLog.length, 3);
      assert.ok(result.assistantText.includes("Android=PASS\u2028iOS=cancelled\u2029incomplete=1 unverified=1"));
      assert.equal(result.stats.assistantMessages, 2);
      assert.equal(result.stats.tokens.input, 1200);
      assert.equal(result.stats.tokens.output, 240);
      assert.equal(result.stats.tokens.cacheRead, 400);
      assert.equal(result.stats.tokens.cacheWrite, 0);

      const captured = JSON.parse(await readFile(captureFile, "utf8")) as {
        argv: string[];
        envKeys: string[];
        env: Record<string, string>;
      };
      const expectedFlags = buildPiRpcSpawnArgs({
        agentDir: captured.argv[captured.argv.indexOf("--agent-dir") + 1],
        extensionPath: EXTENSION_ENTRY_PATH,
      });
      for (const flag of expectedFlags) {
        assert.ok(captured.argv.includes(flag), `missing required Pi RPC arg: ${flag}`);
      }
      assert.equal("UNRELATED_SECRET" in captured.env, false);
      assert.equal(captured.env.EXPERIMENT_API_KEY, "exp-key-only");
      assert.equal(existsSync(captured.argv[captured.argv.indexOf("--agent-dir") + 1]), false);
      assert.equal(existsSync(captured.env.TMPDIR), false);
    } finally {
      await rm(captureDir, { recursive: true, force: true });
      await mock.close();
    }
  });
});

describe("Stage2SandboxBridge real QuickJS-WASI execution and security ceilings", () => {
  it("clamps constructor limits to hard security ceilings and enforces real QuickJS memory and timeout limits", async () => {
    const mock = await startMockAfdeskRoServer();
    try {
      const client = new DeskRoClient({ url: mock.url, token: mock.token });
      const clamped = new Stage2SandboxBridge({
        client,
        memoryLimitBytes: 512 * 1024 * 1024,
        timeoutMs: 120_000,
        maxSubCalls: 99,
      });
      assert.equal(clamped.effectiveMemoryLimitBytes, STAGE2_DEFAULT_MEMORY_LIMIT_BYTES);
      assert.equal(clamped.effectiveTimeoutMs, STAGE2_DEFAULT_TIMEOUT_MS);
      assert.equal(clamped.effectiveMaxSubCalls, STAGE2_DEFAULT_MAX_SUB_CALLS);

      const tightMemory = new Stage2SandboxBridge({
        client,
        memoryLimitBytes: 4 * 1024 * 1024,
        timeoutMs: 3_000,
      });
      const memOutcome = await tightMemory.execute(
        `
        const chunks = [];
        for (let i = 0; i < 1000; i += 1) {
          chunks.push("x".repeat(65536));
        }
        return chunks.length;
        `,
        { toolCallId: "qjs-mem" },
      );
      assert.equal(memOutcome.ok, false);

      const tightTimeout = new Stage2SandboxBridge({
        client,
        timeoutMs: 150,
      });
      const started = Date.now();
      const timeoutOutcome = await tightTimeout.execute(`while (true) {}`, {
        toolCallId: "qjs-timeout",
      });
      const elapsed = Date.now() - started;
      assert.equal(timeoutOutcome.ok, false);
      assert.ok(elapsed < 5_000, `timeout enforcement took too long: ${elapsed}ms`);
    } finally {
      await mock.close();
    }
  });

  it("executes parallel Promise.all calls against real Rust contract shapes, discards store, and enforces maxSubCalls", async () => {
    const mock = await startMockAfdeskRoServer();
    try {
      const client = new DeskRoClient({ url: mock.url, token: mock.token });
      const bridge = new Stage2SandboxBridge({ client });
      const descriptors = await bridge.loadToolDescriptors();
      const declarations = bridge.renderToolDeclarations(descriptors);

      assert.ok(declarations.includes("get_qa_status"));
      assert.ok(declarations.includes("qaAllRequiredPass"));
      assert.ok(declarations.includes("list_incomplete_items"));
      assert.ok(declarations.includes("get_af_runs"));
      assert.ok(declarations.includes("inProgressRuns"));

      const run1 = await bridge.execute(
        `
        const [qaRes, workRes, afRes] = await Promise.all([
          tools.get_qa_status({ projectId: "proj-p1" }),
          tools.list_incomplete_items({ projectId: "proj-p1", limit: 10 }),
          tools.get_af_runs({ projectId: "proj-p1" }),
        ]);
        store("ephemeral", "should-not-persist");
        const platforms = qaRes.qa.data.latest.platforms;
        const android = platforms.find((p) => p.platform === "android");
        const ios = platforms.find((p) => p.platform === "ios");
        return {
          hasModelsGlobal: typeof models !== "undefined",
          androidVerdict: android.verdict,
          androidSha: android.evidence.resultSha256,
          iosState: ios.state,
          qaAllRequiredPass: qaRes.qaAllRequiredPass,
          incompleteCount: workRes.incompleteCount,
          verifiedDoneRuns: afRes.verifiedDoneRuns,
          unverifiedRuns: afRes.unverifiedRuns,
          inProgressRuns: afRes.inProgressRuns,
          firstRunEvidence: afRes.afCore.data.runs[0].evidence,
        };
        `,
        { toolCallId: "qjs-1" },
      );

      assert.equal(run1.ok, true);
      assert.deepEqual(run1.value, {
        hasModelsGlobal: false,
        androidVerdict: "PASS",
        androidSha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        iosState: "cancelled",
        qaAllRequiredPass: false,
        incompleteCount: 1,
        verifiedDoneRuns: 0,
        unverifiedRuns: 1,
        inProgressRuns: 0,
        firstRunEvidence: "board_only_unverified",
      });
      assert.equal(run1.subtoolCallsReported, 3);
      assert.deepEqual(
        run1.calls.map((c) => c.id),
        ["qjs-1/1", "qjs-1/2", "qjs-1/3"],
      );
      assert.equal(mock.callLog.length, 3);

      const run2 = await bridge.execute(`return { persisted: load("ephemeral") ?? null };`, {
        toolCallId: "qjs-2",
      });
      assert.equal(run2.ok, true);
      assert.deepEqual(run2.value, { persisted: null });

      const runP2 = await bridge.execute(
        `
        const [p2, afFail] = await Promise.allSettled([
          tools.get_project_brief({ projectId: "P2" }),
          tools.get_project_brief({ projectId: "P1_AF_FAIL" }),
        ]);
        return {
          p2Status: p2.status,
          p2Reason: p2.status === "rejected" ? String(p2.reason.message) : null,
          afFailStatus: afFail.status,
          afCoreStatus: afFail.status === "fulfilled" ? afFail.value.sources.afCore.status : null,
          qaPreserved: afFail.status === "fulfilled" ? afFail.value.sources.qa.status : null,
        };
        `,
        { toolCallId: "qjs-3" },
      );
      assert.equal(runP2.ok, true);
      const p2Outcome = runP2.value as {
        p2Status: string;
        p2Reason: string;
        afFailStatus: string;
        afCoreStatus: string;
        qaPreserved: string;
      };
      assert.equal(p2Outcome.p2Status, "rejected");
      assert.ok(p2Outcome.p2Reason.includes("project_not_readable"));
      assert.equal(p2Outcome.afFailStatus, "fulfilled");
      assert.equal(p2Outcome.afCoreStatus, "error");
      assert.equal(p2Outcome.qaPreserved, "ok");

      const callsBeforeCap = mock.callLog.length;
      const runCap = await bridge.execute(
        `
        const settled = [];
        for (let i = 0; i < 7; i += 1) {
          try {
            await tools.get_qa_status({ projectId: "proj-p1" });
            settled.push("ok");
          } catch (err) {
            settled.push(String(err.message));
          }
        }
        return settled;
        `,
        { toolCallId: "qjs-cap" },
      );
      assert.equal(runCap.ok, true);
      const capResults = runCap.value as string[];
      assert.equal(capResults.slice(0, 6).every((entry) => entry === "ok"), true);
      assert.ok(capResults[6].includes("subtool_call_limit_exceeded"));
      assert.equal(mock.callLog.length - callsBeforeCap, 6);
    } finally {
      await mock.close();
    }
  });
});
