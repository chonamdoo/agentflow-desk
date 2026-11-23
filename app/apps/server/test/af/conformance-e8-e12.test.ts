import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import {
  type DesktopPathBHandle,
  initGitRepo,
  readAfCallsLog,
  relativeLedgerDiff,
  resetDeterministicWorkspace,
  runCliAf,
  snapshotLedgers,
  startDesktopPathB,
  stripSelfFromBoard,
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
    const h = await startDesktopPathB(wsMixed);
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
    await h.server.projector?.refresh();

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
  }, 15_000);

  it("E-9: Terminal originless start -> App pause -> Terminal resume -> done produces byte-identical ledgers and exact card_state progression", async () => {
    const wsA = resetDeterministicWorkspace(baseDetRoot);
    expect(runCliAf(wsA, ["project", "add", wsA.repo], { cwd: wsA.home }).code).toBe(0);
    expect(runCliAf(wsA, ["start", "--provider", "claude", "Originless E9"]).code).toBe(0);
    expect(runCliAf(wsA, ["pause", "--run", "run-0001"]).code).toBe(0);
    expect(runCliAf(wsA, ["resume", "--run", "run-0001"]).code).toBe(0);
    expect(runCliAf(wsA, ["continue", "--run", "run-0001"]).code).toBe(0);
    const ledgersA = snapshotLedgers(wsA);
    const boardA = stripSelfFromBoard(
      JSON.parse(runCliAf(wsA, ["status", "--all", "--board"]).stdout),
    );

    const wsMixed = resetDeterministicWorkspace(baseDetRoot);
    const h = await startDesktopPathB(wsMixed);
    handles.push(h);

    expect(runCliAf(wsMixed, ["project", "add", wsMixed.repo], { cwd: wsMixed.home }).code).toBe(0);
    expect(runCliAf(wsMixed, ["start", "--provider", "claude", "Originless E9"]).code).toBe(0);
    await h.server.projector?.refresh();

    const readCardState = async () => {
      const s = (await h.api("GET", "/af/state")).body as {
        projects: Array<{ id: string }>;
        cards: Array<{ key: string; card_state: string }>;
      };
      return {
        projectId: s.projects[0]?.id ?? "",
        state: s.cards.find((c) => c.key === "run:run-0001")?.card_state,
      };
    };

    const initial = await readCardState();
    expect(initial.state).toBe("IDLE");

    expect(
      (await h.api("POST", "/af/pause", { project: initial.projectId, run: "run-0001" })).status,
    ).toBe(200);
    await h.server.projector?.refresh();
    expect((await readCardState()).state).toBe("PAUSED");

    expect(runCliAf(wsMixed, ["resume", "--run", "run-0001"]).code).toBe(0);
    await h.server.projector?.refresh();
    expect((await readCardState()).state).toBe("IDLE");

    expect(runCliAf(wsMixed, ["continue", "--run", "run-0001"]).code).toBe(0);
    await h.server.projector?.refresh();
    expect((await readCardState()).state).toBe("READY_TO_MERGE");

    const ledgersMixed = snapshotLedgers(wsMixed);
    const boardMixed = stripSelfFromBoard(
      JSON.parse(runCliAf(wsMixed, ["status", "--all", "--board"]).stdout),
    );
    expect(ledgersA.size).toBeGreaterThanOrEqual(2);
    expect(relativeLedgerDiff(ledgersA, ledgersMixed)).toEqual([]);
    expect(boardMixed).toEqual(boardA);
  }, 15_000);

  it("E-10: Offline terminal progress across 2 repos matches app first snapshot with empty DBs and blocks attach on paused/held/cancelled", async () => {
    const ws = resetDeterministicWorkspace(baseDetRoot);
    expect(runCliAf(ws, ["project", "add", ws.repo], { cwd: ws.home }).code).toBe(0);
    expect(runCliAf(ws, ["project", "add", ws.repo2], { cwd: ws.home }).code).toBe(0);

    expect(
      runCliAf(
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
          "Paused task",
        ],
        { cwd: ws.repo },
      ).code,
    ).toBe(0);
    expect(runCliAf(ws, ["pause", "--run", "run-0001"], { cwd: ws.repo }).code).toBe(0);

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
    expect(snap.af.projects[0]?.cards.map((c) => [c.key, c.card_state])).toEqual(
      cliBoard.projects[0]?.board.cards.map((c) => [c.key, c.card_state]),
    );
    expect(snap.af.projects[1]?.hold?.mode).toBe("pause");
    expect(snap.sessions.filter((s) => Boolean(s.af_run))).toEqual([]);
  }, 15_000);

  it("E-11: project add/list/auto-register/order/--project abort byte parity/project_busy remove refusal", async () => {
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

    const wsApp = resetDeterministicWorkspace(baseDetRoot);
    const h = await startDesktopPathB(wsApp);
    handles.push(h);

    expect(runCliAf(wsApp, ["project", "add", wsApp.repo], { cwd: wsApp.home }).code).toBe(0);
    await h.server.projector?.refresh();

    expect((await h.api("POST", "/af/project-add", { path: wsApp.repo2 })).status).toBe(200);
    await h.server.projector?.refresh();

    const repo3 = join(wsApp.root, "repo3");
    initGitRepo(repo3);
    expect(
      runCliAf(wsApp, ["start", "--provider", "claude", "Auto register E11"], { cwd: repo3 }).code,
    ).toBe(0);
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
    expect(appState.cards.some((c) => c.key === "run:run-0001")).toBe(true);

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
    await h.server.projector?.refresh();

    const cliRemoveBusy = runCliAf(wsApp, ["project", "remove", p1Id], { cwd: wsApp.home });
    expect(cliRemoveBusy.code).toBe(2);
    expect(cliRemoveBusy.stderr).toContain("project_busy");

    const appRemoveBusy = await h.api("POST", "/af/project-remove", { id: p1Id });
    expect(appRemoveBusy.status).toBe(200);
    expect(appRemoveBusy.body).toMatchObject({ code: 2 });
    expect((appRemoveBusy.body as { stderr: string }).stderr).toContain("project_busy");
  }, 15_000);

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

    const oldAfDir = join(wsApp.repo2, ".agent-flow");
    mkdirSync(join(oldAfDir, "runs", "run-legacy"), { recursive: true });
    writeFileSync(
      join(oldAfDir, "kit.json"),
      JSON.stringify({ version: "0.1.0-old", digest: "old-digest-000", capabilities: [] }),
    );
    writeFileSync(
      join(oldAfDir, "runs", "run-legacy", "run.jsonl"),
      `${JSON.stringify({
        seq: 1,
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

    const cliBlocked = runCliAf(wsApp, ["project", "add", wsApp.repo2], { cwd: wsApp.home });
    expect(cliBlocked.code).toBe(78);
    expect(cliBlocked.stderr).toContain("kit_upgrade_blocked");

    const appBlocked = await h.api("POST", "/af/project-add", { path: wsApp.repo2 });
    expect(appBlocked.status).toBe(200);
    expect(appBlocked.body).toMatchObject({ code: 78 });
    expect((appBlocked.body as { stderr: string }).stderr).toContain("kit_upgrade_blocked");

    const abortLegacy = runCliAf(wsApp, ["abort", "--run", "run-legacy"], { cwd: wsApp.repo2 });
    expect(abortLegacy.code).toBe(0);

    writeFileSync(
      join(wsApp.repo, ".agent-flow", "kit.json"),
      JSON.stringify({
        version: "0.7.8-other",
        digest: "different-digest-123",
        capabilities: ["afdesk/1", "afdesk/2"],
      }),
    );
    await h.server.projector?.refresh();

    const doctor = JSON.parse(runCliAf(wsApp, ["doctor", "--all"]).stdout) as {
      projects: Array<{ id: string; kit: { differs_from_machine: boolean } }>;
    };
    const state = (await h.api("GET", "/af/state")).body as {
      projects: Array<{ id: string; kit?: { differs_from_machine: boolean } }>;
    };
    expect(doctor.projects[0]?.kit.differs_from_machine).toBe(true);
    expect(state.projects[0]?.kit?.differs_from_machine).toBe(true);
  }, 15_000);
});
