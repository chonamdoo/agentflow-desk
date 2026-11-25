import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import type { Options, Query } from "@anthropic-ai/claude-agent-sdk";
import type { SessionOptions } from "@codeden/contracts";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ProviderSession } from "../src/adapter";
import { ClaudeAdapter } from "../src/claude/adapter";
import type { ClaudeSdkModule } from "../src/claude/sdk";
import { CodexAdapter } from "../src/codex/adapter";
import { GeminiAdapter } from "../src/gemini/adapter";
import { OpenCodeAdapter } from "../src/opencode/adapter";
import { OpenCodeServer } from "../src/opencode/server";
import * as locations from "../src/util/known-locations";
import { clearExecutableCache } from "../src/util/locate";
import { shellQuote } from "../src/util/scope";
import { withSession } from "../src/util/session-context";

const win = process.platform === "win32";
const CLAUDE_OLD = "2.0.8 (Claude Code)";
const CLAUDE_CURRENT = "2.1.327 (Claude Code)";
const sessions: ProviderSession[] = [];
let dir: string;
let oldBin: string;
let newBin: string;
let launchLog: string;

beforeEach(() => {
  dir = mkdtempSync(path.join(tmpdir(), "cd-ensure-located-"));
  oldBin = path.join(dir, "old-bin");
  newBin = path.join(dir, "new-bin");
  launchLog = path.join(dir, "launches.log");
  const cliPath = [oldBin, newBin].join(path.delimiter);
  vi.stubEnv("PATH", cliPath);
  vi.stubEnv("Path", cliPath);
  vi.stubEnv("PATHEXT", ".EXE;.CMD;.BAT");
  vi.stubEnv("HOME", dir);
  vi.stubEnv("USERPROFILE", dir);
  vi.stubEnv("CODEX_HOME", path.join(dir, "codex-home"));
  vi.stubEnv("CLAUDE_CONFIG_DIR", path.join(dir, "claude-home"));
  vi.spyOn(locations, "knownLocations").mockReturnValue([]);
  clearExecutableCache();
});

afterEach(async () => {
  try {
    await Promise.all(sessions.splice(0).map((session) => session.close()));
  } finally {
    clearExecutableCache();
    vi.restoreAllMocks();
    vi.unstubAllEnvs();
    rmSync(dir, { recursive: true, force: true });
  }
});

function installCli(
  folder: string,
  name: string,
  label: string,
  version: string | null,
  fixture?: string,
): string {
  mkdirSync(folder, { recursive: true });
  const entry = path.join(folder, `${name}.mjs`);
  const script = fixture
    ? `await import(${JSON.stringify(pathToFileURL(path.join(import.meta.dirname, "fixtures", fixture)).href)});`
    : "";
  writeFileSync(
    entry,
    `import { appendFileSync } from "node:fs";
const action = process.argv[2] === "--version" ? "version" : "start";
appendFileSync(${JSON.stringify(launchLog)}, ${JSON.stringify(`${label} `)} + action + "\\n");
if (action === "version") {
  const version = ${JSON.stringify(version)};
  if (version === null) process.exit(1);
  console.log(version);
} else {
  ${script}
}
`,
  );
  if (win) {
    writeFileSync(path.join(folder, `${name}.cmd`), `@echo off\r\nnode "%~dp0${name}.mjs" %*\r\n`);
    return entry;
  }
  const command = path.join(folder, name);
  writeFileSync(
    command,
    `#!/bin/sh\nexec ${shellQuote(process.execPath)} ${shellQuote(entry)} "$@"\n`,
    {
      mode: 0o755,
    },
  );
  return command;
}

function launched(): string[] {
  return readFileSync(launchLog, "utf8").trim().split("\n");
}

function sessionOptions(): SessionOptions {
  return {
    sessionId: "s1",
    role: "agent",
    cwd: dir,
    codedenHome: dir,
    autonomy: "auto",
    mcpServers: [],
    additionalDirectories: [],
    planMode: false,
  };
}

function afOptions(stateRoot = dir, sessionId = "s1"): SessionOptions {
  return {
    ...sessionOptions(),
    sessionId,
    env: { AGENT_FLOW_STATE_ROOT: stateRoot },
    afScope: {
      run: sessionId,
      attempt: 1,
      statusFile: path.join(dir, sessionId),
      afPath: process.execPath,
    },
  };
}

