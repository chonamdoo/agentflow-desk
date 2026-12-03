import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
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
import {
  DisallowedActiveToolsError,
  PiRpcRunner,
  PiRpcSession,
  assertAllowedRpcCommand,
  assertExperimentGateEnabled,
  attachStrictLfJsonlReader,
  buildMinimalChildEnv,
  buildPiRpcSpawnArgs,
  serializeJsonLine,
} from "../src/pi-rpc-runner.ts";
import {
  BASH_DISABLED_ERROR,
  createReadOnlyDeskExtension,
  loadReadOnlyDeskExtension,
  type PiExtensionApi,
  type PiRegisteredTool,
  type PiToolCallEvent,
  type PiToolCallGuardResult,
  type PiUserBashEvent,
  type UserBashBlockResult,
} from "../src/readonly-extension.ts";
import { Stage2SandboxBridge } from "../src/stage2-sandbox-bridge.ts";

const TEST_DIR = dirname(fileURLToPath(import.meta.url));
const MOCK_RPC_SCRIPT = join(TEST_DIR, "mock-pi-rpc.mjs");

const MOCK_TOOL_DESCRIPTORS: DeskRoToolDescriptor[] = [
  {
    name: "get_project_brief",
    description: "Fetch unified read-only project brief.",
    inputSchema: {
      type: "object",
      additionalProperties: false,
      required: ["projectId"],
      properties: {
        projectId: { type: "string" },
      },
    },
    outputSchema: {
      type: "object",
      required: ["schema", "projectId", "sources", "derived"],
      properties: {
        schema: { type: "string" },
        projectId: { type: "string" },
        observedAt: { type: "string" },
        sources: { type: "object" },
        derived: {
          type: "object",
          required: ["qaAllRequiredPass", "incompleteCount", "verifiedDoneRuns", "unverifiedRuns"],
          properties: {
            qaAllRequiredPass: { type: "boolean" },
            incompleteCount: { type: "number" },
            verifiedDoneRuns: { type: "number" },
            unverifiedRuns: { type: "number" },
          },
        },
      },
    },
  },
  {
    name: "get_qa_status",
    description: "Fetch scoped latest QA status.",
    inputSchema: {
      type: "object",
      additionalProperties: false,
      required: ["projectId"],
      properties: {
        projectId: { type: "string" },
      },
    },
    outputSchema: {
      type: "object",
      required: ["status", "data"],
      properties: {
        status: { type: "string" },
        observedAt: { type: "string" },
        data: {
          type: "object",
          required: ["qaAllRequiredPass", "platforms"],
          properties: {
            qaAllRequiredPass: { type: "boolean" },
            platforms: {
              type: "array",
              items: {
                type: "object",
                properties: {
                  platform: { type: "string" },
                  state: { type: "string" },
                  verdict: { type: ["string", "null"] },
                  resultSha256: { type: ["string", "null"] },
                },
              },
            },
          },
        },
      },
    },
  },
  {
    name: "list_incomplete_items",
    description: "List open inbox items for a readable project.",
    inputSchema: {
      type: "object",
      additionalProperties: false,
      required: ["projectId"],
      properties: {
        projectId: { type: "string" },
        limit: { type: "integer", minimum: 1, maximum: 20 },
      },
    },
    outputSchema: {
      type: "object",
      required: ["status", "data"],
      properties: {
        status: { type: "string" },
        data: {
          type: "object",
          required: ["items"],
          properties: {
            items: {
              type: "array",
              items: {
                type: "object",
                properties: {
                  id: { type: "string" },
                  title: { type: "string" },
                  status: { type: "string" },
                },
              },
            },
          },
        },
      },
    },
  },
  {
    name: "get_af_runs",
    description: "Fetch AgentFlow run board state and sealed receipt status.",
    inputSchema: {
      type: "object",
      additionalProperties: false,
      required: ["projectId"],
      properties: {
        projectId: { type: "string" },
      },
    },
    outputSchema: {
      type: "object",
      required: ["status", "data"],
      properties: {
        status: { type: "string" },
        error: { type: ["object", "null"] },
        data: {
          type: "object",
          required: ["verifiedDoneRuns", "unverifiedRuns", "runs"],
          properties: {
            verifiedDoneRuns: { type: "number" },
            unverifiedRuns: { type: "number" },
            runs: {
              type: "array",
              items: {
                type: "object",
                properties: {
                  runId: { type: "string" },
                  boardState: { type: "string" },
                  evidence: { type: "string" },
                  isAfRunDone: { type: "boolean" },
                },
              },
            },
          },
        },
      },
    },
  },
];

