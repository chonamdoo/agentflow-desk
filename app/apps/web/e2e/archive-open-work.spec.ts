import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const EVIDENCE_DIR = "/Users/namdoo/.agentflow-orch/evidence/web-2778";

async function apiJson<T>(
  baseUrl: string,
  method: string,
  path: string,
  token: string,
  body?: unknown,
): Promise<{ status: number; json: T }> {
  const headers: Record<string, string> = { authorization: `Bearer ${token}` };
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(`${baseUrl}/api${path}`, {
    method,
    headers,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });
  const text = await res.text();
  return { status: res.status, json: (text ? JSON.parse(text) : null) as T };
}

function seedOpenPmWorkTask(home: string, projectId: string, pmSessionId: string) {
  const db = new DatabaseSync(join(home, "agentflow.db"));
  const now = new Date().toISOString();
  const planId = `plan-e2e-${Date.now()}`;
  const planSha = "0123456789abcdef";
  const noteId = `note-${planId}`;
  const sliceId = `slice-open-${Date.now()}`;
  try {
    db.prepare(
      `INSERT INTO pm_swarm_notes (
        note_id, project_id, kind, body_json, plan_id, plan_sha,
        approved_at, approved_estop_epoch, consumed_at, created_at, updated_at
      ) VALUES (?, ?, 'plan', '{}', ?, ?, ?, 0, ?, ?, ?)`,
    ).run(noteId, projectId, planId, planSha, now, now, now, now);

    db.prepare(
      `INSERT INTO pm_swarm_slices (
        slice_id, project_id, mode, state, provenance,
        declared_owned_paths_json, plan_id, plan_sha, authorized_estop_epoch,
        start_attempted, request_id, pinned_provider, pinned_model, pinned_effort,
        executor, completion_kind, task_kind, title, depends_on_json, parent_session_id,
        created_at, updated_at
      ) VALUES (?, ?, 'plan', 'approved', 'user', '[]', ?, ?, 0, 0, ?, 'claude', 'model', NULL, 'desk_session', 'human_approval', NULL, 'Open draft task', '[]', ?, ?, ?)`,
    ).run(sliceId, projectId, planId, planSha, `${planId}:attempt-0:task-1`, pmSessionId, now, now);
  } finally {
    db.close();
  }
  return sliceId;
}

async function openProjectInSidebar(
  page: Page,
  server: E2eServer,
  projectId: string,
  waitForSidebar = true,
) {
  await page.goto(server.launchUrl);
  await page.evaluate((id) => {
    const state = { expandedProjects: { [id]: true } };
    localStorage.setItem("codeden.layout", JSON.stringify({ state, version: 0 }));
  }, projectId);
  await page.goto(`${server.url}/projects/${projectId}`);
  if (waitForSidebar) {
    await expect(page.locator("aside").first()).toBeVisible();
  } else {
    await expect(page.locator("header button").first()).toBeVisible();
  }
}

async function setTheme(page: Page, theme: "light" | "dark") {
  await page.evaluate((next) => {
    const raw = localStorage.getItem("codeden.theme");
    const parsed = raw ? (JSON.parse(raw) as Record<string, unknown>) : {};
    const state =
      parsed && typeof parsed.state === "object" && parsed.state !== null
        ? { ...(parsed.state as Record<string, unknown>), mode: next, theme: next }
        : { mode: next, theme: next };
    localStorage.setItem("codeden.theme", JSON.stringify({ state, version: 0 }));
    document.documentElement.classList.toggle("dark", next === "dark");
    document.documentElement.dataset.theme = next;
  }, theme);
  await page.waitForTimeout(250);
}

