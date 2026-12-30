import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

function seedWorkTasks(
  dbPath: string,
  projectId: string,
  pmSessionId: string,
  taskSessionId: string,
) {
  const now = "2026-12-23T05:00:00.000Z";
  const planId = "plan-e2e-1";
  const planSha = "a".repeat(64);
  const db = new DatabaseSync(dbPath);
  try {
    db.exec("PRAGMA busy_timeout = 5000;");
    const pmRow = db
      .prepare("SELECT cwd, provider, model, started_by, scope FROM sessions WHERE id = ?")
      .get(pmSessionId) as {
      cwd: string;
      provider: string;
      model: string | null;
      started_by: string;
      scope: string;
    };
    db.prepare(
      `INSERT INTO sessions (
        id, project_id, role, parent_session_id, started_by, purpose, work_key, scope,
        title, provider, model, autonomy, status, cwd, created_at, updated_at
      ) VALUES (?, ?, 'agent', ?, ?, 'work_task', 'task:pm-work-e2e', ?,
        '포스터 시안 작업', ?, ?, 'supervised', 'idle', ?, ?, ?)`,
    ).run(
      taskSessionId,
      projectId,
      pmSessionId,
      pmRow.started_by,
      pmRow.scope,
      pmRow.provider === "codex" ? "codex" : "claude",
      pmRow.model ?? "claude-sonnet-4-5",
      pmRow.cwd,
      now,
      now,
    );
    db.prepare(
      `INSERT INTO pm_swarm_notes (
        note_id, project_id, kind, body_json, plan_id, plan_sha,
        approved_at, approved_estop_epoch, consumed_at, created_at, updated_at
      ) VALUES ('note-e2e-1', ?, 'plan', '{}', ?, ?, ?, 0, ?, ?, ?)`,
    ).run(projectId, planId, planSha, now, now, now, now);
    db.prepare(
      `INSERT INTO pm_swarm_slices (
        slice_id, project_id, mode, state, provenance, declared_owned_paths_json,
        plan_id, plan_sha, authorized_estop_epoch, start_attempted, request_id,
        pinned_provider, pinned_model, created_at, updated_at,
        executor, completion_kind, task_kind, title, depends_on_json,
        parent_session_id, session_id, started_at, request_json
      ) VALUES (
        'slice-poster', ?, 'plan', 'submitted', 'user', '[]',
        ?, ?, 0, 1, ?,
        'claude', 'claude-sonnet-4-5', ?, ?,
        'desk_session', 'human_choice', 'design', '포스터 시안', '[]',
        ?, ?, ?, ?
      )`,
    ).run(
      projectId,
      planId,
      planSha,
      `${planId}:attempt-1:poster`,
      now,
      now,
      pmSessionId,
      taskSessionId,
      now,
      JSON.stringify({
        id: "wreq-poster-e2e",
        type: "result",
        phase: "open",
        title: "시안을 골라 주세요",
        options: [
          { id: "option-1", title: "따뜻한 색" },
          { id: "option-2", title: "차가운 색" },
        ],
        content: {
          summary: "두 가지 색으로 그렸어요",
          options: [
            { id: "option-1", title: "따뜻한 색", format: "markdown", content: "따뜻한 안" },
            { id: "option-2", title: "차가운 색", format: "markdown", content: "차가운 안" },
          ],
        },
        createdAt: now,
        approvedEpoch: null,
      }),
    );
    db.prepare(
      `INSERT INTO pm_swarm_slices (
        slice_id, project_id, mode, state, provenance, declared_owned_paths_json,
        plan_id, plan_sha, authorized_estop_epoch, start_attempted, request_id,
        pinned_provider, pinned_model, created_at, updated_at,
        executor, completion_kind, task_kind, title, depends_on_json,
        parent_session_id, session_id, started_at, request_json
      ) VALUES (
        'slice-copy', ?, 'plan', 'submitted', 'user', '[]',
        ?, ?, 0, 1, ?,
        'claude', 'claude-sonnet-4-5', ?, ?,
        'desk_session', 'human_approval', 'ad', '광고 문구', '[]',
        ?, NULL, NULL, NULL
      )`,
    ).run(projectId, planId, planSha, `${planId}:attempt-1:copy`, now, now, pmSessionId);
  } finally {
    db.close();
  }
}

