import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { homePaths } from "../../src/paths";
import {
  type DesktopPathBHandle,
  driveRunToDone,
  initGitRepo,
  parseStartRunId,
  readAfCallsLog,
  relativeLedgerDiff,
  resetDeterministicWorkspace,
  runCliAf,
  snapshotLedgers,
  startDesktopPathB,
  stripSelfFromBoard,
  waitForRunInState,
} from "./conformance/harness";

const baseDetRoot = join(tmpdir(), `afdesk-c9-e8-e12-${process.pid}`);

describe("M1 C9 conformance E-8 through E-12 (mixed CLI/app, projects, and kit)", () => {
  const handles: DesktopPathBHandle[] = [];

  afterEach(async () => {
    while (handles.length > 0) {
      await handles.pop()?.close();
    }
    rmSync(baseDetRoot, { recursive: true, force: true });
  });

  it("E-8 & X44: App start -> Terminal afx abort produces byte-identical ledgers, matching board, CANCELLED card, and zero run_failed", async () => {
    const reqId = "00000000-0000-4000-8000-000000000081";

    const wsA = resetDeterministicWorkspace(baseDetRoot);
    expect(runCliAf(wsA, ["project", "add", wsA.repo], { cwd: wsA.home }).code).toBe(0);
    expect(
      runCliAf(wsA, [
        "start",
        "--request-id",
        reqId,
        "--origin",
        "card:c-e8",
        "--host",
        wsA.hostId,
        "--title",
        "Mixed abort",
        "--provider",
        "claude",
        "--composition",
        "core-stage1",
        "Task E8",
      ]).code,
    ).toBe(0);
    expect(runCliAf(wsA, ["abort", "--origin", "card:c-e8"]).code).toBe(0);
    const ledgersA = snapshotLedgers(wsA);
    const boardA = stripSelfFromBoard(
      JSON.parse(runCliAf(wsA, ["status", "--all", "--board"]).stdout),
    );

    const wsMixed = resetDeterministicWorkspace(baseDetRoot);
    const mixedDataDir = join(wsMixed.home, "data");
    const h = await startDesktopPathB(wsMixed, { dataDir: mixedDataDir });
    handles.push(h);

    expect((await h.api("POST", "/af/project-add", { path: wsMixed.repo })).status).toBe(200);
    await h.server.projector?.refresh();
    const state = (await h.api("GET", "/af/state")).body as {
      projects: Array<{ id: string }>;
    };
    const projectId = state.projects[0]?.id ?? "";

    expect(
      (
        await h.api("POST", "/af/start", {
          project: projectId,
          card: "c-e8",
          request_id: reqId,
          title: "Mixed abort",
          provider: "claude",
          composition: "core-stage1",
          task: "Task E8",
        })
      ).status,
    ).toBe(200);
    await waitForRunInState(h, "card:c-e8", { dataDir: mixedDataDir, expectedWriteCount: 2 });

    expect(runCliAf(wsMixed, ["abort", "--origin", "card:c-e8"]).code).toBe(0);
    await h.server.projector?.refresh();

    const ledgersMixed = snapshotLedgers(wsMixed);
    const boardMixed = stripSelfFromBoard(
      JSON.parse(runCliAf(wsMixed, ["status", "--all", "--board"]).stdout),
    );
    expect(ledgersA.size).toBeGreaterThanOrEqual(3);
    expect(relativeLedgerDiff(ledgersA, ledgersMixed)).toEqual([]);
    expect(boardMixed).toEqual(boardA);

    const snap = (await h.api("GET", "/snapshot")).body as {
      inbox: Array<{ kind: string }>;
      sessions: Array<{ status: string }>;
      af: { cards: Array<{ key: string; card_state: string }> };
    };
    expect(snap.af.cards.find((c) => c.key === "card:c-e8")?.card_state).toBe("CANCELLED");
    expect(snap.inbox.filter((i) => i.kind === "run_failed")).toEqual([]);
    expect(snap.sessions.filter((s) => s.status === "failed")).toEqual([]);
  }, 60_000);

  it("E-9: Terminal originless start -> App pause -> Terminal resume -> done produces byte-identical ledgers and exact card_state progression", async () => {
    const wsA = resetDeterministicWorkspace(baseDetRoot);
    expect(runCliAf(wsA, ["project", "add", wsA.repo], { cwd: wsA.home }).code).toBe(0);
    const startA = runCliAf(wsA, [
      "start",
      "--provider",
      "claude",
      "--composition",
      "core-stage1",
      "--spec",
      wsA.specFile,
      "--profile",
      "fixture",
    ]);
    expect(startA.code, startA.stderr).toBe(0);
    const runA = parseStartRunId(startA.stdout);
    expect(runCliAf(wsA, ["pause", "--run", runA]).code).toBe(0);
    expect(runCliAf(wsA, ["resume", "--run", runA]).code).toBe(0);
    driveRunToDone(wsA, runA);
    const ledgersA = snapshotLedgers(wsA);
    const boardA = stripSelfFromBoard(
      JSON.parse(runCliAf(wsA, ["status", "--all", "--board"]).stdout),
    );

    const wsMixed = resetDeterministicWorkspace(baseDetRoot);
    const h = await startDesktopPathB(wsMixed);
    handles.push(h);

    expect(runCliAf(wsMixed, ["project", "add", wsMixed.repo], { cwd: wsMixed.home }).code).toBe(0);
    const startMixed = runCliAf(wsMixed, [
      "start",
      "--provider",
      "claude",
      "--composition",
      "core-stage1",
      "--spec",
      wsMixed.specFile,
      "--profile",
      "fixture",
    ]);
    expect(startMixed.code, startMixed.stderr).toBe(0);
    const runMixed = parseStartRunId(startMixed.stdout);
    expect(runMixed).toBe(runA);
    await h.server.projector?.refresh();

    const cardKey = `run:${runMixed}`;
    const readCardState = async () => {
      const s = (await h.api("GET", "/af/state")).body as {
        projects: Array<{ id: string }>;
        cards: Array<{ key: string; card_state: string }>;
      };
      return {
        projectId: s.projects[0]?.id ?? "",
        state: s.cards.find((c) => c.key === cardKey)?.card_state,
      };
    };

    const initial = await readCardState();
    expect(initial.state).toBe("IDLE");

    expect(
      (await h.api("POST", "/af/pause", { project: initial.projectId, run: runMixed })).status,
    ).toBe(200);
    await h.server.projector?.refresh();
    expect((await readCardState()).state).toBe("PAUSED");

    expect(runCliAf(wsMixed, ["resume", "--run", runMixed]).code).toBe(0);
    await h.server.projector?.refresh();
    expect((await readCardState()).state).toBe("IDLE");

    driveRunToDone(wsMixed, runMixed);
    await h.server.projector?.refresh();
    expect((await readCardState()).state).toBe("READY_TO_MERGE");

    const ledgersMixed = snapshotLedgers(wsMixed);
    const boardMixed = stripSelfFromBoard(
      JSON.parse(runCliAf(wsMixed, ["status", "--all", "--board"]).stdout),
    );
    expect(ledgersA.size).toBeGreaterThanOrEqual(2);
    expect(relativeLedgerDiff(ledgersA, ledgersMixed)).toEqual([]);
    expect(boardMixed).toEqual(boardA);
  }, 60_000);

  it("E-10: Offline terminal progress across 2 repos matches app first snapshot with empty DBs and blocks attach on paused/held/cancelled", async () => {
    const ws = resetDeterministicWorkspace(baseDetRoot);
    expect(runCliAf(ws, ["project", "add", ws.repo], { cwd: ws.home }).code).toBe(0);
    expect(runCliAf(ws, ["project", "add", ws.repo2], { cwd: ws.home }).code).toBe(0);

    const startPaused = runCliAf(
      ws,
      [
        "start",
        "--request-id",
        "00000000-0000-4000-8000-000000000101",
        "--origin",
        "card:c-paused",
        "--host",
        ws.hostId,
        "--title",
        "Paused card",
        "--provider",
        "claude",
        "--composition",
        "core-stage1",
        "Paused task",
      ],
      { cwd: ws.repo },
    );
    expect(startPaused.code, startPaused.stderr).toBe(0);
    const pausedRunId = parseStartRunId(startPaused.stdout);
    expect(runCliAf(ws, ["pause", "--run", pausedRunId], { cwd: ws.repo }).code).toBe(0);

    expect(
      runCliAf(
        ws,
        [
          "start",
          "--request-id",
          "00000000-0000-4000-8000-000000000102",
          "--origin",
          "card:c-cancelled",
          "--host",
          ws.hostId,
          "--title",
          "Cancelled card",
          "--provider",
          "claude",
          "--composition",
          "core-stage1",
          "Cancelled task",
        ],
        { cwd: ws.repo },
      ).code,
    ).toBe(0);
    expect(runCliAf(ws, ["abort", "--origin", "card:c-cancelled"], { cwd: ws.repo }).code).toBe(0);

    expect(
      runCliAf(
        ws,
        [
          "start",
          "--request-id",
          "00000000-0000-4000-8000-000000000103",
          "--origin",
          "card:c-held",
          "--host",
          ws.hostId,
          "--title",
          "Held card",
          "--provider",
          "claude",
          "--composition",
          "core-stage1",
          "Held task",
        ],
        { cwd: ws.repo2 },
      ).code,
    ).toBe(0);
    expect(runCliAf(ws, ["hold", "--pause"], { cwd: ws.repo2 }).code).toBe(0);

    const cliBoard = JSON.parse(runCliAf(ws, ["status", "--all", "--board"]).stdout) as {
      projects: Array<{
        id: string;
        path: string;
        board: { cards: Array<{ key: string; card_state: string }> };
      }>;
    };

    const h = await startDesktopPathB(ws);
    handles.push(h);
    await h.server.projector?.refresh();

    const snap = (await h.api("GET", "/snapshot")).body as {
      sessions: Array<{ af_run?: string | null }>;
      af: {
        projects: Array<{
          id: string;
          path: string;
          hold: { mode: string } | null;
          cards: Array<{ key: string; card_state: string }>;
        }>;
      };
    };

    expect(snap.af.projects.map((p) => ({ id: p.id, path: p.path }))).toEqual(
      cliBoard.projects.map((p) => ({ id: p.id, path: p.path })),
    );
    const snapRepo1 = snap.af.projects.find((p) => p.path === ws.repo);
    const cliRepo1 = cliBoard.projects.find((p) => p.path === ws.repo);
    expect(snapRepo1?.cards.map((c) => [c.key, c.card_state])).toEqual(
      cliRepo1?.board.cards.map((c) => [c.key, c.card_state]),
    );
    const snapRepo2 = snap.af.projects.find((p) => p.path === ws.repo2);
    expect(snapRepo2?.hold?.mode).toBe("pause");
    expect(snap.sessions.filter((s) => Boolean(s.af_run))).toEqual([]);
  }, 60_000);

  it("E-11: project add/list/auto-register/order/--project and Path B abort byte parity/project_busy remove refusal", async () => {
    const reqId = "00000000-0000-4000-8000-000000000111";

    const wsDirect = resetDeterministicWorkspace(baseDetRoot);
    expect(runCliAf(wsDirect, ["project", "add", wsDirect.repo], { cwd: wsDirect.home }).code).toBe(
      0,
    );
    expect(
      runCliAf(wsDirect, [
        "start",
        "--request-id",
        reqId,
        "--origin",
        "card:c-e11",
        "--host",
        wsDirect.hostId,
        "--title",
        "E11 project flag",
        "--provider",
        "claude",
        "--composition",
        "core-stage1",
        "Task E11",
      ]).code,
    ).toBe(0);
    expect(runCliAf(wsDirect, ["abort", "--origin", "card:c-e11"]).code).toBe(0);
    const ledgersDirect = snapshotLedgers(wsDirect);

    const wsFlag = resetDeterministicWorkspace(baseDetRoot);
    const addOut = JSON.parse(
      runCliAf(wsFlag, ["project", "add", wsFlag.repo], { cwd: wsFlag.home }).stdout,
    ) as { project: { id: string } };
    expect(
      runCliAf(
        wsFlag,
        [
          "start",
          "--project",
          addOut.project.id,
          "--request-id",
          reqId,
          "--origin",
          "card:c-e11",
          "--host",
          wsFlag.hostId,
          "--title",
          "E11 project flag",
          "--provider",
          "claude",
          "--composition",
          "core-stage1",
          "Task E11",
        ],
        { cwd: wsFlag.home },
      ).code,
    ).toBe(0);
    expect(
      runCliAf(wsFlag, ["abort", "--project", addOut.project.id, "--origin", "card:c-e11"], {
        cwd: wsFlag.home,
      }).code,
    ).toBe(0);
    expect(ledgersDirect.size).toBeGreaterThanOrEqual(3);
    expect(relativeLedgerDiff(ledgersDirect, snapshotLedgers(wsFlag))).toEqual([]);

    const wsPathB = resetDeterministicWorkspace(baseDetRoot);
    const pathBDataDir = join(wsPathB.home, "data");
    const hB = await startDesktopPathB(wsPathB, { dataDir: pathBDataDir });
    handles.push(hB);
    expect((await hB.api("POST", "/af/project-add", { path: wsPathB.repo })).status).toBe(200);
    await hB.server.projector?.refresh();
    const stateB = (await hB.api("GET", "/af/state")).body as {
      projects: Array<{ id: string }>;
    };
    const pathBProjectId = stateB.projects[0]?.id ?? "";
    expect(
      (
        await hB.api("POST", "/af/start", {
          project: pathBProjectId,
          card: "c-e11",
          request_id: reqId,
          title: "E11 project flag",
          provider: "claude",
          composition: "core-stage1",
          task: "Task E11",
        })
      ).status,
    ).toBe(200);
    await waitForRunInState(hB, "card:c-e11", { dataDir: pathBDataDir, expectedWriteCount: 2 });
    expect(
      (await hB.api("POST", "/af/abort", { project: pathBProjectId, card: "c-e11" })).status,
    ).toBe(200);
    await hB.server.projector?.refresh();
    expect(relativeLedgerDiff(ledgersDirect, snapshotLedgers(wsPathB))).toEqual([]);
    await hB.close();
    handles.pop();

    const wsApp = resetDeterministicWorkspace(baseDetRoot);
    const appDataDir = join(wsApp.home, "data");
    const h = await startDesktopPathB(wsApp, { dataDir: appDataDir });
    handles.push(h);

    expect(runCliAf(wsApp, ["project", "add", wsApp.repo], { cwd: wsApp.home }).code).toBe(0);
    await h.server.projector?.refresh();

    expect((await h.api("POST", "/af/project-add", { path: wsApp.repo2 })).status).toBe(200);
    await h.server.projector?.refresh();

    const repo3 = join(wsApp.root, "repo3");
    initGitRepo(repo3);
    const autoStart = runCliAf(
      wsApp,
      ["start", "--provider", "claude", "--composition", "core-stage1"],
      {
        cwd: repo3,
      },
    );
    expect(autoStart.code, autoStart.stderr).toBe(0);
    const autoRunId = parseStartRunId(autoStart.stdout);
    await h.server.projector?.refresh();

    const cliList = JSON.parse(runCliAf(wsApp, ["project", "list"]).stdout) as {
      projects: Array<{ id: string; path: string }>;
    };
    const appState = (await h.api("GET", "/af/state")).body as {
      projects: Array<{ id: string; path: string }>;
      cards: Array<{ key: string; project_id?: string }>;
    };
    expect(appState.projects.map((p) => ({ id: p.id, path: p.path }))).toEqual(
      cliList.projects.map((p) => ({ id: p.id, path: p.path })),
    );
    expect(appState.projects.some((p) => p.path === repo3)).toBe(true);
    expect(appState.cards.some((c) => c.key === `run:${autoRunId}`)).toBe(true);

    const p1Id = appState.projects[0]?.id ?? "";
    expect(
      (
        await h.api("POST", "/af/start", {
          project: p1Id,
          card: "c-busy",
          request_id: "00000000-0000-4000-8000-000000000112",
          title: "Busy run",
          provider: "claude",
          composition: "core-stage1",
          task: "Keep project busy",
        })
      ).status,
    ).toBe(200);
    await waitForRunInState(h, "card:c-busy", { dataDir: appDataDir, expectedWriteCount: 2 });

    const cliRemoveBusy = runCliAf(wsApp, ["project", "remove", p1Id], { cwd: wsApp.home });
    expect(cliRemoveBusy.code).toBe(2);
    expect(cliRemoveBusy.stderr).toContain("project_busy");

    const appRemoveBusy = await h.api("POST", "/af/project-remove", { id: p1Id });
    expect(appRemoveBusy.status).toBe(200);
    expect(appRemoveBusy.body).toMatchObject({ code: 2 });
    expect((appRemoveBusy.body as { stderr: string }).stderr).toContain("project_busy");
  }, 60_000);

  it("E-12: kit auto-install in one call, differs_from_machine visibility, and exit 78 kit_upgrade_blocked while abort remains allowed", async () => {
    const wsCli = resetDeterministicWorkspace(baseDetRoot);
    const cliAdd = JSON.parse(
      runCliAf(wsCli, ["project", "add", wsCli.repo], { cwd: wsCli.home }).stdout,
    ) as { kit: { action: string; digest: string } };
    expect(cliAdd.kit.action).toBe("installed");

    const wsApp = resetDeterministicWorkspace(baseDetRoot);
    const dataDir = join(wsApp.home, "data");
    const h = await startDesktopPathB(wsApp, { dataDir });
    handles.push(h);

    const beforeWrites = readAfCallsLog(dataDir).filter((c) => c.kind === "write").length;
    const appAdd = await h.api("POST", "/af/project-add", { path: wsApp.repo });
    expect(appAdd.status).toBe(200);
    const afterWrites = readAfCallsLog(dataDir).filter((c) => c.kind === "write").length;
    expect(afterWrites - beforeWrites).toBe(1);
    const addStdout = JSON.parse((appAdd.body as { stdout: string }).stdout) as {
      project: { id: string };
      kit: { action: string; digest: string };
    };
    expect(addStdout.kit.action).toBe("installed");
    expect(addStdout.kit.digest).toBe(cliAdd.kit.digest);

    const liveMode = Boolean(process.env.AF_SEAM_BIN);
    const oldAfBin = process.env.AF_OLD_BIN;
    const otherAfBin = process.env.AF_OTHER_BIN;

    if (!liveMode || oldAfBin) {
      let legacyRunId = "run-legacy";
      if (liveMode && oldAfBin) {
        expect(
          runCliAf(wsApp, ["install", "--ci"], {
            cwd: wsApp.repo2,
            binPath: oldAfBin,
            human: false,
          }).code,
        ).toBe(0);
        const oldStart = runCliAf(wsApp, ["start", "--composition", "core-stage1"], {
          cwd: wsApp.repo2,
          binPath: oldAfBin,
          human: false,
        });
        expect(oldStart.code, oldStart.stderr).toBe(0);
        legacyRunId = parseStartRunId(oldStart.stdout);
      } else {
        const oldAfDir = join(wsApp.repo2, ".git", "agent-flow");
        mkdirSync(join(oldAfDir, "kit"), { recursive: true });
        mkdirSync(join(oldAfDir, "runs", "run-legacy"), { recursive: true });
        writeFileSync(
          join(oldAfDir, "kit", "kit.json"),
          JSON.stringify({ version: "0.1.0-old", digest: "old-digest-000", capabilities: [] }),
        );
        writeFileSync(
          join(oldAfDir, "runs", "run-legacy", "ledger.jsonl"),
          `${JSON.stringify({
            seq: 1,
            ts: "2023-11-14T22:13:20Z",
            prev: "0".repeat(64),
            type: "run.genesis",
            run: "run-legacy",
            origin: null,
            request_id: null,
            title: "Legacy run",
            provider: "claude",
            host: null,
            composition: "core-stage1",
            task: "Legacy",
            worktree: wsApp.repo2,
            by: "human",
          })}\n`,
        );
      }

      const cliBlocked = runCliAf(wsApp, ["project", "add", wsApp.repo2], { cwd: wsApp.home });
      expect(cliBlocked.code).toBe(78);
      expect(cliBlocked.stderr).toContain("kit_upgrade_blocked");

      const appBlocked = await h.api("POST", "/af/project-add", { path: wsApp.repo2 });
      expect(appBlocked.status).toBe(200);
      expect(appBlocked.body).toMatchObject({ code: 78 });
      expect((appBlocked.body as { stderr: string }).stderr).toContain("kit_upgrade_blocked");

      const abortLegacy = runCliAf(wsApp, ["abort", "--run", legacyRunId], { cwd: wsApp.repo2 });
      expect(abortLegacy.code, abortLegacy.stderr).toBe(0);
    }

    if (!liveMode || otherAfBin) {
      if (liveMode && otherAfBin) {
        expect(
          runCliAf(wsApp, ["install", "--ci"], {
            cwd: wsApp.repo,
            binPath: otherAfBin,
            human: false,
          }).code,
        ).toBe(0);
      } else {
        const repoKitPath = join(wsApp.repo, ".git", "agent-flow", "kit", "kit.json");
        writeFileSync(
          repoKitPath,
          JSON.stringify({
            version: "0.7.8-other",
            digest: "different-digest-123",
            capabilities: ["afdesk/1", "afdesk/2"],
          }),
        );
      }
      await h.server.projector?.refresh();

      const doctorAll = JSON.parse(runCliAf(wsApp, ["doctor", "--all"]).stdout) as {
        projects: Array<{ id: string; kit: { differs_from_machine: boolean } }>;
      };
      const state = (await h.api("GET", "/af/state")).body as {
        projects: Array<{ id: string; kit?: { differs_from_machine: boolean } }>;
      };
      expect(doctorAll.projects[0]?.kit.differs_from_machine).toBe(true);
      expect(state.projects[0]?.kit?.differs_from_machine).toBe(true);
    }

    const doctorSingleRes = runCliAf(wsApp, ["doctor"], { cwd: wsApp.repo });
    expect([0, 1]).toContain(doctorSingleRes.code);
    const doctorSingle = JSON.parse(doctorSingleRes.stdout) as {
      doctor: { scope: { grade: string; containment: string; root: string | null } };
    };
    const expectedContainment = !liveMode || process.platform === "linux" ? "landlock" : "none";
    expect(doctorSingle.doctor.scope.containment).toBe(expectedContainment);
  }, 60_000);

  it("M2-10: preset-started cards persist resolved exec_args across DB wipe and launch identically via terminal af work alongside 2 live workers", async () => {
    const ws = resetDeterministicWorkspace(baseDetRoot, { initScope: true });
    const logPath = join(ws.home, "m2-10-work-argv.log");
    const loggingClaude = join(ws.home, "logging-claude");
    writeFileSync(
      loggingClaude,
      `#!/bin/sh
if [ "$#" -eq 1 ] && [ "$1" = "--version" ]; then
  printf 'logging-claude 1.0.0\\n'
  exit 0
fi
printf '%s\\n' "$*" >> '${logPath}'
exit 0
`,
      { mode: 0o755 },
    );

    const resolveRes = runCliAf(
      ws,
      [
        "tools",
        "resolve",
        "--af",
        ws.afPath,
        "--claude",
        loggingClaude,
        "--codex",
        join(ws.fixtureBinDir, "codex"),
      ],
      { human: false },
    );
    expect(resolveRes.code, resolveRes.stderr).toBe(0);

    const dataDir = join(ws.home, "data");
    const h = await startDesktopPathB(ws, { dataDir });
    handles.push(h);

    writeFileSync(
      join(h.server.services.paths.home, "presets.json"),
      JSON.stringify({
        "claude-deep": {
          provider: "claude",
          model: "claude-opus-4-6",
          effort: "high",
        },
        "claude-fast": {
          provider: "claude",
          model: "claude-haiku-4-5",
          effort: "low",
        },
      }),
    );

    expect((await h.api("POST", "/af/project-add", { path: ws.repo })).status).toBe(200);
    await h.server.projector?.refresh();
    const stateAfterAdd = (await h.api("GET", "/af/state")).body as {
      projects: Array<{ id: string }>;
    };
    const projectId = stateAfterAdd.projects[0]?.id ?? "";
    expect(projectId).toBeTruthy();

    expect(
      (
        await h.api("POST", "/af/start", {
          project: projectId,
          card: "c-m2-1",
          request_id: "00000000-0000-4000-8000-000000000211",
          title: "Preset worker 1",
          provider: "claude-deep",
          composition: "core-stage1",
          task: "Work preset deep",
        })
      ).status,
    ).toBe(200);
    const run1 = await waitForRunInState(h, "card:c-m2-1", { dataDir, expectedWriteCount: 2 });

    expect(
      (
        await h.api("POST", "/af/start", {
          project: projectId,
          card: "c-m2-2",
          request_id: "00000000-0000-4000-8000-000000000212",
          title: "Preset worker 2",
          provider: "claude-fast",
          composition: "core-stage1",
          task: "Work preset fast",
        })
      ).status,
    ).toBe(200);
    const run2 = await waitForRunInState(h, "card:c-m2-2", { dataDir, expectedWriteCount: 3 });

    const board = JSON.parse(runCliAf(ws, ["status", "--board"], { human: false }).stdout) as {
      runs: Array<{ run: string; exec_args?: string[] }>;
    };
    const row1 = board.runs.find((r) => r.run === run1.run);
    const row2 = board.runs.find((r) => r.run === run2.run);
    expect(row1?.exec_args).toEqual(["--model", "claude-opus-4-6", "--effort", "high"]);
    expect(row2?.exec_args).toEqual(["--model", "claude-haiku-4-5", "--effort", "low"]);

    await h.close();
    handles.pop();
    rmSync(homePaths(dataDir).db, { force: true });
    rmSync(join(dataDir, "af-projection.db"), { force: true });

    const work1 = runCliAf(ws, ["work", "--run", run1.run], { human: false });
    expect(work1.code, work1.stderr).toBe(0);
    const work2 = runCliAf(ws, ["work", "--run", run2.run], { human: false });
    expect(work2.code, work2.stderr).toBe(0);

    const loggedLines = readFileSync(logPath, "utf8").trim().split("\n").filter(Boolean);
    expect(loggedLines).toEqual([
      "--model claude-opus-4-6 --effort high",
      "--model claude-haiku-4-5 --effort low",
    ]);

    const h2 = await startDesktopPathB(ws, { dataDir });
    handles.push(h2);
    expect(runCliAf(ws, ["abort", "--origin", "card:c-m2-2"]).code).toBe(0);
    await h2.server.projector?.refresh();

    const snap = (await h2.api("GET", "/snapshot")).body as {
      inbox: Array<{ kind: string }>;
      af: { cards: Array<{ key: string; card_state: string }> };
    };
    expect(snap.af.cards.find((c) => c.key === "card:c-m2-1")?.card_state).toBe("IDLE");
    expect(snap.af.cards.find((c) => c.key === "card:c-m2-2")?.card_state).toBe("CANCELLED");
    expect(snap.inbox.filter((i) => i.kind === "run_failed")).toEqual([]);
  }, 60_000);
});
