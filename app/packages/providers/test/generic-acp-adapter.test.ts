import { existsSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { AfScope, AgentEvent, ItemOf, SessionOptions } from "@codeden/contracts";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { AcpFlavorAdapter } from "../src/acp/flavor-adapter";
import { GenericAcpAdapter } from "../src/acp/generic-adapter";
import { type ProviderSession, ProviderSessionError } from "../src/adapter";
import type { ResolvedCommand } from "../src/util/exec";

const SAMPLE_AF_SCOPE: AfScope = {
  run: "run-generic",
  attempt: 0,
  statusFile: "/tmp/af-generic-status.json",
  afPath: "/usr/local/bin/af",
};

const GENERIC_CLI_SCRIPT = `
import { writeFileSync } from "node:fs";
import { createInterface } from "node:readline";

const args = process.argv.slice(2);
const env = process.env;

if (args[0] === "--version") {
  console.log(env.FAKE_ACP_CLI_VERSION || "1.2.0");
  process.exit(0);
}
if (env.GENERIC_SPAWN_MARKER) {
  writeFileSync(env.GENERIC_SPAWN_MARKER, "spawned");
}
if (env.GENERIC_ENV_OUT) {
  writeFileSync(env.GENERIC_ENV_OUT, JSON.stringify(env));
}
if (args[0] !== "serve-acp") {
  console.error("unexpected args: " + args.join(" "));
  process.exit(1);
}

const send = (msg) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", ...msg }) + "\\n");

createInterface({ input: process.stdin }).on("line", (line) => {
  const msg = JSON.parse(line);
  switch (msg.method) {
    case "initialize":
      return send({
        id: msg.id,
        result: {
          protocolVersion: Number(env.FAKE_ACP_PROTOCOL_VERSION || "1"),
          agentCapabilities: {
            loadSession: env.FAKE_ACP_CAP_LOAD === "1",
            promptCapabilities: { image: env.FAKE_ACP_CAP_IMAGE === "1" },
            mcpCapabilities: { http: env.FAKE_ACP_CAP_HTTP === "1" },
            sessionCapabilities: env.FAKE_ACP_CAP_SUBAGENTS === "1" ? { subagents: {} } : {},
          },
        },
      });
    case "session/new":
      return send({
        id: msg.id,
        result: {
          sessionId: "generic-sess-1",
          modes: { currentModeId: "default", availableModes: [{ id: "default" }] },
          models: {
            currentModelId: "local-1",
            availableModels: [
              { modelId: "local-1", name: "Local One" },
              { modelId: "local-2", name: "Local Two" },
            ],
          },
        },
      });
    case "session/prompt":
      send({
        method: "session/update",
        params: {
          sessionId: "generic-sess-1",
          update: {
            sessionUpdate: "agent_message_chunk",
            content: { type: "text", text: "Hello from generic ACP" },
          },
        },
      });
      return send({ id: msg.id, result: { stopReason: "end_turn" } });
    default:
      return send({ id: msg.id, error: { code: -32601, message: "Method not found" } });
  }
});
`;

let dir = "";
let fakeCli: ResolvedCommand;
const sessions: ProviderSession[] = [];

function sessionOptions(extra: Partial<SessionOptions> = {}): SessionOptions {
  return {
    sessionId: "gen-s1",
    role: "agent",
    cwd: dir,
    autonomy: "auto",
    mcpServers: [],
    additionalDirectories: [],
    planMode: false,
    ...extra,
  };
}

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "codeden-generic-acp-"));
  const scriptPath = join(dir, "generic-acp.mjs");
  writeFileSync(scriptPath, GENERIC_CLI_SCRIPT);
  fakeCli = { kind: "node-script", path: process.execPath, script: scriptPath };
});

afterEach(async () => {
  await Promise.all(sessions.splice(0).map((s) => s.close()));
  for (const key of [
    "FAKE_ACP_CLI_VERSION",
    "FAKE_ACP_PROTOCOL_VERSION",
    "FAKE_ACP_CAP_LOAD",
    "FAKE_ACP_CAP_IMAGE",
    "FAKE_ACP_CAP_HTTP",
    "FAKE_ACP_CAP_SUBAGENTS",
    "CUSTOM_LOCAL_API_KEY",
  ]) {
    delete process.env[key];
  }
  rmSync(dir, { recursive: true, force: true });
});

