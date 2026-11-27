import { spawnSync } from "node:child_process";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { afActionKey, type RunnerCommandName, type RunnerCommandOf } from "@codeden/contracts";
import { readScopeStatus, wrapCommand } from "@codeden/providers";
import { afterEach, describe, expect, it } from "vitest";
import { AfAttachLoop } from "../../src/af/attach-loop";
import { McpTokenStore } from "../../src/mcp/tokens";
import { homePaths } from "../../src/paths";
import type { RunnerPort } from "../../src/services/runner-port";
import { SessionLauncher } from "../../src/services/sessions/launcher";
import {
  type DesktopPathBHandle,
  driveRunToDone,
  parseStartRunId,
  readAfCallsLog,
  relativeLedgerDiff,
  resetDeterministicWorkspace,
  runCliAf,
  snapshotLedgers,
  startDesktopPathB,
  waitForRunInState,
} from "./conformance/harness";

const baseDetRoot = join(tmpdir(), `afdesk-c9-e1-e7-${process.pid}`);
const repoRoot = resolve(import.meta.dirname, "../../../../..");
const FORBIDDEN_SCHEMA_TOKENS = [
  "abort",
  "cancel",
  "pause",
  "hold",
  "card_state",
  "approval_answer",
  "desired",
];

function setTreeMode(target: string, dirMode: number, fileMode: number): void {
  if (!existsSync(target)) return;
  const st = statSync(target);
  if (st.isDirectory()) {
    for (const entry of readdirSync(target)) {
      setTreeMode(join(target, entry), dirMode, fileMode);
    }
    chmodSync(target, dirMode);
  } else {
    chmodSync(target, fileMode);
  }
}

function restoreTreeWritable(target: string): void {
  if (!existsSync(target)) return;
  const st = statSync(target);
  if (st.isDirectory()) {
    chmodSync(target, 0o755);
    for (const entry of readdirSync(target)) {
      restoreTreeWritable(join(target, entry));
    }
  } else {
    chmodSync(target, 0o644);
  }
}

