import { spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { readMarkerCalls, recallMarkerBin } from "../e2e/support/recall-marker-probe";

const MARKER = "SC6PROBEMARKER";
const CLAUDE_ARGV = ["-p", "hello", "--output-format", "stream-json"];
const CLAUDE_STDIO = [...CLAUDE_ARGV, "--input-format", "stream-json"];
const CODEX_ARGV = ["exec", "--json", "hello"];
const USER_FRAME = JSON.stringify({
  type: "user",
  message: { role: "user", content: `${MARKER} keep it short` },
});

let base = "";
let log = "";

beforeEach(() => {
  base = mkdtempSync(join(tmpdir(), "recall-marker-probe-"));
  log = join(base, "calls.jsonl");
});

afterEach(() => rmSync(base, { recursive: true, force: true }));

function start(argv: string[], inputTimeoutMs?: number) {
  const child = spawn(recallMarkerBin(base, log, MARKER, inputTimeoutMs), argv, { stdio: "pipe" });
  let stdout = "";
  child.stdin.on("error", () => undefined);
  child.stderr.resume();
  const answered = new Promise<void>((resolve) => {
    child.stdout.on("data", (chunk) => {
      stdout += String(chunk);
      if (stdout.includes('"type":"result"')) resolve();
    });
  });
  const closed = new Promise<{ code: number | null; stdout: string }>((resolve, reject) => {
    child.once("error", reject);
    child.once("close", (code) => resolve({ code, stdout }));
  });
  return { child, answered, closed };
}

const pause = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

describe("recall marker probe stdin", () => {
  it.each([
    ["claude", CLAUDE_ARGV],
    ["codex", CODEX_ARGV],
  ])("%s counts a marker that arrives after a long delay", async (protocol, argv) => {
    const { child, closed } = start(argv);
    await pause(1_200);
    child.stdin.end(MARKER);
    expect((await closed).code).toBe(0);
    expect(readMarkerCalls(log)).toEqual([{ protocol, args: 0, input: 1 }]);
  });

  it.each([
    ["claude", CLAUDE_ARGV],
    ["codex", CODEX_ARGV],
  ])("%s finishes when the driver gives it no stdin", async (protocol, argv) => {
    const bin = recallMarkerBin(base, log, MARKER);
    const child = spawn(bin, [...argv, MARKER], { stdio: "ignore" });
    const code = await new Promise((resolve, reject) => {
      child.once("error", reject);
      child.once("close", resolve);
    });
    expect(code).toBe(0);
    expect(readMarkerCalls(log)).toEqual([{ protocol, args: 1, input: 0 }]);
  });

  it("answers a framed claude turn before stdin closes and counts later frames", async () => {
    const { child, answered, closed } = start(CLAUDE_STDIO);
    await pause(1_200);
    child.stdin.write(USER_FRAME.slice(0, 20));
    await pause(50);
    child.stdin.write(`${USER_FRAME.slice(20)}\n`);
    await answered;
    expect(readMarkerCalls(log)).toEqual([]);
    child.stdin.end(`${USER_FRAME}\n`);
    expect((await closed).code).toBe(0);
    expect(readMarkerCalls(log)).toEqual([{ protocol: "claude", args: 0, input: 2 }]);
  });

  it.each([
    ["claude", CLAUDE_ARGV],
    ["codex", CODEX_ARGV],
    ["framed claude", CLAUDE_STDIO],
  ])("%s fails instead of reporting zero when stdin never ends", async (_name, argv) => {
    const { closed } = start(argv, 300);
    const { code, stdout } = await closed;
    expect(code).toBe(1);
    expect(stdout).toBe("");
    expect(readMarkerCalls(log)).toEqual([{ protocol: "other", args: 0, input: 0 }]);
  });

  it.each([
    ["no frame", ""],
    ["a cut frame", USER_FRAME.slice(0, 20)],
    ["a frame without its newline", USER_FRAME],
    ["a malformed frame", "{\n"],
    ["a frame that is not a user message", '{"type":"control_response"}\n'],
  ])("framed claude fails when stdin ends with %s", async (_name, input) => {
    const { child, closed } = start(CLAUDE_STDIO);
    child.stdin.end(input);
    const { code, stdout } = await closed;
    expect(code).toBe(1);
    expect(stdout).toBe("");
    expect(readMarkerCalls(log)).toEqual([{ protocol: "other", args: 0, input: 0 }]);
  });

  it("acp fails when stdin ends inside a frame", async () => {
    const { child, closed } = start(["acp"]);
    child.stdin.end('{"jsonrpc":"2.0","id":1,"method":"session/pro');
    expect((await closed).code).toBe(1);
    expect(readMarkerCalls(log)).toEqual([{ protocol: "other", args: 0, input: 0 }]);
  });
});
