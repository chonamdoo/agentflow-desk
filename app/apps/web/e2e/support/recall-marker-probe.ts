import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

export const RECALL_PROVIDERS = ["claude", "codex", "agy"] as const;
export type RecallProvider = (typeof RECALL_PROVIDERS)[number];

export interface MarkerCall {
  protocol: RecallProvider | "other";
  args: number;
  input: number;
}

export function readMarkerCalls(log: string): MarkerCall[] {
  if (!existsSync(log)) return [];
  return readFileSync(log, "utf8")
    .split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line) as MarkerCall);
}

export function recallMarkerBin(
  base: string,
  log: string,
  marker: string,
  inputTimeoutMs = 10_000,
): string {
  const script = join(base, "recall-marker-probe.mjs");
  writeFileSync(
    script,
    `
import { randomUUID } from "node:crypto";
import { appendFileSync } from "node:fs";
import { createInterface } from "node:readline";
const argv = process.argv.slice(2);
const count = value => value.split(${JSON.stringify(marker)}).length - 1;
const args = argv.reduce((sum, value) => sum + count(value), 0);
const record = (protocol, input) =>
  appendFileSync(${JSON.stringify(log)}, JSON.stringify({ protocol, args, input }) + "\\n");
const out = value => console.log(JSON.stringify(value));
const id = randomUUID();
const text = "marker-probe-reply";
const reject = error => {
  record("other", 0);
  console.error("recall marker probe rejected stdin: " + error.message);
  process.stdin.destroy();
  process.exitCode = 1;
};
const parseFrames = lines => lines.map(line => JSON.parse(line));
const readToEnd = onUserFrame => new Promise((resolve, fail) => {
  let input = "";
  let answered = false;
  const settle = error => {
    clearTimeout(timer);
    process.stdin.destroy();
    if (error) fail(error);
    else resolve(count(input));
  };
  const timer = setTimeout(() => settle(new Error("no end of input before the deadline")), ${JSON.stringify(inputTimeoutMs)});
  process.stdin.setEncoding("utf8");
  process.stdin.on("data", chunk => {
    input += chunk;
    if (!onUserFrame || answered || !input.includes("\\n")) return;
    try {
      const [first] = parseFrames([input.slice(0, input.indexOf("\\n"))]);
      if (first?.type !== "user") throw new Error("first frame is not a user message");
      answered = true;
      onUserFrame();
    } catch (error) { settle(error); }
  });
  process.stdin.once("end", () => {
    try {
      if (onUserFrame) {
        if (!answered || !input.endsWith("\\n")) throw new Error("input ended inside a frame");
        parseFrames(input.slice(0, -1).split("\\n"));
      }
      settle();
    } catch (error) { settle(error); }
  });
  process.stdin.once("error", settle);
});
const streamJsonInput = argv.some((value, index) =>
  value === "--input-format=stream-json" || (value === "--input-format" && argv[index + 1] === "stream-json"));
try {
if (argv.includes("acp")) {
  let input = 0;
  for await (const line of createInterface({ input: process.stdin })) {
    input += count(line);
    const { method, id: rid } = JSON.parse(line);
    const reply = result => out({ jsonrpc: "2.0", id: rid, result });
    if (method === "initialize") reply({ protocolVersion: 1 });
    else if (method === "session/new") reply({ sessionId: id, modes: { availableModes: [{ id: "default" }, { id: "plan" }] }, configOptions: [] });
    else if (method === "session/set_mode") reply({ modeId: "plan" });
    else if (method === "session/prompt") {
      record("agy", input);
      input = 0;
      out({ jsonrpc: "2.0", method: "session/update", params: { sessionId: id, update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text } } } });
      reply({ stopReason: "end_turn" });
    } else if (method === "session/close") { reply({}); break; }
    else if (rid !== undefined) reply({});
  }
  if (input > 0) record("other", input);
} else if (argv.includes("exec")) {
  record("codex", await readToEnd());
  out({ type: "thread.started", thread_id: id });
  out({ type: "item.completed", item: { id: "m1", type: "agent_message", text } });
  out({ type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } });
} else if (argv.includes("--print") || argv.includes("-p")) {
  const answer = () => out({ type: "result", subtype: "success", session_id: id, result: text });
  record("claude", await readToEnd(streamJsonInput ? answer : undefined));
  if (!streamJsonInput) answer();
} else if (args > 0) record("other", 0);
} catch (error) { reject(error); }
`,
  );
  const bin = join(base, "recall-marker-probe");
  const command = [process.execPath, script]
    .map((value) => `'${value.replaceAll("'", "'\\''")}'`)
    .join(" ");
  writeFileSync(bin, `#!/bin/sh\nexec ${command} "$@"\n`, { mode: 0o755 });
  return bin;
}
