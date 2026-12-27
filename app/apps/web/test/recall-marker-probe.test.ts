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
    const { child, closed } = start(argv, 500);
    await pause(150);
    child.stdin.end(MARKER);
    expect((await closed).code).toBe(0);
    expect(readMarkerCalls(log)).toEqual([{ protocol, args: 0, input: 1 }]);
  });

  it.each([
    ["claude", CLAUDE_ARGV],
    ["codex", CODEX_ARGV],
    ["framed claude", CLAUDE_STDIO],
  ])("%s fails instead of reporting zero when stdin never ends", async (_name, argv) => {
    const { closed } = start(argv, 100);
    const { code, stdout } = await closed;
    expect(code).toBe(1);
    expect(stdout).toBe("");
    expect(readMarkerCalls(log)).toEqual([{ protocol: "other", args: 0, input: 0 }]);
  });
});
