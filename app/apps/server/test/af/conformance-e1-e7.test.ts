import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { afActionKey } from "@codeden/contracts";
import { wrapCommand } from "@codeden/providers";
import { afterEach, describe, expect, it } from "vitest";
import {
  type DesktopPathBHandle,
  readAfCallsLog,
  relativeLedgerDiff,
  resetDeterministicWorkspace,
  runCliAf,
  snapshotLedgers,
  startDesktopPathB,
} from "./conformance/harness";

const baseDetRoot = join(tmpdir(), `afdesk-c9-e1-e7-${process.pid}`);
const repoRoot = resolve(import.meta.dirname, "../../../../..");

describe("M1 C9 conformance E-1 through E-7 and M1-6", () => {
  const handles: DesktopPathBHandle[] = [];

  afterEach(async () => {
    while (handles.length > 0) {
      await handles.pop()?.close();
    }
    rmSync(baseDetRoot, { recursive: true, force: true });
  });

  it("E-1 & E-2: byte-identical ledgers (S0-S5) and write argv parity between CLI (Path A) and Desktop HTTP (Path B), plus surface_neutral disable proof", async () => {
    const reqIds = {
      s0: "00000000-0000-4000-8000-000000000001",
      s1: "00000000-0000-4000-8000-000000000002",
      s2: "00000000-0000-4000-8000-000000000003",
      s3: "00000000-0000-4000-8000-000000000004",
      s4: "00000000-0000-4000-8000-000000000005",
      s5: "00000000-0000-4000-8000-000000000006",
    };

    const runScenarioA = (ws: ReturnType<typeof resetDeterministicWorkspace>) => {
      const writeArgvs: string[][] = [];
      const callA = (argv: string[], cwd = ws.repo) => {
        writeArgvs.push(argv);
        const res = runCliAf(ws, argv, { cwd });
        expect(res.code, `CLI failed (${argv.join(" ")}): ${res.stderr}`).toBe(0);
        return res;
      };

      callA(["project", "add", ws.repo], ws.home);

      callA([
        "start",
        "--request-id",
        reqIds.s0,
        "--origin",
        "card:c-s0",
        "--host",
        ws.hostId,
        "--title",
        "Scenario S0",
        "--provider",
        "claude",
        "--composition",
        "core-stage1",
        "Implement S0",
      ]);
      runCliAf(ws, ["continue", "--run", "run-0001"]);

      callA([
        "start",
        "--request-id",
        reqIds.s1,
        "--origin",
        "card:c-s1",
        "--host",
        ws.hostId,
        "--title",
        "Scenario S1",
        "--provider",
        "claude",
        "--composition",
        "core-stage1",
        "Implement S1",
      ]);
      callA(["abort", "--origin", "card:c-s1"]);

      callA([
        "start",
        "--request-id",
        reqIds.s2,
        "--origin",
        "card:c-s2",
        "--host",
        ws.hostId,
        "--title",
        "Scenario S2",
        "--provider",
        "claude",
        "--composition",
        "needs-approval",
        "Implement S2",
      ]);
      const boardS2 = JSON.parse(runCliAf(ws, ["status", "--board"]).stdout) as {
        runs: Array<{ run: string; actions?: Array<{ op: string; argv?: string[] }> }>;
      };
      const approveArgv = boardS2.runs
        .find((r) => r.run === "run-0003")
        ?.actions?.find((a) => a.op === "approve")?.argv;
      expect(approveArgv).toBeTruthy();
      callA(approveArgv ?? []);
      runCliAf(ws, ["continue", "--run", "run-0003"]);

      callA([
        "start",
        "--request-id",
        reqIds.s3,
        "--origin",
        "card:c-s3",
        "--host",
        ws.hostId,
        "--title",
        "Scenario S3",
        "--provider",
        "claude",
        "--composition",
        "core-stage1",
        "Implement S3",
      ]);
      callA(["abort", "--run", "run-0004"]);

      callA([
        "start",
        "--request-id",
        reqIds.s4,
        "--origin",
        "card:c-s4",
        "--host",
        ws.hostId,
        "--title",
        "Scenario S4",
        "--provider",
        "claude",
        "--composition",
        "core-stage1",
        "Implement S4",
      ]);
      callA(["pause", "--run", "run-0005"]);
      callA(["resume", "--run", "run-0005"]);
      runCliAf(ws, ["continue", "--run", "run-0005"]);

      callA([
        "start",
        "--request-id",
        reqIds.s5,
        "--origin",
        "card:c-s5",
        "--host",
        ws.hostId,
        "--title",
        "Scenario S5",
        "--provider",
        "claude",
        "--composition",
        "core-stage1",
        "Implement S5",
      ]);
      callA(["hold", "--pause"]);
      callA(["hold", "--clear"]);
      runCliAf(ws, ["continue", "--run", "run-0006"]);

      return { ledgers: snapshotLedgers(ws), writeArgvs };
    };

    const runScenarioB = async (
      ws: ReturnType<typeof resetDeterministicWorkspace>,
      envOverride?: Record<string, string>,
    ) => {
      const dataDir = join(ws.home, "data");
      const h = await startDesktopPathB(ws, { envOverride, dataDir });
      handles.push(h);
      try {
        const addRes = await h.api("POST", "/af/project-add", { path: ws.repo });
        expect(addRes.status).toBe(200);
        await h.server.projector?.refresh();
        const stateAfterAdd = (await h.api("GET", "/af/state")).body as {
          projects: Array<{ id: string }>;
        };
        const projectId = stateAfterAdd.projects[0]?.id ?? "";
        expect(projectId).toBeTruthy();

        const postOp = async (op: string, body: Record<string, unknown>) => {
          const res = await h.api("POST", `/af/${op}`, body);
          expect(res.status, `POST /af/${op} failed: ${JSON.stringify(res.body)}`).toBe(200);
          await h.server.projector?.refresh();
          return res;
        };

        await postOp("start", {
          project: projectId,
          card: "c-s0",
          request_id: reqIds.s0,
          title: "Scenario S0",
          provider: "claude",
          composition: "core-stage1",
          task: "Implement S0",
        });
        runCliAf(ws, ["continue", "--run", "run-0001"]);
        await h.server.projector?.refresh();

        await postOp("start", {
          project: projectId,
          card: "c-s1",
          request_id: reqIds.s1,
          title: "Scenario S1",
          provider: "claude",
          composition: "core-stage1",
          task: "Implement S1",
        });
        await postOp("abort", { project: projectId, card: "c-s1" });

        await postOp("start", {
          project: projectId,
          card: "c-s2",
          request_id: reqIds.s2,
          title: "Scenario S2",
          provider: "claude",
          composition: "needs-approval",
          task: "Implement S2",
        });
        const stateS2 = (await h.api("GET", "/af/state")).body as {
          runs: Array<{
            run: string;
            actions?: Array<{ op: string; label?: string; argv?: string[] }>;
          }>;
        };
        const approveAction = stateS2.runs.find((r) => r.run === "run-0003")?.actions?.[0];
        expect(approveAction).toBeTruthy();
        await postOp("act", {
          project: projectId,
          run: "run-0003",
          op: "approve",
          index: 0,
          action_key: afActionKey(approveAction ?? { op: "approve" }),
        });
        runCliAf(ws, ["continue", "--run", "run-0003"]);
        await h.server.projector?.refresh();

        await postOp("start", {
          project: projectId,
          card: "c-s3",
          request_id: reqIds.s3,
          title: "Scenario S3",
          provider: "claude",
          composition: "core-stage1",
          task: "Implement S3",
        });
        await postOp("abort-run", { project: projectId, run: "run-0004" });

        await postOp("start", {
          project: projectId,
          card: "c-s4",
          request_id: reqIds.s4,
          title: "Scenario S4",
          provider: "claude",
          composition: "core-stage1",
          task: "Implement S4",
        });
        await postOp("pause", { project: projectId, run: "run-0005" });
        await postOp("resume", { project: projectId, run: "run-0005" });
        runCliAf(ws, ["continue", "--run", "run-0005"]);
        await h.server.projector?.refresh();

        await postOp("start", {
          project: projectId,
          card: "c-s5",
          request_id: reqIds.s5,
          title: "Scenario S5",
          provider: "claude",
          composition: "core-stage1",
          task: "Implement S5",
        });
        await postOp("hold", { project: projectId, mode: "pause" });
        await postOp("hold", { project: projectId, mode: "clear" });
        runCliAf(ws, ["continue", "--run", "run-0006"]);
        await h.server.projector?.refresh();

        const calls = readAfCallsLog(dataDir)
          .filter((entry) => entry.kind === "write" && entry.human === true)
          .map((entry) => entry.argv ?? []);
        return { ledgers: snapshotLedgers(ws), writeArgvs: calls };
      } finally {
        const closed = handles.pop();
        await closed?.close();
      }
    };

    const wsA = resetDeterministicWorkspace(baseDetRoot);
    const resultA = runScenarioA(wsA);

    const wsB = resetDeterministicWorkspace(baseDetRoot);
    const resultB = await runScenarioB(wsB);

    expect(resultA.ledgers.size).toBeGreaterThanOrEqual(8);
    expect(relativeLedgerDiff(resultA.ledgers, resultB.ledgers)).toEqual([]);
    expect(resultB.writeArgvs).toEqual(resultA.writeArgvs);

    const wsDisabled = resetDeterministicWorkspace(baseDetRoot);
    const resultDisabled = await runScenarioB(wsDisabled, { AF_TEST_DISABLE: "surface_neutral" });
    expect(relativeLedgerDiff(resultA.ledgers, resultDisabled.ledgers).length).toBeGreaterThan(0);
  }, 30_000);

  it("E-3 (R-5) & E-4 (R-4): survives total DB wipe with identical projection dump, and CLI finishes S0 after server+runner stop", async () => {
    const ws = resetDeterministicWorkspace(baseDetRoot);
    const dataDir = join(ws.home, "data");
    const h1 = await startDesktopPathB(ws, { dataDir });
    handles.push(h1);

    await h1.api("POST", "/af/project-add", { path: ws.repo });
    await h1.server.projector?.refresh();
    const state1 = (await h1.api("GET", "/af/state")).body as {
      projects: Array<{ id: string }>;
    };
    const projectId = state1.projects[0]?.id ?? "";

    await h1.api("POST", "/af/start", {
      project: projectId,
      card: "c-wipe",
      request_id: "00000000-0000-4000-8000-000000000010",
      title: "Survives DB wipe",
      provider: "claude",
      composition: "core-stage1",
      task: "Persist in ledger only",
    });
    await h1.server.projector?.refresh();
    const dumpBefore = h1.server.services.projectionDb.dumpSnapshot();

    await h1.close();
    handles.pop();

    rmSync(join(dataDir, "codeden.db"), { force: true });
    rmSync(join(dataDir, "codeden.db-wal"), { force: true });
    rmSync(join(dataDir, "codeden.db-shm"), { force: true });
    rmSync(join(dataDir, "af-projection.db"), { force: true });
    rmSync(join(dataDir, "af-projection.db-wal"), { force: true });
    rmSync(join(dataDir, "af-projection.db-shm"), { force: true });

    const h2 = await startDesktopPathB(ws, { dataDir });
    handles.push(h2);
    await h2.server.projector?.refresh();
    const dumpAfter = h2.server.services.projectionDb.dumpSnapshot();
    expect(dumpAfter.projects).toEqual(dumpBefore.projects);
    expect(dumpAfter.cards).toEqual(dumpBefore.cards);
    expect(dumpAfter.runs).toEqual(dumpBefore.runs);

    await h2.close();
    handles.pop();

    const finishRes = runCliAf(ws, ["continue", "--run", "run-0001"]);
    expect(finishRes.code).toBe(0);
    const boardAfter = JSON.parse(runCliAf(ws, ["status", "--board"]).stdout) as {
      runs: Array<{ run: string; desired: string; card_state: string }>;
    };
    expect(boardAfter.runs[0]).toMatchObject({
      run: "run-0001",
      desired: "done",
      card_state: "READY_TO_MERGE",
    });
  }, 15_000);

  it("E-5, E-6, E-7 & M1-6: boundary lint passes, GUI-like env pins self.sha256/state_root/path_env, legacy routes reject af mutations, and gates_model matches reference", async () => {
    const lintRes = spawnSync(
      process.execPath,
      [join(repoRoot, "app/scripts/lint-af-boundaries.mjs")],
      {
        cwd: join(repoRoot, "app"),
        encoding: "utf8",
      },
    );
    expect(lintRes.status, lintRes.stderr).toBe(0);

    const gatesRes = spawnSync("python3", ["-I", join(repoRoot, "design/model/gates_model.py")], {
      cwd: join(repoRoot, "design/model"),
      encoding: "utf8",
    });
    expect(gatesRes.status, gatesRes.stderr).toBe(0);
    const expectedGates = readFileSync(join(repoRoot, "design/model/gates_output.txt"), "utf8");
    expect(gatesRes.stdout).toBe(expectedGates);

    const customBinDir = join(baseDetRoot, "pinned-bin");
    const ws = resetDeterministicWorkspace(baseDetRoot, {
      pinnedPathEnv: `${customBinDir}:/usr/bin:/bin`,
    });
    mkdirSync(customBinDir, { recursive: true });
    writeFileSync(join(customBinDir, "my-pinned-tool"), "#!/bin/sh\necho pinned\n", {
      mode: 0o755,
    });

    const cliStateRoot = runCliAf(ws, ["state-root"]).stdout.trim();
    expect(cliStateRoot).toBe(ws.state);

    const h = await startDesktopPathB(ws);
    handles.push(h);

    await h.api("POST", "/af/project-add", { path: ws.repo });
    await h.server.projector?.refresh();
    const state = (await h.api("GET", "/af/state")).body as {
      state_root: string;
      projects: Array<{ id: string; kit?: { digest?: string } }>;
    };
    expect(state.state_root).toBe(cliStateRoot);
    const projectId = state.projects[0]?.id ?? "";
    expect(state.projects[0]?.kit?.digest).toBe(ws.afSha);

    const boardFromCli = JSON.parse(runCliAf(ws, ["status", "--board"]).stdout) as {
      self: { sha256: string };
    };
    expect(boardFromCli.self.sha256).toBe(ws.afSha);

    await h.api("POST", "/af/start", {
      project: projectId,
      card: "c-e6",
      request_id: "00000000-0000-4000-8000-000000000020",
      title: "E6 pinned path",
      provider: "claude",
      composition: "core-stage1",
      task: "Check pinned path",
    });
    await h.server.projector?.refresh();

    const statusFile = join(ws.home, "scope-status.json");
    const wrapped = wrapCommand(
      { run: "run-0001", task: "work", attempt: 1, statusFile, afPath: ws.afPath },
      "/bin/sh",
      ["-c", 'printf "%s" "$PATH"'],
      ws.afPath,
    );
    const workerPathRes = spawnSync(wrapped.command, wrapped.args, {
      cwd: ws.repo,
      encoding: "utf8",
      env: {
        AGENT_FLOW_STATE_ROOT: ws.state,
        HOME: ws.home,
        PATH: `/nonexistent-changed-host-path:${dirname(process.execPath)}:/usr/bin:/bin`,
      },
    });
    expect(workerPathRes.status, workerPathRes.stderr).toBe(0);
    expect(workerPathRes.stdout).toContain(customBinDir);
    expect(workerPathRes.stdout).not.toContain("/nonexistent-changed-host-path");
    expect(existsSync(statusFile)).toBe(true);

    const runWorktree = join(ws.repo, ".agent-flow", "worktrees", "run-0001");
    const directSessionRes = await h.api("POST", "/sessions", {
      projectId,
      workspace: { mode: "existing", path: runWorktree },
      provider: "fake",
      input: { text: "bypass gate", attachments: [] },
    });
    expect(directSessionRes.status).toBe(409);

    const afInboxId = `af:${projectId}:card:c-e6:run-0001:approval`;
    const resolveAfRes = await h.api("POST", `/inbox/${encodeURIComponent(afInboxId)}/resolve`, {
      action: "approve",
    });
    expect(resolveAfRes.status).toBe(409);
  }, 15_000);
});
