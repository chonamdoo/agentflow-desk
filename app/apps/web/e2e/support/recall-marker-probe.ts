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

export function recallMarkerBin(base: string, log: string, marker: string): string {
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
const drain = () => new Promise(resolve => {
  let input = "";
  const finish = () => { clearTimeout(timer); process.stdin.destroy(); resolve(count(input)); };
  const timer = setTimeout(finish, 500);
  process.stdin.setEncoding("utf8");
  process.stdin.on("data", chunk => { input += chunk; });
  process.stdin.once("end", finish);
  process.stdin.once("error", finish);
});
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
  record("codex", await drain());
  out({ type: "thread.started", thread_id: id });
  out({ type: "item.completed", item: { id: "m1", type: "agent_message", text } });
  out({ type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } });
} else if (argv.includes("--print") || argv.includes("-p")) {
  record("claude", await drain());
  out({ type: "result", subtype: "success", session_id: id, result: text });
} else if (args > 0) record("other", 0);
`,
  );
  const bin = join(base, "recall-marker-probe");
  const command = [process.execPath, script]
    .map((value) => `'${value.replaceAll("'", "'\\''")}'`)
    .join(" ");
  writeFileSync(bin, `#!/bin/sh\nexec ${command} "$@"\n`, { mode: 0o755 });
  return bin;
}
