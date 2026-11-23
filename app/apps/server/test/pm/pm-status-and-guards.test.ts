import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";
import { formatWorkerReport } from "../../src/af/wake";
import { removeTree } from "../support/remove-tree";
import { type AfPmHarness, makeRunRow, startAfPmHarness } from "./pm-test-harness";

describe("M2 C16 PM summary fields, untrusted worker report label, and wake boundary lint", () => {
  const harnesses: AfPmHarness[] = [];
  const tempDirs: string[] = [];

  afterEach(async () => {
    while (harnesses.length > 0) {
      await harnesses.pop()?.close();
    }
    while (tempDirs.length > 0) {
      const dir = tempDirs.pop();
      if (dir) await removeTree(dir);
    }
  });

  it("pm-summary-uses-stable-fields-only: reads status --board with human:false, stays <= 4 KiB, omits attempt/leaves/lock/flow/node/gate, and labels forwarded worker text", async () => {
    const h = await startAfPmHarness();
    harnesses.push(h);
    const pm = await h.server.services.orchestration.roles.ensure("pm", h.projectId);

    const statusBoardCalls: Array<boolean | undefined> = [];
    const manyCards = Array.from({ length: 65 }, (_, i) => ({
      key: `card-${i}`,
      origin: `card:card-${i}`,
      title: `Card title ${i}: build feature ${i}`,
      provider: "claude",
      host: "test-host",
      request_id: `req-${i}`,
      run: `run-${i}`,
      card_state: i === 0 ? "WAITING_APPROVAL" : "WORKING",
      attempt: 77 + i,
      leaves: [`task-leaf-secret-${i}`],
      lock: `holder-pid-99${i}`,
      flow: `flow-id-secret-${i}`,
      node: `node-id-secret-${i}`,
      gate: `gate-id-secret-${i}`,
    }));
    const manyRuns = manyCards.map((c, i) => ({
      ...makeRunRow({
        run: c.run,
        origin: c.origin,
        title: c.title,
        provider: "claude",
        card_state: c.card_state,
        desired: "live",
        worktree: h.repo,
        actions: [],
      }),
      waiting:
        i === 0
          ? {
              kind: "human" as const,
              since: 1732356000,
              retry_at: null,
              retries: 0,
              argv: ["af", "approve", "--run", c.run],
              flow: `flow-id-secret-${i}`,
              node: `node-id-secret-${i}`,
              gate: `gate-id-secret-${i}`,
              attempt: 77 + i,
              leaf: `task-leaf-secret-${i}`,
              lock: `holder-pid-99${i}`,
            }
          : undefined,
    }));

    h.setResponder((call) => {
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        if (call.argv.includes("--all")) {
          return { code: 0, stdout: `${JSON.stringify(h.board)}\n`, stderr: "", timedOut: false };
        }
        statusBoardCalls.push(call.human);
        return {
          code: 0,
          stdout: `${JSON.stringify({
            schema: "af-board/1",
            project: {
              id: h.afProjectId,
              path: h.repo,
              registered: true,
              state_root: h.stateRoot,
            },
            runs: manyRuns,
            cards: manyCards,
            requests: [],
            prs: [],
            roles: [
              {
                role: "pm",
                project: h.afProjectId,
                scope_name: `role-pm-${h.afProjectId}`,
                state: "running",
                supervisor_alive: true,
                members: 1,
                leaves: ["session-1"],
              },
            ],
          })}\n`,
          stderr: "",
          timedOut: false,
        };
      }
      return { code: 0, stdout: '{"ok":true}\n', stderr: "", timedOut: false };
    });

    await h.setBoard({
      ...h.board,
      projects: [
        {
          id: h.afProjectId,
          path: h.repo,
          board: { runs: [], cards: [], requests: [], prs: [], roles: [] },
        },
      ],
    });

    statusBoardCalls.length = 0;
    const summaryRes = await h.callTool("pm", "get_project_status", {}, pm.id);
    expect(summaryRes.isError).toBe(false);
    expect(statusBoardCalls.length).toBeGreaterThanOrEqual(1);
    expect(statusBoardCalls.every((flag) => flag === false)).toBe(true);
    expect(Buffer.byteLength(summaryRes.text, "utf8")).toBeLessThanOrEqual(4096);
    expect(summaryRes.text).toContain("Card title 0");
    expect(summaryRes.text).toContain("WAITING_APPROVAL");
    expect(summaryRes.text).toContain("waiting=human");
    expect(summaryRes.text).not.toContain("human:human");
    expect(summaryRes.text).not.toMatch(/\b(attempt|leaves|leaf|lock|flow|node|gate)\b/i);
    expect(summaryRes.text).not.toContain("task-leaf-secret");
    expect(summaryRes.text).not.toContain("holder-pid-99");
    expect(summaryRes.text).not.toContain("flow-id-secret");
    expect(summaryRes.text).not.toContain("node-id-secret");
    expect(summaryRes.text).not.toContain("gate-id-secret");

    const forwarded = formatWorkerReport("All checks look good on my branch");
    expect(forwarded).toContain("에이전트 보고(미검증)");
    expect(forwarded).toContain("All checks look good on my branch");

    const afWorkerId = "af-worker-no-finish";
    h.server.services.sessionRepo.create(
      {
        id: afWorkerId,
        projectId: h.projectId,
        role: "agent",
        parentSessionId: pm.id,
        startedBy: { kind: "pm", id: pm.id },
        purpose: "AF worker",
        workKey: "card:c-no-finish",
        scope: { projectId: h.projectId },
        progress: { text: "Editing routes", at: new Date().toISOString() },
        title: "AF worker",
        provider: "claude",
        model: null,
        effort: null,
        autonomy: "full",
        planMode: false,
        checks: null,
        status: "idle",
        cwd: h.repo,
        worktreePath: h.repo,
        branch: null,
        baseBranch: null,
        issue: null,
        pr: null,
        resumeToken: null,
        runnerId: null,
        automationRunId: null,
        rootThreadId: "thread-w1",
        createdAt: new Date().toISOString(),
        updatedAt: new Date().toISOString(),
        endedAt: null,
        af_run: "run-no-finish",
      },
      { workspaceMode: "worktree", workspaceFallback: null, forced: null, queuedBehind: [] },
    );
    const afWorkerSession = h.server.services.sessionRepo.get(afWorkerId);
    h.server.services.store.append([
      {
        type: "agent.item.completed",
        sessionId: afWorkerId,
        payload: {
          type: "item.completed",
          threadId: "thread-w1",
          turnId: "turn-w1",
          item: {
            kind: "assistant_message",
            id: "msg-w1",
            status: "completed",
            text: "Worker self-report claims green",
          },
        },
      },
    ]);
    const noticesBefore = h.server.services.orchestration.notices.list({ target: "pm" }).length;
    await h.callTool(
      "agent",
      "finish",
      { outcome: "success", summary: "Worker says done" },
      afWorkerId,
    );
    h.server.services.inbox.raiseRunFailed(afWorkerSession, "fail-1", "stderr tail");
    await new Promise((r) => setTimeout(r, 60));
    expect(h.server.services.orchestration.notices.list({ target: "pm" }).length).toBe(
      noticesBefore,
    );

    const detailRes = await h.callTool("pm", "get_session", { sessionId: afWorkerId }, pm.id);
    expect(detailRes.isError).toBe(false);
    const detailBody = JSON.parse(detailRes.text) as {
      session: {
        progress: { text: string; at: string } | null;
        result: { summary: string } | null;
      };
      lastMessage: string | null;
    };
    expect(detailBody.lastMessage).toContain(
      "에이전트 보고(미검증): Worker self-report claims green",
    );
    expect(detailBody.session.progress?.text).toContain("에이전트 보고(미검증): Editing routes");
    expect(detailBody.session.result?.summary).toContain("에이전트 보고(미검증): Worker says done");

    const listedRes = await h.callTool("pm", "list_sessions", {}, pm.id);
    expect(listedRes.isError).toBe(false);
    const listedBody = JSON.parse(listedRes.text) as {
      sessions: Array<{
        id: string;
        progress: { text: string; at: string } | null;
        result: { summary: string } | null;
      }>;
    };
    const listedWorker = listedBody.sessions.find((s) => s.id === afWorkerId);
    expect(listedWorker?.progress?.text).toContain("에이전트 보고(미검증)");
    expect(listedWorker?.result?.summary).toContain("에이전트 보고(미검증)");
  });

  it("no-role-input-outside-wake lint rule rejects direct role sends outside wake.ts", () => {
    const appRoot = resolve(dirname(fileURLToPath(import.meta.url)), "../../../..");
    const lintScript = join(appRoot, "scripts/lint-af-boundaries.mjs");
    const synthRoot = mkdtempSync(join(tmpdir(), "afdesk-wake-lint-"));
    tempDirs.push(synthRoot);
    mkdirSync(join(synthRoot, "apps/server/src/af"), { recursive: true });
    mkdirSync(join(synthRoot, "apps/server/src/routes"), { recursive: true });

    writeFileSync(
      join(synthRoot, "apps/server/src/af/wake.ts"),
      'export async function wakeRole(sessions: { sendRoleInput: Function }, id: string) { return sessions.sendRoleInput(id, { input: { text: "ok", attachments: [] } }, "user"); }\n',
      "utf8",
    );
    const clean = spawnSync(process.execPath, [lintScript, "--root", synthRoot], {
      encoding: "utf8",
    });
    expect(clean.status).toBe(0);

    writeFileSync(
      join(synthRoot, "apps/server/src/routes/bypass.ts"),
      'export async function bad(sessions: { sendRoleInput: Function }) { return sessions.sendRoleInput("pm-1", { input: { text: "bypass", attachments: [] } }, "user"); }\n',
      "utf8",
    );
    const bad = spawnSync(process.execPath, [lintScript, "--root", synthRoot], {
      encoding: "utf8",
    });
    expect(bad.status).not.toBe(0);
    expect(bad.stderr).toContain("no-role-input-outside-wake");
  });
});