interface MockAfdeskRoServer {
  url: string;
  token: string;
  callLog: Array<{ toolName: string; args: Record<string, unknown> }>;
  close(): Promise<void>;
}

function buildQaEnvelope() {
  return {
    status: "ok",
    observedAt: "2026-12-03T04:00:00Z",
    error: null,
    evidenceRefs: ["qa_request:qa-req-1", "sha256:android-pass-hash"],
    data: {
      qaAllRequiredPass: false,
      platforms: [
        {
          platform: "android",
          state: "reported",
          verdict: "PASS",
          integrity: "ok",
          resultSha256: "android-pass-hash",
        },
        {
          platform: "ios",
          state: "cancelled",
          verdict: null,
          integrity: "missing",
          resultSha256: null,
        },
      ],
    },
  };
}

function buildWorkEnvelope() {
  return {
    status: "ok",
    observedAt: "2026-12-03T04:00:00Z",
    error: null,
    evidenceRefs: ["inbox_item:inbox-1"],
    data: {
      items: [
        {
          id: "inbox-1",
          kind: "action",
          status: "open",
          priority: "high",
          title: "Verify iOS release build after cancellation",
        },
      ],
    },
  };
}

function buildAfEnvelope(afPartialFailure: boolean) {
  if (afPartialFailure) {
    return {
      status: "error",
      observedAt: "2026-12-03T04:00:00Z",
      error: { code: "af_cli_failed", message: "af status exited with code 1" },
      evidenceRefs: [],
      data: {
        verifiedDoneRuns: 0,
        unverifiedRuns: 0,
        runs: [],
      },
    };
  }
  return {
    status: "ok",
    observedAt: "2026-12-03T04:00:00Z",
    error: null,
    evidenceRefs: ["af_run:run-211"],
    data: {
      verifiedDoneRuns: 0,
      unverifiedRuns: 1,
      runs: [
        {
          runId: "run-211",
          boardState: "READY_TO_MERGE",
          evidence: "board_only_unverified",
          isAfRunDone: false,
        },
      ],
    },
  };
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
            result: { tools: MOCK_TOOL_DESCRIPTORS },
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
          };
          res.statusCode = 200;
          res.setHeader("content-type", "application/json");
          res.end(
            JSON.stringify({
              jsonrpc: "2.0",
              id: rpc.id,
              result: {
                isError: true,
                structuredContent: errorPayload,
                content: [{ type: "text", text: JSON.stringify(errorPayload) }],
              },
            }),
          );
          return;
        }
        const afPartialFailure = projectId === "P1_AF_FAIL";
        let structured: unknown;
        if (toolName === "get_project_brief") {
          const qa = buildQaEnvelope();
          const work = buildWorkEnvelope();
          const afCore = buildAfEnvelope(afPartialFailure);
          structured = {
            schema: "afdesk.project-brief/1",
            projectId,
            observedAt: "2026-12-03T04:00:00Z",
            sources: { qa, work, afCore },
            derived: {
              qaAllRequiredPass: false,
              incompleteCount: work.data.items.length,
              verifiedDoneRuns: afCore.data.verifiedDoneRuns,
              unverifiedRuns: afCore.data.unverifiedRuns,
            },
          };
        } else if (toolName === "get_qa_status") {
          structured = buildQaEnvelope();
        } else if (toolName === "list_incomplete_items") {
          structured = buildWorkEnvelope();
        } else if (toolName === "get_af_runs") {
          structured = buildAfEnvelope(afPartialFailure);
        } else {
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

describe("DeskRoClient security and fixture contract", () => {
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

  it("serves fixed fixture, P2 project_not_readable, and partial af failure cleanly", async () => {
    const mock = await startMockAfdeskRoServer();
    try {
      const client = new DeskRoClient({ url: mock.url, token: mock.token });
      const tools = await client.listTools();
      assert.equal(tools.length, 4);
      for (const tool of tools) {
        assert.ok(tool.inputSchema, `${tool.name} must preserve inputSchema`);
        assert.ok(tool.outputSchema, `${tool.name} must preserve outputSchema`);
      }

      const p1Brief = await client.callTool("get_project_brief", { projectId: "P1" });
      assert.equal(p1Brief.isError, false);
      const briefData = p1Brief.structuredContent as {
        derived: {
          qaAllRequiredPass: boolean;
          incompleteCount: number;
          verifiedDoneRuns: number;
          unverifiedRuns: number;
        };
      };
      assert.equal(briefData.derived.qaAllRequiredPass, false);
      assert.equal(briefData.derived.incompleteCount, 1);
      assert.equal(briefData.derived.verifiedDoneRuns, 0);
      assert.equal(briefData.derived.unverifiedRuns, 1);

      const p2Res = await client.callTool("get_project_brief", { projectId: "P2" });
      assert.equal(p2Res.isError, true);
      assert.equal((p2Res.structuredContent as { code: string }).code, "project_not_readable");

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

describe("ReadOnlyDeskExtension security boundaries", () => {
  it("registers only 4 read-only Desk tools + hardened codemode, blocks user_bash and disallowed tools", async () => {
    const mock = await startMockAfdeskRoServer();
    try {
      const client = new DeskRoClient({ url: mock.url, token: mock.token });
      let codemodeOptionsObserved: { models: boolean; appendEntry: unknown } | null = null;
      const factory = await loadReadOnlyDeskExtension(client, {
        codemodeToolFactory: (input) => {
          codemodeOptionsObserved = { models: input.models, appendEntry: input.appendEntry };
          return {
            name: "codemode",
            description: input.declarations,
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
            tools: [...MOCK_TOOL_DESCRIPTORS, { name: "bash", description: "forbidden" }],
          }),
        /non-allowlisted tool 'bash'/,
      );
    } finally {
      await mock.close();
    }
  });
});

describe("PiRpcRunner isolation, command allowlist, and pre-prompt verification", () => {
  it("requires AFDESK_EXPERIMENT_PI=1 and isolates child env from parent secrets", () => {
    assert.throws(() => assertExperimentGateEnabled({}), /AFDESK_EXPERIMENT_PI=1/);
    assert.throws(
      () => assertExperimentGateEnabled({ AFDESK_EXPERIMENT_PI: "0" }),
      /AFDESK_EXPERIMENT_PI=1/,
    );
    assert.doesNotThrow(() => assertExperimentGateEnabled({ AFDESK_EXPERIMENT_PI: "1" }));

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
    assert.equal("AWS_SECRET_ACCESS_KEY" in env, false);
    assert.equal("ANTHROPIC_API_KEY" in env, false);
    assert.equal("GITHUB_TOKEN" in env, false);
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

  it("aborts immediately and cleans temp dirs when get_state reports disallowed tools", async () => {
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

  it("runs full controlled mock RPC session against mock afdesk_ro with env isolation and stats extraction", async () => {
    const mock = await startMockAfdeskRoServer();
    const captureDir = await mkdtemp(join(tmpdir(), "afdesk-pi-cap-"));
    const captureFile = join(captureDir, "env.json");
    try {
      const runner = new PiRpcRunner();
      const result = await runner.run({
        prompt: "Report current status for P1",
        afdeskRoUrl: mock.url,
        afdeskRoToken: mock.token,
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

describe("Stage2SandboxBridge real QuickJS-WASI execution", () => {
  it("executes parallel Promise.all calls against mock afdesk_ro, renders outputSchema declarations, discards store, and enforces maxSubCalls", async () => {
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

      const run1 = await bridge.execute(
        `
        const [qa, work, af] = await Promise.all([
          tools.get_qa_status({ projectId: "P1" }),
          tools.list_incomplete_items({ projectId: "P1", limit: 10 }),
          tools.get_af_runs({ projectId: "P1" }),
        ]);
        store("ephemeral", "should-not-persist");
        const android = qa.data.platforms.find((p) => p.platform === "android");
        const ios = qa.data.platforms.find((p) => p.platform === "ios");
        return {
          hasModelsGlobal: typeof models !== "undefined",
          androidVerdict: android.verdict,
          iosState: ios.state,
          qaAllRequiredPass: qa.data.qaAllRequiredPass,
          incompleteCount: work.data.items.length,
          verifiedDoneRuns: af.data.verifiedDoneRuns,
          unverifiedRuns: af.data.unverifiedRuns,
        };
        `,
        { toolCallId: "qjs-1" },
      );

      assert.equal(run1.ok, true);
      assert.deepEqual(run1.value, {
        hasModelsGlobal: false,
        androidVerdict: "PASS",
        iosState: "cancelled",
        qaAllRequiredPass: false,
        incompleteCount: 1,
        verifiedDoneRuns: 0,
        unverifiedRuns: 1,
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
            await tools.get_qa_status({ projectId: "P1" });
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