function writeLock(provider: "claude" | "codex", executable: string, digest?: string): void {
  writeFileSync(
    path.join(dir, "tools.lock.json"),
    JSON.stringify({
      schema: 1,
      af: { path: process.execPath },
      providers: {
        [provider]: {
          path: executable,
          sha256: digest ?? createHash("sha256").update(readFileSync(executable)).digest("hex"),
        },
      },
    }),
  );
}

function stubSdk() {
  const launches: Options[] = [];
  const query = ((params: { options: Options }) => {
    launches.push(params.options);
    const done = Promise.withResolvers<void>();
    params.options.abortController?.signal.addEventListener("abort", () => done.resolve());
    return {
      [Symbol.asyncIterator]: () => ({
        next: async () => {
          await done.promise;
          return { done: true, value: undefined };
        },
      }),
      supportedModels: async () => [],
      supportedCommands: async () => [],
      close: () => done.resolve(),
    } as unknown as Query;
  }) as unknown as ClaudeSdkModule["query"];
  const forkSession: ClaudeSdkModule["forkSession"] = async () => {
    throw new Error("unexpected fork");
  };
  const getSessionMessages: ClaudeSdkModule["getSessionMessages"] = async () => [];
  return { launches, load: async () => ({ query, forkSession, getSessionMessages }) };
}