describe("M1 C9 conformance E-1 through E-7 and M1-6", () => {
  const handles: DesktopPathBHandle[] = [];

  afterEach(async () => {
    while (handles.length > 0) {
      await handles.pop()?.close();
    }
    restoreTreeWritable(baseDetRoot);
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
      const callA = (argv: string[], cwd = ws.repo, extraEnv?: NodeJS.ProcessEnv) => {
        writeArgvs.push(argv);
        const res = runCliAf(ws, argv, { cwd, env: extraEnv });
        expect(res.code, `CLI failed (${argv.join(" ")}): ${res.stderr}`).toBe(0);
        return res;
      };

      callA(["project", "add", ws.repo], ws.home);

      const s0Run = parseStartRunId(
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
          "--spec",
          ws.specFile,
          "--profile",
          "fixture",
          "Implement S0",
        ]).stdout,
      );
      driveRunToDone(ws, s0Run);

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
        "--spec",
        ws.specFile,
        "--profile",
        "fixture",
        "Implement S1",
      ]);
      callA(["abort", "--origin", "card:c-s1"]);

      const s2Run = parseStartRunId(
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
          "core-stage1",
          "--spec",
          ws.specFile,
          "--profile",
          "fixture",
          "Implement S2",
        ]).stdout,
      );
      writeFileSync(join(ws.repo, "README.md"), "# conformance drift\n");
      expect(runCliAf(ws, ["continue", "--run", s2Run], { human: false }).code).toBe(2);
      const boardS2 = JSON.parse(runCliAf(ws, ["status", "--board"], { human: false }).stdout) as {
        runs: Array<{ run: string; actions?: Array<{ op: string; argv?: string[] }> }>;
      };
      const approveArgv = boardS2.runs
        .find((r) => r.run === s2Run)
        ?.actions?.find((a) => a.op === "approve")?.argv;
      expect(approveArgv).toBeTruthy();
      callA(approveArgv ?? []);
      driveRunToDone(ws, s2Run);
      writeFileSync(join(ws.repo, "README.md"), "# conformance\n");

      const s3Run = parseStartRunId(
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
          "--spec",
          ws.specFile,
          "--profile",
          "fixture",
          "Implement S3",
        ]).stdout,
      );
      callA(["abort", "--run", s3Run]);

      const s4Run = parseStartRunId(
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
          "--spec",
          ws.specFile,
          "--profile",
          "fixture",
          "Implement S4",
        ]).stdout,
      );
      callA(["pause", "--run", s4Run]);
      callA(["resume", "--run", s4Run]);
      driveRunToDone(ws, s4Run);

      const s5Run = parseStartRunId(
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
          "--spec",
          ws.specFile,
          "--profile",
          "fixture",
          "Implement S5",
        ]).stdout,
      );
      callA(["hold", "--pause"]);
      callA(["hold", "--clear"]);
      driveRunToDone(ws, s5Run);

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
        let expectedWrites = 0;
        const addRes = await h.api("POST", "/af/project-add", { path: ws.repo });
        expect(addRes.status).toBe(200);
        expectedWrites += 1;
        await h.server.projector?.refresh();
        const stateAfterAdd = (await h.api("GET", "/af/state")).body as {
          projects: Array<{ id: string }>;
        };
        const projectId = stateAfterAdd.projects[0]?.id ?? "";
        expect(projectId).toBeTruthy();

        const postOp = async (op: string, body: Record<string, unknown>) => {
          const res = await h.api("POST", `/af/${op}`, body);
          expect(res.status, `POST /af/${op} failed: ${JSON.stringify(res.body)}`).toBe(200);
          expectedWrites += 1;
          await h.server.projector?.refresh();
          return res;
        };

        const startCard = async (card: string, requestId: string, title: string, task: string) => {
          await postOp("start", {
            project: projectId,
            card,
            request_id: requestId,
            title,
            provider: "claude",
            composition: "core-stage1",
            spec: ws.specFile,
            profile: "fixture",
            task,
          });
          const row = await waitForRunInState(h, `card:${card}`, {
            dataDir,
            expectedWriteCount: expectedWrites,
          });
          return row.run;
        };

        const s0Run = await startCard("c-s0", reqIds.s0, "Scenario S0", "Implement S0");
        driveRunToDone(ws, s0Run);
        await h.server.projector?.refresh();

        await startCard("c-s1", reqIds.s1, "Scenario S1", "Implement S1");
        await postOp("abort", { project: projectId, card: "c-s1" });

        const s2Run = await startCard("c-s2", reqIds.s2, "Scenario S2", "Implement S2");
        writeFileSync(join(ws.repo, "README.md"), "# conformance drift\n");
        expect(runCliAf(ws, ["continue", "--run", s2Run], { human: false }).code).toBe(2);
        await h.server.projector?.refresh();
        const stateS2 = (await h.api("GET", "/af/state")).body as {
          runs: Array<{
            run: string;
            actions?: Array<{ op: string; label?: string; argv?: string[] }>;
          }>;
        };
        const s2Actions = stateS2.runs.find((r) => r.run === s2Run)?.actions ?? [];
        const approveIdx = s2Actions.findIndex((a) => a.op === "approve");
        const approveAction = approveIdx >= 0 ? s2Actions[approveIdx] : undefined;
        expect(approveAction).toBeTruthy();
        await postOp("act", {
          project: projectId,
          run: s2Run,
          op: "approve",
          index: approveIdx,
          action_key: afActionKey(approveAction ?? { op: "approve" }),
        });
        driveRunToDone(ws, s2Run);
        writeFileSync(join(ws.repo, "README.md"), "# conformance\n");
        await h.server.projector?.refresh();

        const s3Run = await startCard("c-s3", reqIds.s3, "Scenario S3", "Implement S3");
        await postOp("abort-run", { project: projectId, run: s3Run });

        const s4Run = await startCard("c-s4", reqIds.s4, "Scenario S4", "Implement S4");
        await postOp("pause", { project: projectId, run: s4Run });
        await postOp("resume", { project: projectId, run: s4Run });
        driveRunToDone(ws, s4Run);
        await h.server.projector?.refresh();

        const s5Run = await startCard("c-s5", reqIds.s5, "Scenario S5", "Implement S5");
        await postOp("hold", { project: projectId, mode: "pause" });
        await postOp("hold", { project: projectId, mode: "clear" });
        driveRunToDone(ws, s5Run);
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
  }, 90_000);

  it("E-3 (R-5) & E-4 (R-4): survives total DB wipe with identical projection dump and attach-loop reattach, and CLI finishes S0 after server+runner stop", async () => {
    const ws = resetDeterministicWorkspace(baseDetRoot, { initScope: true });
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
      spec: ws.specFile,
      profile: "fixture",
      task: "Persist in ledger only",
    });
    const wipeRun = await waitForRunInState(h1, "card:c-wipe", {
      dataDir,
      expectedWriteCount: 2,
    });
    const wipeRunId = wipeRun.run;
    expect(wipeRunId).toBeTruthy();
    const dumpBefore = h1.server.services.projectionDb.dumpSnapshot();

    await h1.close();
    handles.pop();

    const dbFile = homePaths(dataDir).db;
    rmSync(dbFile, { force: true });
    rmSync(`${dbFile}-wal`, { force: true });
    rmSync(`${dbFile}-shm`, { force: true });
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

    const startedScopes: Array<{
      run: string;
      statusFile: string;
      sessionId: string;
    }> = [];
    const hostedSessionIds = new Set<string>();
    const reattachRunner = {
      isConnected: () => true,
      runnerId: () => "e3-reattach-runner",
      providers: () => [
        {
          id: "claude",
          displayName: "Claude",
          capabilities: { resume: true, vendorHistory: false },
        },
      ],
      mcpProxyUrl: () => `${h2.server.url}/mcp`,
      waitForConnection: async () => true,
      request: (async (command: RunnerCommandOf<RunnerCommandName>) => {
        if (command.name === "runner.status") {
          return {
            draining: false,
            sessions: Array.from(hostedSessionIds).map((id) => ({ sessionId: id })),
          };
        }
        if (command.name === "session.start") {
          const scope = command.options.afScope;
          if (scope) {
            const wrapped = wrapCommand(
              {
                run: scope.run ?? "",
                task: scope.task ?? "work",
                attempt: scope.attempt,
                statusFile: scope.statusFile,
                afPath: ws.afPath,
              },
              "/bin/sh",
              ["-c", "true"],
              ws.afPath,
            );
            const execRes = spawnSync(wrapped.command, wrapped.args, {
              cwd: ws.repo,
              encoding: "utf8",
              env: {
                ...process.env,
                ...ws.detEnv,
                AGENT_FLOW_STATE_ROOT: ws.state,
                HOME: ws.home,
              },
            });
            expect(execRes.status, execRes.stderr).toBe(0);
            startedScopes.push({
              run: scope.run ?? "",
              statusFile: scope.statusFile,
              sessionId: command.sessionId,
            });
          }
          hostedSessionIds.add(command.sessionId);
          return { resumeToken: `resume-${command.sessionId}` };
        }
        return {};
      }) as RunnerPort["request"],
    } as unknown as RunnerPort;

    const statusDir = join(ws.home, "e3-attach-status");
    mkdirSync(statusDir, { recursive: true });
    const reattachTokens = new McpTokenStore(h2.server.services.db);
    const reattachLauncher = new SessionLauncher({
      repo: h2.server.services.sessionRepo,
      projects: h2.server.services.projects,
      runner: reattachRunner,
      inbox: h2.server.services.inbox,
      home: dataDir,
      worktreesDir: join(dataDir, "wt"),
      orchestratorDir: join(dataDir, "orchestrator"),
      tokens: reattachTokens,
    });
    const reattachLoop = new AfAttachLoop(
      {
        db: h2.server.services.projectionDb,
        invoker: h2.invoker,
        runner: reattachRunner,
        tokens: reattachTokens,
        launcher: reattachLauncher,
        repo: h2.server.services.sessionRepo,
        stateRoot: ws.state,
      },
      { lockedAfPath: ws.afPath, statusDir },
    );
    const tickRes = await reattachLoop.tick();
    expect(tickRes.attachedCardKeys).toContain(`${projectId}:card:c-wipe`);
    expect(startedScopes.length).toBe(1);
    expect(startedScopes[0]?.run).toBe(wipeRunId);
    expect(readScopeStatus(startedScopes[0]?.statusFile ?? "")).toMatchObject({
      scope: "admitted",
    });
    const rebuiltSessions = h2.server.services.sessionRepo.list();
    expect(rebuiltSessions.some((s) => s.af_run === wipeRunId)).toBe(true);

    await h2.close();
    handles.pop();

    driveRunToDone(ws, wipeRunId);
    const boardAfter = JSON.parse(runCliAf(ws, ["status", "--board"]).stdout) as {
      runs: Array<{ run: string; desired: string; card_state: string }>;
    };
    expect(boardAfter.runs.find((r) => r.run === wipeRunId)).toMatchObject({
      run: wipeRunId,
      desired: "done",
      card_state: "READY_TO_MERGE",
    });
  }, 60_000);

  it("E-5, E-6, E-7 & M1-6: boundary lint + schema guard + read-only ledger proof, GUI login-shell env + in-leaf PATH/sha256 parity, legacy route guards, and gates_model", async () => {
    const lintRes = spawnSync(
      process.execPath,
      [join(repoRoot, "app/scripts/lint-af-boundaries.mjs")],
      {
        cwd: join(repoRoot, "app"),
        encoding: "utf8",
      },
    );
    expect(lintRes.status, lintRes.stderr).toBe(0);

    const modelDir = join(repoRoot, "design/model");
    const prebuiltGates = join(modelDir, "target/release/gates_model");
    const gatesRes = existsSync(prebuiltGates)
      ? spawnSync(prebuiltGates, [], {
          cwd: modelDir,
          encoding: "utf8",
          timeout: 120_000,
        })
      : spawnSync(
          "cargo",
          [
            "run",
            "--release",
            "--quiet",
            "--manifest-path",
            join(modelDir, "Cargo.toml"),
            "--bin",
            "gates_model",
          ],
          {
            cwd: modelDir,
            encoding: "utf8",
            timeout: 120_000,
          },
        );
    expect(gatesRes.status, gatesRes.stderr).toBe(0);
    const expectedGates = readFileSync(join(repoRoot, "design/model/gates_output.txt"), "utf8");
    expect(gatesRes.stdout).toBe(expectedGates);

    const customBinDir = join(baseDetRoot, "pinned-bin");
    const nodeDir = dirname(process.execPath);
    const gitBin = spawnSync("/bin/sh", ["-c", "command -v git"], {
      encoding: "utf8",
    }).stdout.trim();
    const gitDir = dirname(gitBin || "/usr/bin/git");
    const pinnedPath = Array.from(
      new Set([customBinDir, nodeDir, gitDir, "/usr/bin", "/bin"]),
    ).join(":");
    const ws = resetDeterministicWorkspace(baseDetRoot, {
      pinnedPathEnv: pinnedPath,
      initScope: true,
    });
    mkdirSync(customBinDir, { recursive: true });
    writeFileSync(join(customBinDir, "my-pinned-tool"), "#!/bin/sh\necho pinned\n", {
      mode: 0o755,
    });

    const cliStateRootJson = JSON.parse(runCliAf(ws, ["state-root"]).stdout) as {
      resolved: string;
      source: string;
    };
    expect(cliStateRootJson.resolved).toBe(ws.state);

    const fakeLoginShell = join(ws.home, "fake-login-shell.sh");
    writeFileSync(
      fakeLoginShell,
      [
        "#!/bin/sh",
        `export AGENT_FLOW_STATE_ROOT='${ws.state}'`,
        `export PATH='${nodeDir}:/usr/bin:/bin'`,
        'while [ "$#" -gt 0 ]; do',
        '  if [ "$1" = "-c" ]; then',
        "    shift",
        '    exec /bin/sh -c "$1"',
        "  fi",
        "  shift",
        "done",
        "exit 1",
        "",
      ].join("\n"),
      { mode: 0o755 },
    );

    const guiDataDir = join(ws.home, "gui-data");
    const h = await startDesktopPathB(ws, {
      dataDir: guiDataDir,
      omitProcessStateRoot: true,
      bootstrapAfPath: ws.afPath,
      invokerEnv: {
        HOME: ws.home,
        PATH: `${nodeDir}:/usr/bin:/bin`,
        SHELL: fakeLoginShell,
        ...ws.detEnv,
      },
    });
    handles.push(h);

    const resolvedViaLoginShell = await h.invoker.resolveStateRoot();
    expect(resolvedViaLoginShell).toBe(cliStateRootJson.resolved);

    const dbCheck = new DatabaseSync(homePaths(guiDataDir).db, { readOnly: true });
    try {
      const tables = dbCheck
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
        .all() as Array<{ name: string }>;
      expect(tables.length).toBeGreaterThan(0);
      const schemaViolations: string[] = [];
      for (const t of tables) {
        const tableLower = t.name.toLowerCase();
        for (const token of FORBIDDEN_SCHEMA_TOKENS) {
          if (tableLower.includes(token)) {
            schemaViolations.push(`table:${t.name}:${token}`);
          }
        }
        const cols = dbCheck.prepare(`PRAGMA table_info("${t.name}")`).all() as Array<{
          name: string;
        }>;
        for (const c of cols) {
          const colLower = c.name.toLowerCase();
          if (t.name === "automation_schedules" && c.name === "paused") continue;
          for (const token of FORBIDDEN_SCHEMA_TOKENS) {
            if (colLower.includes(token)) {
              schemaViolations.push(`col:${t.name}.${c.name}:${token}`);
            }
          }
        }
      }
      expect(schemaViolations).toEqual([]);
    } finally {
      dbCheck.close();
    }

    await h.api("POST", "/af/project-add", { path: ws.repo });
    await h.server.projector?.refresh();
    const state = (await h.api("GET", "/af/state")).body as {
      state_root: string;
      projects: Array<{ id: string; kit?: { digest?: string } }>;
    };
    expect(state.state_root).toBe(cliStateRootJson.resolved);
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
    const e6Run = await waitForRunInState(h, "card:c-e6", {
      dataDir: guiDataDir,
      expectedWriteCount: 2,
    });
    expect(e6Run.run).toBeTruthy();
    expect(e6Run.worktree).toBeTruthy();
    const e6RunId = e6Run.run;
    const runWorktree = e6Run.worktree ?? "";
    const e6Task = e6Run.attempt?.task ?? "t1";

    const probeScript = 'printf "%s\\n%s\\n%s\\n" "$(command -v node)" "$(command -v git)" "$PATH"';
    const statusFileA = join(ws.home, "scope-status-a.json");
    const leafProbeA = runCliAf(
      ws,
      [
        "scope",
        "exec",
        "--run",
        e6RunId,
        "--role",
        "worker",
        "--task",
        e6Task,
        "--attempt",
        "1",
        "--status-file",
        statusFileA,
        "--",
        "/bin/sh",
        "-c",
        probeScript,
      ],
      {
        human: false,
        env: {
          AGENT_FLOW_STATE_ROOT: ws.state,
          HOME: ws.home,
          PATH: `${nodeDir}:/usr/bin:/bin`,
        },
      },
    );
    expect(leafProbeA.code, leafProbeA.stderr).toBe(0);

    const leafBoardA = runCliAf(
      ws,
      [
        "scope",
        "exec",
        "--run",
        e6RunId,
        "--role",
        "worker",
        "--task",
        e6Task,
        "--attempt",
        "1",
        "--status-file",
        join(ws.home, "scope-board-a.json"),
        "--",
        ws.afPath,
        "status",
        "--board",
      ],
      { human: false },
    );
    expect(leafBoardA.code, leafBoardA.stderr).toBe(0);
    const leafShaA = (JSON.parse(leafBoardA.stdout) as { self: { sha256: string } }).self.sha256;
    expect(leafShaA).toBe(ws.afSha);

    const statusFileB = join(ws.home, "scope-status-b.json");
    const wrappedProbe = wrapCommand(
      { run: e6RunId, task: e6Task, attempt: 1, statusFile: statusFileB, afPath: ws.afPath },
      "/bin/sh",
      ["-c", probeScript],
      ws.afPath,
    );
    const workerPathRes = spawnSync(wrappedProbe.command, wrappedProbe.args, {
      cwd: ws.repo,
      encoding: "utf8",
      env: {
        AGENT_FLOW_STATE_ROOT: ws.state,
        HOME: ws.home,
        PATH: `/nonexistent-changed-host-path:${nodeDir}:/usr/bin:/bin`,
      },
    });
    expect(workerPathRes.status, workerPathRes.stderr).toBe(0);
    expect(workerPathRes.stdout).toBe(leafProbeA.stdout);
    expect(workerPathRes.stdout).toContain(customBinDir);
    expect(workerPathRes.stdout).not.toContain("/nonexistent-changed-host-path");
    expect(existsSync(statusFileB)).toBe(true);

    const wrappedBoard = wrapCommand(
      {
        run: e6RunId,
        task: e6Task,
        attempt: 1,
        statusFile: join(ws.home, "scope-board-b.json"),
        afPath: ws.afPath,
      },
      ws.afPath,
      ["status", "--board"],
      ws.afPath,
    );
    const leafBoardB = spawnSync(wrappedBoard.command, wrappedBoard.args, {
      cwd: ws.repo,
      encoding: "utf8",
      env: {
        AGENT_FLOW_STATE_ROOT: ws.state,
        HOME: ws.home,
        PATH: `/nonexistent-changed-host-path:${nodeDir}:/usr/bin:/bin`,
      },
    });
    expect(leafBoardB.status, leafBoardB.stderr).toBe(0);
    const leafShaB = (JSON.parse(leafBoardB.stdout) as { self: { sha256: string } }).self.sha256;
    expect(leafShaB).toBe(leafShaA);

    const directSessionRes = await h.api("POST", "/sessions", {
      projectId,
      workspace: { mode: "existing", path: runWorktree },
      provider: "fake",
      input: { text: "bypass gate", attachments: [] },
    });
    expect(directSessionRes.status).toBe(409);

    const afInboxId = `af:${projectId}:card:c-e6:${e6RunId}:approval`;
    const resolveAfRes = await h.api("POST", `/inbox/${encodeURIComponent(afInboxId)}/resolve`, {
      action: "approve",
    });
    expect(resolveAfRes.status).toBe(409);

    await h.close();
    handles.pop();

    const repoAfRoot = join(ws.repo, ".git", "agent-flow");
    setTreeMode(repoAfRoot, 0o555, 0o444);
    setTreeMode(ws.state, 0o555, 0o444);
    try {
      const roDataDir = join(ws.home, "ro-data");
      const hRo = await startDesktopPathB(ws, { dataDir: roDataDir });
      handles.push(hRo);
      await hRo.server.projector?.refresh();
      const roState = await hRo.api("GET", "/af/state");
      expect(roState.status).toBe(200);
      const roBody = roState.body as {
        cards: Array<{ key: string }>;
        runs: Array<{ run: string }>;
      };
      expect(roBody.cards.some((c) => c.key === "card:c-e6")).toBe(true);
      expect(roBody.runs.some((r) => r.run === e6RunId)).toBe(true);
      const roSnap = await hRo.api("GET", "/snapshot");
      expect(roSnap.status).toBe(200);
    } finally {
      restoreTreeWritable(ws.state);
      restoreTreeWritable(repoAfRoot);
    }
  }, 60_000);
});
