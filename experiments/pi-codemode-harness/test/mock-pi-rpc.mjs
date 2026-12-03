import { writeFileSync } from "node:fs";
import { StringDecoder } from "node:string_decoder";

const HARDENED_SENTINEL = "[afdesk-ro-hardened:models=false]";
const modeArgIndex = process.argv.indexOf("--mock-mode");
const mockMode = modeArgIndex !== -1 ? process.argv[modeArgIndex + 1] : "ok";
const captureArgIndex = process.argv.indexOf("--capture-env-file");
const captureEnvFile = captureArgIndex !== -1 ? process.argv[captureArgIndex + 1] : null;

if (captureEnvFile) {
  writeFileSync(
    captureEnvFile,
    JSON.stringify({
      argv: process.argv.slice(2),
      envKeys: Object.keys(process.env).sort(),
      env: process.env,
    }),
    "utf8",
  );
}

const decoder = new StringDecoder("utf8");
let buffer = "";

function emit(record) {
  process.stdout.write(`${JSON.stringify(record)}\n`);
}

async function callAfdeskRo(toolName, args) {
  const url = process.env.AFDESK_RO_URL;
  const token = process.env.AFDESK_RO_TOKEN;
  const response = await fetch(url, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      authorization: `Bearer ${token}`,
      "mcp-protocol-version": "2025-11-25",
    },
    body: JSON.stringify({
      jsonrpc: "2.0",
      id: 1,
      method: "tools/call",
      params: { name: toolName, arguments: args },
    }),
  });
  const payload = await response.json();
  return payload.result;
}

async function handleCommand(cmd) {
  if (mockMode === "malformed-stdout") {
    process.stdout.write("NOT VALID JSON LINE\n");
    return;
  }
  if (mockMode === "hang-state" && cmd.type === "get_state") {
    return;
  }

  if (cmd.type === "get_state") {
    const activeTools =
      mockMode === "disallowed-tool"
        ? ["codemode", "get_project_brief", "bash", "write"]
        : mockMode === "unhardened-codemode"
          ? [
              { name: "codemode", label: "Built-in Codemode", description: "models enabled" },
              "get_project_brief",
              "get_qa_status",
              "list_incomplete_items",
              "get_af_runs",
            ]
          : [
              {
                name: "codemode",
                label: `Codemode (Read-Only) ${HARDENED_SENTINEL}`,
                description: `${HARDENED_SENTINEL} sandboxed read-only JS`,
              },
              "get_project_brief",
              "get_qa_status",
              "list_incomplete_items",
              "get_af_runs",
            ];
    emit({
      id: cmd.id,
      type: "response",
      command: "get_state",
      success: true,
      data: {
        isStreaming: false,
        isCompacting: false,
        activeTools,
      },
    });
    return;
  }

  if (cmd.type === "abort") {
    emit({
      id: cmd.id,
      type: "response",
      command: "abort",
      success: true,
    });
    return;
  }

  if (cmd.type === "prompt") {
    emit({
      id: cmd.id,
      type: "response",
      command: "prompt",
      success: true,
      data: { disposition: "started" },
    });

    const [qaRes, workRes, afRes] = await Promise.all([
      callAfdeskRo("get_qa_status", { projectId: "proj-p1" }),
      callAfdeskRo("list_incomplete_items", { projectId: "proj-p1", limit: 10 }),
      callAfdeskRo("get_af_runs", { projectId: "proj-p1" }),
    ]);

    emit({
      type: "tool_execution_end",
      toolName: "codemode",
      toolCallId: "tc-1",
      result: {
        details: {
          calls: [
            { id: "tc-1/1", name: "get_qa_status", status: "ok", durationMs: 4 },
            { id: "tc-1/2", name: "list_incomplete_items", status: "ok", durationMs: 3 },
            { id: "tc-1/3", name: "get_af_runs", status: "ok", durationMs: 5 },
          ],
        },
      },
    });

    const platforms = qaRes.structuredContent.qa.data.latest.platforms;
    const androidState = platforms.find((p) => p.platform === "android").verdict;
    const iosState = platforms.find((p) => p.platform === "ios").state;
    const incompleteCount = workRes.structuredContent.incompleteCount;
    const unverifiedCount = afRes.structuredContent.unverifiedRuns;

    emit({
      type: "message_update",
      assistantMessageEvent: {
        type: "text_delta",
        delta: `Android=${androidState}\u2028iOS=${iosState}\u2029incomplete=${incompleteCount} unverified=${unverifiedCount}`,
      },
    });

    emit({ type: "agent_settled" });
    return;
  }

  if (cmd.type === "get_session_stats") {
    emit({
      id: cmd.id,
      type: "response",
      command: "get_session_stats",
      success: true,
      data: {
        assistantMessages: 2,
        tokens: {
          input: 1200,
          output: 240,
          cacheRead: 400,
          cacheWrite: 0,
        },
      },
    });
    return;
  }

  emit({
    id: cmd.id,
    type: "response",
    command: String(cmd.type),
    success: false,
    error: `unexpected command: ${String(cmd.type)}`,
  });
}

process.stdin.on("data", (chunk) => {
  const text = typeof chunk === "string" ? chunk : decoder.write(chunk);
  let start = 0;
  for (let idx = text.indexOf("\n"); idx !== -1; idx = text.indexOf("\n", start)) {
    const rawLine = buffer + text.slice(start, idx);
    buffer = "";
    start = idx + 1;
    const line = rawLine.endsWith("\r") ? rawLine.slice(0, -1) : rawLine;
    if (line.length > 0) {
      void handleCommand(JSON.parse(line));
    }
  }
  buffer += text.slice(start);
});

process.stdin.on("end", () => {
  process.exit(0);
});