describe("GenericAcpAdapter", () => {
  it("reports all capabilities as false until advertised by initialize", async () => {
    const adapter = new GenericAcpAdapter(
      {
        id: "generic-acp",
        displayName: "Local ACP CLI",
        command: "local-acp",
        args: ["serve-acp"],
      },
      { executable: fakeCli },
    );

    expect(adapter).toBeInstanceOf(AcpFlavorAdapter);
    expect(adapter.capabilities()).toEqual({
      resume: false,
      steer: false,
      interrupt: false,
      approvals: false,
      userQuestions: false,
      subagents: false,
      rollback: false,
      fork: false,
      images: false,
      planMode: false,
      reasoningEffort: false,
      mcp: false,
      skills: false,
      liveAutonomy: false,
      readOnly: false,
      oneShot: true,
    });

    process.env.FAKE_ACP_CAP_LOAD = "1";
    process.env.FAKE_ACP_CAP_IMAGE = "1";
    const status = await adapter.detect();
    expect(status).toMatchObject({
      providerId: "generic-acp",
      installed: true,
      version: "1.2.0",
      supported: true,
      issues: [],
    });
    expect(adapter.capabilities()).toEqual({
      resume: true,
      steer: false,
      interrupt: false,
      approvals: false,
      userQuestions: false,
      subagents: false,
      rollback: false,
      fork: false,
      images: true,
      planMode: false,
      reasoningEffort: false,
      mcp: false,
      skills: false,
      liveAutonomy: false,
      readOnly: false,
      oneShot: true,
    });
  });

  it("rejects afScope fail-closed without spawning any process", async () => {
    const marker = join(dir, "generic-spawn.marker");
    const adapter = new GenericAcpAdapter(
      {
        id: "generic-acp",
        displayName: "Local ACP CLI",
        command: "local-acp",
        args: ["serve-acp"],
      },
      { executable: fakeCli },
    );

    await expect(
      adapter.openSession(
        sessionOptions({
          afScope: SAMPLE_AF_SCOPE,
          env: { GENERIC_SPAWN_MARKER: marker },
        }),
      ),
    ).rejects.toMatchObject({
      code: "unsupported",
      kind: "setup",
    });
    expect(existsSync(marker)).toBe(false);
  });

  it("never auto-downloads when binary is absent and enforces minVersion", async () => {
    const missing = new GenericAcpAdapter(
      {
        id: "generic-acp",
        displayName: "Missing ACP CLI",
        command: "definitely-not-installed-acp-cli",
        args: ["serve-acp"],
      },
      { locate: { pathEnv: "", knownLocations: [], platform: "linux" } },
    );
    const missingStatus = await missing.detect();
    expect(missingStatus.installed).toBe(false);
    expect(missingStatus.supported).toBe(false);
    expect(missingStatus.issues[0]).toMatchObject({ code: "not_installed" });
    expect(missingStatus.issues[0]?.fix).toBeUndefined();
    await expect(missing.openSession(sessionOptions())).rejects.toMatchObject({
      code: "not_installed",
      kind: "setup",
    });

    process.env.FAKE_ACP_CLI_VERSION = "0.9.0";
    const tooOld = new GenericAcpAdapter(
      {
        id: "generic-acp",
        displayName: "Local ACP CLI",
        command: "local-acp",
        args: ["serve-acp"],
        minVersion: "1.0.0",
      },
      { executable: fakeCli },
    );
    const oldStatus = await tooOld.detect();
    expect(oldStatus.installed).toBe(true);
    expect(oldStatus.supported).toBe(false);
    expect(oldStatus.issues[0]).toMatchObject({ code: "version_unsupported", minVersion: "1.0.0" });
    await expect(tooOld.openSession(sessionOptions())).rejects.toMatchObject({
      code: "version_unsupported",
      kind: "setup",
    });
  });

  it("streams turns, updates models catalog, and forwards protocolVersions and envAllowKeys", async () => {
    process.env.FAKE_ACP_PROTOCOL_VERSION = "2";
    process.env.CUSTOM_LOCAL_API_KEY = "local-secret";
    const envOut = join(dir, "generic-env.json");

    const adapter = new GenericAcpAdapter(
      {
        id: "generic-acp",
        displayName: "Local ACP CLI",
        command: "local-acp",
        args: ["serve-acp"],
        protocolVersions: [1, 2],
        envAllowKeys: ["CUSTOM_LOCAL_API_KEY"],
      },
      { executable: fakeCli },
    );

    let modelChanges = 0;
    const unsubscribe = adapter.onModelsChanged(() => {
      modelChanges += 1;
    });

    const session = await adapter.openSession(
      sessionOptions({ env: { GENERIC_ENV_OUT: envOut, FAKE_ACP_PROTOCOL_VERSION: "2" } }),
    );
    sessions.push(session);
    unsubscribe();

    expect(modelChanges).toBe(1);
    expect(adapter.models().map((m) => m.id)).toEqual(["default", "local-1", "local-2"]);
    const spawnedEnv = JSON.parse(readFileSync(envOut, "utf8")) as Record<string, string>;
    expect(spawnedEnv.CUSTOM_LOCAL_API_KEY).toBe("local-secret");

    const events: AgentEvent[] = [];
    const iter = session.events[Symbol.asyncIterator]();
    await session.send({ text: "Say hi", attachments: [] });
    for (;;) {
      const next = await iter.next();
      if (next.done) break;
      events.push(next.value);
      if (next.value.type === "turn.completed" || next.value.type === "turn.failed") break;
    }
    const messages = events.flatMap((e) =>
      e.type === "item.completed" && e.item.kind === "assistant_message"
        ? [e.item as ItemOf<"assistant_message">]
        : [],
    );
    expect(messages.map((m) => m.text)).toEqual(["Hello from generic ACP"]);
  });

  it("rejects reserved ids and agy commands/symlinks and only reports resume from sessionCapabilities when resumeMethod=resume", async () => {
    for (const id of [
      "claude",
      "codex",
      "gemini",
      "grok",
      "cursor",
      "opencode",
      "agy",
      "fake",
      "AGY",
    ]) {
      expect(
        () =>
          new GenericAcpAdapter({
            id,
            displayName: "Reserved",
            command: "local-acp",
            args: ["serve-acp"],
          }),
      ).toThrow(ProviderSessionError);
    }

    for (const command of ["agy", "/usr/local/bin/agy", "C:\\bin\\agy.exe"]) {
      expect(
        () =>
          new GenericAcpAdapter({
            id: "custom-acp",
            displayName: "Agy",
            command,
            args: ["acp"],
          }),
      ).toThrow(ProviderSessionError);
    }

    if (process.platform !== "win32") {
      const realAgy = join(dir, "agy");
      const linkAgy = join(dir, "alias-agent");
      writeFileSync(realAgy, "#!/bin/sh\nexit 0\n", { mode: 0o755 });
      symlinkSync(realAgy, linkAgy);
      expect(
        () =>
          new GenericAcpAdapter({
            id: "custom-acp",
            displayName: "Symlink Agy",
            command: linkAgy,
            args: ["acp"],
          }),
      ).toThrow(ProviderSessionError);
    }

    process.env.FAKE_ACP_CAP_LOAD = "0";
    process.env.FAKE_ACP_CAP_SUBAGENTS = "0";
    const resumeCapAdapter = new GenericAcpAdapter(
      {
        id: "resume-unset",
        displayName: "Resume Unset",
        command: "local-acp",
        args: ["serve-acp"],
      },
      { executable: fakeCli },
    );
    const fakeResumeCapCli = join(dir, "resume-cap.mjs");
    writeFileSync(
      fakeResumeCapCli,
      GENERIC_CLI_SCRIPT.replace(
        'sessionCapabilities: env.FAKE_ACP_CAP_SUBAGENTS === "1" ? { subagents: {} } : {},',
        "sessionCapabilities: { resume: {} },",
      ),
    );
    const exeResumeCap: ResolvedCommand = {
      kind: "node-script",
      path: process.execPath,
      script: fakeResumeCapCli,
    };
    const withoutMethod = new GenericAcpAdapter(
      {
        id: "resume-unset",
        displayName: "Resume Unset",
        command: "local-acp",
        args: ["serve-acp"],
      },
      { executable: exeResumeCap },
    );
    await withoutMethod.detect();
    expect(withoutMethod.capabilities().resume).toBe(false);

    const withMethod = new GenericAcpAdapter(
      {
        id: "resume-set",
        displayName: "Resume Set",
        command: "local-acp",
        args: ["serve-acp"],
        resumeMethod: "resume",
      },
      { executable: exeResumeCap },
    );
    await withMethod.detect();
    expect(withMethod.capabilities().resume).toBe(true);
    void resumeCapAdapter;
  });
});
