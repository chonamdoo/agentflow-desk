import { chmodSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path, { join } from "node:path";
import type { Options, Query, SDKUserMessage } from "@anthropic-ai/claude-agent-sdk";
import type { AgentEvent, SessionOptions } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { AsyncQueue } from "../src/async-queue";
import { CLAUDE_MIN_VERSION, detectClaude, parseClaudeAuthStatus } from "../src/claude/detect";
import { buildQueryOptions, claudeEnv } from "../src/claude/options";
import { ClaudeSession } from "../src/claude/session";

const tempDirs: string[] = [];
const sessions: ClaudeSession[] = [];

afterEach(async () => {
  await Promise.all(sessions.splice(0).map((s) => s.close()));
  for (const dir of tempDirs.splice(0)) rmSync(dir, { recursive: true, force: true });
});

async function waitFor(predicate: () => boolean, timeoutMs = 4000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (!predicate()) {
    if (Date.now() > deadline) throw new Error("Timed out waiting for condition");
    await new Promise((r) => setTimeout(r, 10));
  }
}

const baseSessionOpts: SessionOptions = {
  sessionId: "s-claude-resume",
  role: "agent",
  cwd: path.resolve(import.meta.dirname, ".."),
  autonomy: "auto",
  mcpServers: [],
  additionalDirectories: [],
  planMode: false,
};

function makeFakeClaudeCli(scriptBody: string) {
  const dir = mkdtempSync(join(tmpdir(), "codeden-claude-detect-"));
  tempDirs.push(dir);
  const script = join(dir, "fake-claude.mjs");
  writeFileSync(script, scriptBody, "utf8");
  chmodSync(script, 0o755);
  return { kind: "node-script" as const, path: process.execPath, script };
}

describe("T3-P1-2 Claude resume phantom-turn suppression and auth probe diagnostics", () => {
  it("sets CLAUDE_CODE_RESUME_INTERRUPTED_TURN=0 on resumed queries and emits exactly 1 turn after failure", async () => {
    expect(claudeEnv(undefined).CLAUDE_CODE_RESUME_INTERRUPTED_TURN).toBeUndefined();
    expect(
      claudeEnv({ CLAUDE_CODE_RESUME_INTERRUPTED_TURN: "1" }, { resume: true })
        .CLAUDE_CODE_RESUME_INTERRUPTED_TURN,
    ).toBe("0");

    const resumedOpts = buildQueryOptions({
      session: baseSessionOpts,
      executable: { kind: "native", path: "/bin/claude" },
      resume: "claude-prev-failed",
    });
    expect(resumedOpts.env?.CLAUDE_CODE_RESUME_INTERRUPTED_TURN).toBe("0");

    const launches: Array<{ options: Options; stream: AsyncQueue<Record<string, unknown>> }> = [];
    const query = ((params: { prompt: AsyncIterable<SDKUserMessage>; options: Options }) => {
      const stream = new AsyncQueue<Record<string, unknown>>();
      launches.push({ options: params.options, stream });
      return {
        [Symbol.asyncIterator]: () => stream[Symbol.asyncIterator](),
        setPermissionMode: async () => {},
        interrupt: async () => ({ still_queued: [], cancelled: [] }),
        supportedModels: async () => [],
        supportedCommands: async () => [],
        close: () => stream.close(),
      } as unknown as Query;
    }) as unknown as ConstructorParameters<typeof ClaudeSession>[1]["query"];

    const events: AgentEvent[] = [];
    const session = new ClaudeSession(
      { ...baseSessionOpts, resumeToken: "claude-prev-failed" },
      {
        executable: { kind: "native", path: "/bin/claude" } as never,
        query,
        idleEvictTimeoutMs: 0,
      },
    );
    sessions.push(session);
    void (async () => {
      for await (const e of session.events) events.push(e);
    })();

    const launch = launches[0];
    if (!launch) throw new Error("expected launch");
    expect(launch.options.resume).toBe("claude-prev-failed");
    expect(launch.options.env?.CLAUDE_CODE_RESUME_INTERRUPTED_TURN).toBe("0");

    launch.stream.push({ type: "system", subtype: "init", session_id: "claude-prev-failed" });
    launch.stream.push({ type: "result", subtype: "error", is_error: true, result: "stale" });
    await new Promise((r) => setTimeout(r, 30));
    expect(events.filter((e) => e.type === "turn.started")).toHaveLength(0);

    await session.send({ text: "Continue cleanly", attachments: [] });
    launch.stream.push({
      type: "assistant",
      message: { id: "m1", content: [{ type: "text", text: "Done" }] },
    });
    launch.stream.push({ type: "result", subtype: "success", is_error: false });

    await waitFor(() => events.some((e) => e.type === "turn.completed"));
    expect(events.filter((e) => e.type === "turn.started")).toHaveLength(1);
    expect(events.filter((e) => e.type === "turn.completed")).toHaveLength(1);
  });

  it("parses noisy auth JSON output and reports actionable detect_failed diagnostics on transient keychain errors", async () => {
    const noisyStdout =
      'Warning: {"disabled":true} in config\n{"loggedIn":true,"authMethod":"oauth","email":"dev@example.com"}\nUpdate available!\n';
    expect(parseClaudeAuthStatus(noisyStdout)).toEqual({
      loggedIn: true,
      authMethod: "oauth",
      account: "dev@example.com",
      loginExpiresAt: null,
    });

    expect(
      parseClaudeAuthStatus("", '{"loggedIn":true,"authMethod":"claude.ai","email":"a@b.c"}'),
    ).toMatchObject({ loggedIn: true, account: "a@b.c" });

    const keychainCli = makeFakeClaudeCli(`
      const args = process.argv.slice(2);
      if (args[0] === "--version") {
        console.log("${CLAUDE_MIN_VERSION} (Claude Code)");
        process.exit(0);
      }
      if (args[0] === "auth" && args[1] === "status") {
        console.log(JSON.stringify({ loggedIn: false }));
        console.error("(node:123) ExperimentalWarning: SQLite is experimental\\nmacOS Keychain is locked (errSecInteractionNotAllowed) sk-ant-secret123456");
        process.exit(1);
      }
      process.exit(1);
    `);

    const status = await detectClaude({ executable: keychainCli, timeoutMs: 5_000 });
    expect(status.installed).toBe(true);
    expect(status.supported).toBe(true);
    expect(status.loggedIn).toBeNull();
    expect(status.issues).toEqual([
      expect.objectContaining({
        code: "detect_failed",
        message: expect.stringContaining("Keychain is locked"),
      }),
    ]);
    expect(status.issues[0]?.message).not.toContain("sk-ant-secret123456");
    expect(status.issues[0]?.message).toContain("[redacted]");
  });
});