test("archive and project removal dialogs show open PM work tasks against real server (#2778)", async ({
  browser,
}) => {
  test.setTimeout(120_000);
  mkdirSync(EVIDENCE_DIR, { recursive: true });
  const server = await startE2eServer({ useAfStub: true });

  try {
    await apiJson(server.url, "POST", "/setup/complete", server.token, {});
    await apiJson(server.url, "PATCH", "/settings", server.token, {
      appearance: { language: "ko" },
      sessions: { pmWorkTasks: true },
    });

    const proj = await apiJson<{ project: { id: string } }>(
      server.url,
      "POST",
      "/projects",
      server.token,
      { source: { type: "local", path: server.repo } },
    );
    expect(proj.status).toBe(201);
    const projectId = proj.json.project.id;

    const pmRes = await apiJson<{ session?: { id: string }; sessionId?: string }>(
      server.url,
      "POST",
      "/sessions",
      server.token,
      {
        projectId,
        role: "pm",
        provider: "claude",
        purpose: "PM archive open work check",
      },
    );
    expect([200, 201]).toContain(pmRes.status);
    const pmSessionId = pmRes.json.session?.id ?? pmRes.json.sessionId ?? "";
    expect(pmSessionId).toBeTruthy();

    const sliceId = seedOpenPmWorkTask(server.home, projectId, pmSessionId);

    const viewRes = await apiJson<{ schema: string; tasks: { id: string; status: string }[] }>(
      server.url,
      "GET",
      `/sessions/${pmSessionId}/work-tasks`,
      server.token,
    );
    expect(viewRes.status).toBe(200);
    expect(viewRes.json.schema).toBe("desk-work-tasks/1");
    expect(viewRes.json.tasks.some((t) => t.id === sliceId)).toBe(true);

    const mobileCtx = await browser.newContext({ viewport: { width: 320, height: 740 } });
    const mobilePage = await mobileCtx.newPage();
    await openProjectInSidebar(mobilePage, server, projectId, false);
    const menuBtn = mobilePage
      .locator('button[aria-label*="사이드바"], button[aria-label*="메뉴"], header button')
      .first();
    await menuBtn.click();
    const mobileNav = mobilePage.getByTestId("mobile-nav");
    await expect(mobileNav).toBeVisible();
    const mobileGroup = mobileNav.locator(`[data-project-id="${projectId}"]`);
    await expect(mobileGroup).toBeVisible();
    await mobileGroup.hover();
    await mobileGroup.getByTestId(`sidebar-project-delete-${projectId}`).click({ force: true });

    const mobileDialog = mobilePage.getByTestId(`archive-project-dialog-${projectId}`);
    await expect(mobileDialog).toBeVisible();
    await expect(mobileDialog.getByTestId(`open-work-task-${sliceId}`)).toBeVisible();
    await setTheme(mobilePage, "light");
    await mobilePage.screenshot({ path: join(EVIDENCE_DIR, "project-remove-light-320.png") });
    await setTheme(mobilePage, "dark");
    await mobilePage.screenshot({ path: join(EVIDENCE_DIR, "project-remove-dark-320.png") });
    await mobileCtx.close();

    const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const page = await ctx.newPage();
    await openProjectInSidebar(page, server, projectId);

    const group = page.locator("aside").first().locator(`[data-project-id="${projectId}"]`);
    await expect(group).toBeVisible();
    await group.hover();
    await group.getByTestId(`sidebar-project-delete-${projectId}`).click();

    const dialog = page.getByTestId(`archive-project-dialog-${projectId}`);
    await expect(dialog).toBeVisible();
    await expect(dialog.getByTestId(`open-work-task-${sliceId}`)).toBeVisible();
    await expect(dialog.getByTestId("archive-project-stop-work-tasks-btn")).toContainText(
      "모두 멈추고 프로젝트 제거하기",
    );

    await setTheme(page, "light");
    await page.screenshot({ path: join(EVIDENCE_DIR, "project-remove-light-1440.png") });
    await setTheme(page, "dark");
    await page.screenshot({ path: join(EVIDENCE_DIR, "project-remove-dark-1440.png") });

    const removeReq = page.waitForRequest(
      (req) =>
        (req.method() === "DELETE" && req.url().endsWith(`/api/projects/${projectId}`)) ||
        (req.method() === "POST" && req.url().endsWith("/api/af/project-remove")),
    );
    await dialog.getByTestId("archive-project-stop-work-tasks-btn").click();
    const sent = await removeReq;
    expect(sent.postDataJSON()).toMatchObject({ workTasks: "stop" });
    await ctx.close();
  } finally {
    await server.stop();
  }
});
