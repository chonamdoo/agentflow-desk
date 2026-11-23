import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { wrapCommand } from "@codeden/providers";
import { afterEach, describe, expect, it } from "vitest";
import { waitUntil } from "../support/harness";
import { removeTree } from "../support/remove-tree";
import { type AfPmHarness, makeRunRow, startAfPmHarness } from "./pm-test-harness";

describe("M2 C16 PM shell restrictions and PM process death isolation", () => {
  const harnesses: AfPmHarness[] = [];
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

  it("pm-shell-af-is-restricted: af scope exec --role pm confines child shell so direct af abort fails with exit 2 forbidden_role", async () => {
    const dir = join(tmpdir(), `pm-shell-restrict-${Date.now()}`);
    extraDirs.push(dir);
    mkdirSync(dir, { recursive: true });
    const logFile = join(dir, "invoked.json");
    const afBin = join(dir, "af");
    const statusFile = join(dir, "pm-status.json");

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
        'if (process.env.AF_SCOPE_ROLE === "pm" && args[0] === "abort") {',
        '  process.stderr.write("forbidden_role: pm scope may only call status or start\\n");',
        "  process.exit(2);",
        "}",
        "process.exit(0);",
      ].join("\n"),
      { mode: 0o755 },
    );

    const wrapped = wrapCommand(
      { role: "pm", project: "proj-1", statusFile, afPath: afBin },
      "/bin/sh",
      ["-c", `${afBin} abort --run r1`],
      afBin,
    );
    const res = spawnSync(wrapped.command, wrapped.args, { encoding: "utf8" });
    expect(res.status).toBe(2);
    expect(res.stderr).toContain("forbidden_role");
    expect(JSON.parse(readFileSync(logFile, "utf8"))).toEqual({ role: "pm", project: "proj-1" });
  });

  it("pm-death-leaves-runs: SIGKILL of PM leaves active AF run intact and recovers PM on next user wake", async () => {
    const h = await startAfPmHarness();
    harnesses.push(h);
    const runWorktree = join(h.home, "wt-keep-alive");
    mkdirSync(runWorktree, { recursive: true });
    const workerChild = execFileSync(
      process.execPath,
      [
        "-e",
        'const { spawn } = require("node:child_process"); const c = spawn(process.execPath, ["-e", "setInterval(() => {}, 1000)"], { detached: true, stdio: "ignore" }); c.unref(); console.log(c.pid);',
      ],
      { encoding: "utf8" },
    );
    const workerPid = Number(workerChild.trim());
    expect(workerPid).toBeGreaterThan(1);

    try {
      await h.setBoard({
        ...h.board,
        projects: [
          {
            id: h.afProjectId,
            path: h.repo,
            board: {
              runs: [
                makeRunRow({
                  run: "run-keep-alive",
                  origin: "card:c-alive",
                  title: "Keep alive run",
                  provider: "claude",
                  card_state: "WORKING",
                  desired: "live",
                  worktree: runWorktree,
                  actions: [],
                }),
              ],
              cards: [
                {
                  key: "c-alive",
                  origin: "card:c-alive",
                  title: "Keep alive run",
                  provider: "claude",
                  host: "test-host",
                  request_id: "req-alive",
                  run: "run-keep-alive",
                  card_state: "WORKING",
                },
              ],
              requests: [],
              prs: [],
              roles: [],
            },
          },
        ],
      });

      const pm = await h.server.services.orchestration.roles.ensure("pm", h.projectId);
      await h.server.services.orchestration.wakeRole("pm", h.projectId, {
        kind: "user_message",
        provenance: "user",
        input: { text: "Check initial work", attachments: [] },
      });
      await waitUntil(async () => {
        const res = await h.api("GET", `/sessions/${pm.id}`);
        return (res.body as { session: { status: string } }).session.status === "idle"
          ? true
          : undefined;
      });

      const pmChildRaw = execFileSync(
        process.execPath,
        [
          "-e",
          'const { spawn } = require("node:child_process"); const c = spawn(process.execPath, ["-e", "setInterval(() => {}, 1000)"], { detached: true, stdio: "ignore" }); c.unref(); console.log(c.pid);',
        ],
        { encoding: "utf8" },
      );
      const pmPid = Number(pmChildRaw.trim());
      process.kill(pmPid, "SIGKILL");
      await waitUntil(() => {
        try {
          process.kill(pmPid, 0);
          return undefined;
        } catch {
          return true;
        }
      });

      await h.server.services.sessions.stop(pm.id).catch(() => undefined);

      expect(() => process.kill(workerPid, 0)).not.toThrow();
      expect(h.server.services.projectionDb?.getRuns(h.afProjectId)).toHaveLength(1);

      const resumed = await h.server.services.orchestration.wakeRole("pm", h.projectId, {
        kind: "user_message",
        provenance: "user",
        input: { text: "Are runs still intact?", attachments: [] },
      });
      expect(resumed.sessionId).toBe(pm.id);
      const statusRes = await h.callTool("pm", "get_project_status", {}, pm.id);
      expect(statusRes.text).toContain("Keep alive run");
      expect(statusRes.text).toContain("WORKING");
    } finally {
      try {
        process.kill(workerPid, "SIGKILL");
      } catch {}
    }
  });
});
