import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { StartSessionRequest } from "@codeden/contracts";
import { wrapCommand } from "@codeden/providers";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";
import { afterEach, describe, expect, it } from "vitest";
import { type Harness, startHarness, waitUntil } from "../support/harness";
import { removeTree } from "../support/remove-tree";

const harnesses: Harness[] = [];
const extraDirs: string[] = [];

afterEach(async () => {
  while (harnesses.length > 0) {
    await harnesses.pop()?.close();
  }
  while (extraDirs.length > 0) {
    const dir = extraDirs.pop();
    if (dir) await removeTree(dir);
  }
});

async function connectMcp(url: string, bearer: string): Promise<Client> {
  const client = new Client({ name: "forbidden-role-test", version: "0.0.0" });
  await client.connect(
    new StreamableHTTPClientTransport(new URL(url), {
      requestInit: { headers: { Authorization: `Bearer ${bearer}` } },
    }),
  );
  return client;
}

describe("M3 C21 forbidden-role", () => {
  it("prevents pm and agent roles from seeing or invoking orchestrator tools, and rejects non-allowlisted tools for orchestrator", async () => {
    const h = await startHarness();
    harnesses.push(h);

    for (const nonOrchestrator of ["pm", "agent"] as const) {
      const names = h.server.services.tools.list(nonOrchestrator).map((t) => t.name);
      expect(names).not.toContain("get_all_status");
      expect(names).not.toContain("message_pm");
      expect(names).not.toContain("list_bots");
      expect(names).not.toContain("dispatch_bot");
    }

    const pm = await h.server.services.orchestration.roles.ensure("pm", h.projectId);
    await waitUntil(async () =>
      (await h.detail(pm.id)).session.status === "idle" ? true : undefined,
    );

    const startedAgent = await h.server.services.sessions.start(
      StartSessionRequest.parse({
        projectId: h.projectId,
        input: { text: "agent task" },
      }),
    );
    if (startedAgent.status !== "started") {
      throw new Error(`Expected started agent session, got ${startedAgent.status}`);
    }
    const agentId = startedAgent.sessionId;
    await waitUntil(async () =>
      (await h.detail(agentId)).session.status === "idle" ? true : undefined,
    );

    for (const [role, sessionId] of [
      ["pm", pm.id],
      ["agent", agentId],
    ] as const) {
      const deniedStatus = await h.server.services.tools.call(
        "get_all_status",
        {},
        {
          role,
          sessionId,
          projectId: h.projectId,
          caller: "mcp",
          signal: new AbortController().signal,
        },
      );
      expect(deniedStatus.isError).toBe(true);

      const deniedMessage = await h.server.services.tools.call(
        "message_pm",
        { projectId: h.projectId, text: "forbidden call" },
        {
          role,
          sessionId,
          projectId: h.projectId,
          caller: "mcp",
          signal: new AbortController().signal,
        },
      );
      expect(deniedMessage.isError).toBe(true);
    }

    const proxyUrl = h.server.runner?.mcpProxyUrl;
    expect(proxyUrl).toBeTruthy();
    const pmToken = h.server.services.mcpTokens.mint({
      role: "pm",
      sessionId: pm.id,
      projectId: h.projectId,
    });
    const pmClient = await connectMcp(proxyUrl as string, pmToken);
    try {
      const pmListed = (await pmClient.listTools()).tools.map((t) => t.name);
      expect(pmListed).not.toContain("get_all_status");
      expect(pmListed).not.toContain("message_pm");

      const statusRes = await pmClient.callTool({ name: "get_all_status", arguments: {} });
      expect(statusRes.isError).toBe(true);

      const msgRes = await pmClient.callTool({
        name: "message_pm",
        arguments: { projectId: h.projectId, text: "self" },
      });
      expect(msgRes.isError).toBe(true);
    } finally {
      await pmClient.close();
    }

    const orchestrator = await h.server.services.orchestration.roles.ensure("orchestrator", null);
    for (const forbidden of [
      "start_session",
      "stop_session",
      "list_sessions",
      "get_project_status",
      "create_project",
      "update_project",
      "ask_pm",
      "schedule_wakeup",
      "share_to_chat",
      "generate_image",
    ]) {
      const res = await h.server.services.tools.call(
        forbidden,
        {},
        {
          role: "orchestrator",
          sessionId: orchestrator.id,
          projectId: null,
          caller: "mcp",
          signal: new AbortController().signal,
        },
      );
      expect(res.isError).toBe(true);
    }
  }, 30_000);

  it("confines wrapped orchestrator process so af start, af abort, and af hold exit 2 with forbidden_role while af status succeeds", () => {
    const dir = join(tmpdir(), `orch-forbidden-role-${Date.now()}`);
    extraDirs.push(dir);
    mkdirSync(dir, { recursive: true });
    const logFile = join(dir, "invoked.json");
    const afBin = join(dir, "af");
    const statusFile = join(dir, "orch-status.json");

    writeFileSync(
      afBin,
      [
        "#!/usr/bin/env node",
        'const fs = require("node:fs");',
        'const { spawnSync } = require("node:child_process");',
        "const args = process.argv.slice(2);",
        'if (args[0] === "scope" && args[1] === "exec") {',
        '  const dash = args.indexOf("--");',
        '  const role = args[args.indexOf("--role") + 1];',
        '  const project = args[args.indexOf("--project") + 1];',
        '  const sf = args[args.indexOf("--status-file") + 1];',
        `  fs.writeFileSync(${JSON.stringify(logFile)}, JSON.stringify({ role, project }));`,
        '  fs.writeFileSync(sf, JSON.stringify({ scope: "admitted", role, project, leaf: "session-1", pid: process.pid }));',
        "  const cmd = args.slice(dash + 1);",
        `  const r = spawnSync(cmd[0], cmd.slice(1), { stdio: "inherit", env: { ...process.env, AF_SCOPE_ROLE: role, AF_SCOPE_CGROUP: 'role-' + role + '-' + project + '/session-1' } });`,
        "  process.exit(r.status ?? 1);",
        "}",
        'if (process.env.AF_SCOPE_ROLE === "orchestrator" && args[0] !== "status") {',
        '  process.stderr.write("af: forbidden_role: orchestrator scope may only call status\\n");',
        "  process.exit(2);",
        "}",
        "process.exit(0);",
      ].join("\n"),
      { mode: 0o755 },
    );

    const scope = { role: "orchestrator" as const, project: "global", statusFile, afPath: afBin };
    for (const verbArgs of [
      `${afBin} start --origin card:c1`,
      `${afBin} abort --run r1`,
      `${afBin} hold --global --pause`,
    ]) {
      const wrapped = wrapCommand(scope, "/bin/sh", ["-c", verbArgs], afBin);
      const res = spawnSync(wrapped.command, wrapped.args, { encoding: "utf8" });
      expect(res.status).toBe(2);
      expect(res.stderr).toContain("forbidden_role");
      expect(JSON.parse(readFileSync(logFile, "utf8"))).toEqual({
        role: "orchestrator",
        project: "global",
      });
    }

    const allowed = wrapCommand(scope, "/bin/sh", ["-c", `${afBin} status --all --board`], afBin);
    const allowedRes = spawnSync(allowed.command, allowed.args, { encoding: "utf8" });
    expect(allowedRes.status).toBe(0);
  });
});