test("hides PM work tasks panel and makes zero requests when explicitly disabled", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const post = async (path: string, data: object) => {
      const res = await page.request.post(`${server.url}/api${path}`, { headers, data });
      expect(res.ok(), await res.text()).toBe(true);
      return res.json();
    };
    const patch = async (path: string, data: object) => {
      const res = await page.request.patch(`${server.url}/api${path}`, { headers, data });
      expect(res.ok(), await res.text()).toBe(true);
      return res.json();
    };
    await post("/setup/complete", {});
    await patch("/settings", { sessions: { pmWorkTasks: false } });
    const snapCheck = await page.request.get(`${server.url}/api/snapshot`, { headers });
    const snapJson = (await snapCheck.json()) as {
      capabilities?: { items?: Record<string, unknown> };
    };
    expect(snapJson.capabilities?.items?.["sessions.pm_work_tasks"]).toEqual({
      state: "unavailable",
      reason: "disabled",
    });
    const { project } = (await post("/projects", {
      source: { type: "local", path: server.repo },
    })) as { project: { id: string } };
    const { session } = (await post(
      `/orchestration/projects/${encodeURIComponent(project.id)}/pm`,
      {},
    )) as { session: { id: string } };

    const workTaskRequests: string[] = [];
    page.on("request", (req) => {
      if (new URL(req.url()).pathname.includes("/work-tasks")) {
        workTaskRequests.push(req.url());
      }
    });

    await page.goto(server.launchUrl);
    await page.waitForURL((url) => !url.searchParams.has("token"));
    await page.goto(`${server.url}/sessions/${session.id}`);
    await expect(page.getByTestId("pm-work-tasks-panel")).toHaveCount(0);
    expect(workTaskRequests).toEqual([]);
  } finally {
    await server.stop();
  }
});