describe("cold CLI discovery", () => {
  it("validates an install that appears after an empty lookup", async () => {
    const sdk = stubSdk();
    const adapter = new ClaudeAdapter({ loadSdk: sdk.load });
    await adapter.refreshModels();
    expect(existsSync(launchLog)).toBe(false);
    expect(sdk.launches).toEqual([]);

    const current = installCli(newBin, "claude", "current", CLAUDE_CURRENT);
    sessions.push(await adapter.openSession(sessionOptions()));
    await vi.waitFor(() => expect(sdk.launches).toHaveLength(1));
    expect(sdk.launches[0]?.pathToClaudeCodeExecutable).toBe(current);
    expect(launched()).toEqual(["current version"]);
  });

  it("checks a newly installed earlier Codex copy before launching a session", async () => {
    const fixture = path.join("fake-codex", "app-server.mjs");
    installCli(newBin, "codex", "current", "codex-cli 0.167.0", fixture);
    const adapter = new CodexAdapter();
    await adapter.refreshModels();
    expect(launched()).toEqual(["current version", "current start"]);

    installCli(oldBin, "codex", "old", "codex-cli 0.42.0", fixture);
    sessions.push(await adapter.openSession(sessionOptions()));
    expect(launched().slice(2)).toEqual(["old version", "current start"]);
  });

  it("uses a supported Claude copy for the first session and the first model list", async () => {
    installCli(oldBin, "claude", "old", CLAUDE_OLD);
    const current = installCli(newBin, "claude", "current", CLAUDE_CURRENT);
    const sdk = stubSdk();
    sessions.push(await new ClaudeAdapter({ loadSdk: sdk.load }).openSession(sessionOptions()));
    await vi.waitFor(() => expect(sdk.launches).toHaveLength(1));
    expect(sdk.launches[0]?.pathToClaudeCodeExecutable).toBe(current);

    clearExecutableCache();
    const listing = stubSdk();
    await new ClaudeAdapter({ loadSdk: listing.load }).refreshModels();
    expect(listing.launches.map((options) => options.pathToClaudeCodeExecutable)).toEqual([
      current,
    ]);
    expect(launched()).toEqual([
      "old version",
      "current version",
      "old version",
      "current version",
    ]);
  });

  it("uses a supported Codex copy from a cold session and model list", async () => {
    const fixture = path.join("fake-codex", "app-server.mjs");
    installCli(oldBin, "codex", "old", "codex-cli 0.42.0", fixture);
    installCli(newBin, "codex", "current", "codex-cli 0.167.0", fixture);
    sessions.push(await new CodexAdapter().openSession(sessionOptions()));
    expect(launched()).toEqual(["old version", "current version", "current start"]);

    clearExecutableCache();
    const listing = new CodexAdapter();
    await listing.refreshModels();
    expect(launched().slice(3)).toEqual(["old version", "current version", "current start"]);
    expect(listing.models().map((model) => model.id)).toContain("gpt-configured");
  });

  it("uses a supported OpenCode copy from a cold session and model list", async () => {
    installCli(oldBin, "opencode", "old", "1.19.5");
    const current = installCli(newBin, "opencode", "current", "opencode v2.2.7");
    const stopped = new Error("stop at the server launch");
    const start = vi.spyOn(OpenCodeServer, "start").mockRejectedValue(stopped);
    const options = { noGuardPlugin: true, catalog: { pollMs: 10, settlePolls: 2 } };
    await expect(new OpenCodeAdapter(options).openSession(sessionOptions())).rejects.toBe(stopped);
    expect(launched()).toEqual(["old version", "current version"]);

    clearExecutableCache();
    await new OpenCodeAdapter(options).refreshModels();
    const executables = start.mock.calls.map(([command]) =>
      command.kind === "node-script" ? command.script : command.path,
    );
    expect(executables).toEqual([current, current]);
    expect(launched().slice(2)).toEqual(["old version", "current version"]);
  });

  it("uses a supported Gemini copy from a cold session and learns its model list", async () => {
    const fixture = path.join("fake-gemini", "gemini.mjs");
    installCli(oldBin, "gemini", "old", "0.36.0", fixture);
    installCli(newBin, "gemini", "current", "0.68.0", fixture);
    const adapter = new GeminiAdapter();
    sessions.push(await adapter.openSession(sessionOptions()));
    expect(launched()).toEqual(["old version", "current version", "current start"]);
    expect(adapter.models().map((model) => model.id)).toContain("gemini-3-pro-preview");
  });

  it("shares legacy discovery across simultaneous starts and excludes probes from the worker log", async () => {
    vi.stubEnv("CODEDEN_HOME", dir);
    vi.stubEnv("AFDESK_TEST", "1");
    const fixture = path.join("fake-codex", "app-server.mjs");
    installCli(oldBin, "codex", "broken", null, fixture);
    installCli(newBin, "codex", "current", "codex-cli 0.167.0", fixture);
    await Promise.all(
      ["s1", "s2"].map(async (sessionId) => {
        const session = await withSession(sessionId, () =>
          new CodexAdapter().openSession({ ...sessionOptions(), sessionId }),
        );
        sessions.push(session);
      }),
    );
    expect(launched()).toEqual([
      "broken version",
      "current version",
      "current start",
      "current start",
    ]);
    const spawns = readFileSync(path.join(dir, "spawn-log.jsonl"), "utf8")
      .trim()
      .split("\n")
      .map((line) => JSON.parse(line) as { session: string | null });
    expect(spawns.slice(0, 2).map((spawn) => spawn.session)).toEqual([null, null]);
    expect(
      spawns
        .slice(2)
        .map((spawn) => spawn.session)
        .sort(),
    ).toEqual(["s1", "s2"]);
  });

  it("probes and starts only the locked Codex for AF, then uses the legacy PATH cache", async () => {
    vi.stubEnv("CODEDEN_HOME", dir);
    vi.stubEnv("AFDESK_TEST", "1");
    const fixture = path.join("fake-codex", "app-server.mjs");
    installCli(oldBin, "codex", "first", "codex-cli 0.167.0", fixture);
    const locked = installCli(newBin, "codex", "locked", "codex-cli 0.167.0", fixture);
    writeLock("codex", locked);
    writeFileSync(
      path.join(dir, "scope"),
      'const { spawn } = require("node:child_process");\n' +
        'const { writeFileSync } = require("node:fs");\n' +
        "const args = process.argv.slice(2);\n" +
        'if (args[0] !== "exec") process.exit(1);\n' +
        'writeFileSync(args[args.indexOf("--status-file") + 1], \'{"scope":"admitted"}\');\n' +
        'const [exe, ...argv] = args.slice(args.indexOf("--") + 1);\n' +
        'spawn(exe, argv, { stdio: "inherit" }).on("exit", (code) => process.exit(code ?? 1));\n',
    );
    const adapter = new CodexAdapter();
    sessions.push(await withSession("s1", () => adapter.openSession(afOptions())));
    expect(JSON.parse(readFileSync(path.join(dir, "s1"), "utf8"))).toEqual({ scope: "admitted" });
    expect(launched()).toEqual(["locked version", "locked start"]);
    const log = readFileSync(path.join(dir, "spawn-log.jsonl"), "utf8");
    const spawns = log
      .trim()
      .split("\n")
      .map((line) => JSON.parse(line) as { argv0: string; session: string | null });
    expect(spawns).toEqual([
      expect.objectContaining({ session: null }),
      expect.objectContaining({ session: "s1", argv0: process.execPath }),
    ]);

    sessions.push(await adapter.openSession({ ...sessionOptions(), sessionId: "legacy-1" }));
    sessions.push(await adapter.openSession({ ...sessionOptions(), sessionId: "legacy-2" }));
    expect(launched()).toEqual([
      "locked version",
      "locked start",
      "first version",
      "first start",
      "first start",
    ]);
  });

  it("points the AF Claude wrapper at the locked executable and leaves the legacy cache alone", async () => {
    const first = installCli(oldBin, "claude", "first", CLAUDE_CURRENT);
    const locked = installCli(newBin, "claude", "locked", CLAUDE_CURRENT);
    writeLock("claude", locked);
    const sdk = stubSdk();
    const adapter = new ClaudeAdapter({ loadSdk: sdk.load });

    sessions.push(await adapter.openSession(afOptions()));
    const wrapper = sdk.launches[0]?.pathToClaudeCodeExecutable;
    expect(wrapper).toBeDefined();
    expect(readFileSync(wrapper ?? "", "utf8")).toContain(shellQuote(locked));
    expect(launched()).toEqual(["locked version"]);

    sessions.push(await adapter.openSession(sessionOptions()));
    sessions.push(await adapter.openSession(sessionOptions()));
    expect(sdk.launches.slice(1).map((opts) => opts.pathToClaudeCodeExecutable)).toEqual([
      first,
      first,
    ]);
    expect(launched()).toEqual(["locked version", "first version"]);
  });

  it("fails closed on missing, foreign, or changed AF provider locks before starting providers", async () => {
    const codex = new CodexAdapter();
    const sdk = stubSdk();
    const claude = new ClaudeAdapter({ loadSdk: sdk.load });
    installCli(oldBin, "codex", "path-codex", "codex-cli 0.167.0");
    installCli(oldBin, "claude", "path-claude", CLAUDE_CURRENT);
    const locked = installCli(newBin, "codex", "locked", "codex-cli 0.167.0");
    await expect(codex.openSession(afOptions())).rejects.toThrow("af tools resolve");

    writeLock("codex", locked);
    vi.stubEnv("AGENT_FLOW_STATE_ROOT", dir);
    await expect(codex.openSession(afOptions(newBin))).rejects.toThrow("af tools resolve");
    await expect(claude.openSession(afOptions())).rejects.toThrow("af tools resolve");

    writeLock("codex", locked, "0".repeat(64));
    await expect(codex.openSession(afOptions())).rejects.toThrow("af tools resolve");
    writeLock("codex", path.join(newBin, "missing"), "0".repeat(64));
    await expect(codex.openSession(afOptions())).rejects.toThrow("af tools resolve");
    expect(sdk.launches).toEqual([]);
    expect(existsSync(launchLog)).toBe(false);
  });

  it("rejects an unsupported locked executable without choosing a supported PATH copy", async () => {
    installCli(oldBin, "claude", "first", CLAUDE_CURRENT);
    const locked = installCli(newBin, "claude", "locked", CLAUDE_OLD);
    writeLock("claude", locked);
    const sdk = stubSdk();

    await expect(
      new ClaudeAdapter({ loadSdk: sdk.load }).openSession(afOptions()),
    ).rejects.toMatchObject({
      code: "version_unsupported",
      message: expect.stringContaining("af tools resolve"),
    });
    expect(launched()).toEqual(["locked version"]);
    expect(sdk.launches).toEqual([]);
  });
});