test("enables PM work tasks by default, hides child session from sidebar, pauses/resumes, and round-trips", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const post = async (path: string, data: object) => {
      const res = await page.request.post(`${server.url}/api${path}`, { headers, data });
      expect(res.ok(), await res.text()).toBe(true);
      return res.json();
    };
    const patch = async (path: string, data: object) => {
      const res = await page.request.patch(`${server.url}/api${path}`, { headers, data });
      expect(res.ok(), await res.text()).toBe(true);
      return res.json();
    };
    await post("/setup/complete", {});
    await patch("/settings", {
      appearance: { language: "ko", theme: "light" },
    });
    const { project } = (await post("/projects", {
      source: { type: "local", path: server.repo },
    })) as { project: { id: string } };
    const pmRes = (await post(
      `/orchestration/projects/${encodeURIComponent(project.id)}/pm`,
      {},
    )) as { session: { id: string } };
    const pmSessionId = pmRes.session.id;

    const taskSessionId = "session-work-task-e2e";
    seedWorkTasks(join(server.home, "agentflow.db"), project.id, pmSessionId, taskSessionId);

    const wtCheck = await page.request.get(`${server.url}/api/sessions/${pmSessionId}/work-tasks`, {
      headers,
    });
    const wtBody = await wtCheck.text();
    expect(wtCheck.ok(), `work-tasks ${wtCheck.status()}: ${wtBody}`).toBe(true);
    const snapCheck = await page.request.get(`${server.url}/api/snapshot`, { headers });
    const snapJson = (await snapCheck.json()) as {
      capabilities?: { items?: Record<string, unknown> };
    };
    expect(snapJson.capabilities?.items?.["sessions.pm_work_tasks"]).toEqual({
      state: "available",
    });

    await page.goto(server.launchUrl);
    await page.waitForURL((url) => !url.searchParams.has("token"));
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${server.url}/sessions/${pmSessionId}`);

    const panel = page.getByTestId("pm-work-tasks-panel");
    await expect(panel).toBeVisible();
    await expect(panel.getByTestId("pm-work-task-row-slice-poster")).toContainText("포스터 시안");
    await expect(page.getByTestId(`sidebar-project-task-${taskSessionId}`)).toHaveCount(0);

    await panel.getByTestId("pm-work-task-detail-toggle-slice-poster").click();
    await expect(panel.getByTestId("pm-work-task-detail-slice-poster")).toContainText(
      "두 가지 색으로 그렸어요",
    );

    const evidenceDir = process.env.AF_EVIDENCE_DIR;
    if (evidenceDir) {
      mkdirSync(evidenceDir, { recursive: true });
      await page.screenshot({ path: join(evidenceDir, "pm-work-tasks-light-1440.png") });
    }
    const overflowLight1440 = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    );
    expect(overflowLight1440).toBeLessThanOrEqual(0);

    await page.setViewportSize({ width: 320, height: 844 });
    const overflowLight320 = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    );
    expect(overflowLight320).toBeLessThanOrEqual(0);
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "pm-work-tasks-light-320.png") });
    }

    await patch("/settings", { appearance: { language: "ko", theme: "dark" } });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.reload();
    await expect(page.locator("html")).toHaveClass(/dark/);
    const darkPanel = page.getByTestId("pm-work-tasks-panel");
    await expect(darkPanel).toBeVisible();
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "pm-work-tasks-dark-1440.png") });
    }
    await page.setViewportSize({ width: 320, height: 844 });
    const overflowDark320 = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    );
    expect(overflowDark320).toBeLessThanOrEqual(0);
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "pm-work-tasks-dark-320.png") });
    }

    await page.setViewportSize({ width: 1440, height: 900 });
    await darkPanel.getByTestId("pm-work-task-pause-slice-copy").click();
    await expect(darkPanel.getByTestId("pm-work-task-status-slice-copy")).toHaveText("멈춤");
    await darkPanel.getByTestId("pm-work-task-resume-slice-copy").click();
    await expect(darkPanel.getByTestId("pm-work-task-pause-slice-copy")).toBeVisible();

    await darkPanel.getByTestId("pm-work-task-open-slice-poster").click();
    await expect(page).toHaveURL(new RegExp(`/sessions/${taskSessionId}$`));
    await expect(page.getByTestId("work-task-back-to-pm")).toBeVisible();
    await page.getByTestId("work-task-back-to-pm").click();
    await expect(page).toHaveURL(new RegExp(`/sessions/${pmSessionId}$`));
    await expect(page.getByTestId("pm-work-tasks-panel")).toBeVisible();
  } finally {
    await server.stop();
  }
});

test("shows non-coding PM work tasks inside a general project by default", async ({ page }) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const post = async (path: string, data: object) => {
      const res = await page.request.post(`${server.url}/api${path}`, { headers, data });
      expect(res.ok(), await res.text()).toBe(true);
      return res.json();
    };
    await post("/setup/complete", {});
    const { project } = (await post("/projects/empty", {
      name: "general-e2e",
      parentDir: server.userHome,
      projectMode: "general",
    })) as { project: { id: string } };
    const pmRes = (await post(
      `/orchestration/projects/${encodeURIComponent(project.id)}/pm`,
      {},
    )) as { session: { id: string } };
    const pmSessionId = pmRes.session.id;

    seedWorkTasks(
      join(server.home, "agentflow.db"),
      project.id,
      pmSessionId,
      "session-work-task-general-e2e",
    );

    await page.goto(server.launchUrl);
    await page.waitForURL((url) => !url.searchParams.has("token"));
    await page.goto(`${server.url}/sessions/${pmSessionId}`);
    const panel = page.getByTestId("pm-work-tasks-panel");
    await expect(panel).toBeVisible();
    await expect(panel.getByTestId("pm-work-task-row-slice-poster")).toContainText("포스터 시안");
    await expect(panel.locator("a[href*='/pr']")).toHaveCount(0);
  } finally {
    await server.stop();
  }
});
