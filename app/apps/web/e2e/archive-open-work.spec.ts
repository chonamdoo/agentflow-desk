import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const evidenceDir = process.env.AF_EVIDENCE_DIR;

async function captureIfRequested(page: Page, name: string) {
  if (!evidenceDir) return;
  mkdirSync(evidenceDir, { recursive: true });
  await page.screenshot({ path: join(evidenceDir, name) });
}

async function expectNoHorizontalOverflow(page: Page, dialogTestId: string, label: string) {
  const result = await page.evaluate((id) => {
    const docOverflow = document.documentElement.scrollWidth - window.innerWidth;
    const dialog = document.querySelector(`[data-testid="${id}"]`);
    const dialogOverflow = dialog ? dialog.scrollWidth - dialog.clientWidth : 0;
    return { docOverflow, dialogOverflow };
  }, dialogTestId);
  expect(result.docOverflow, `${label} document overflow`).toBeLessThanOrEqual(1);
  expect(result.dialogOverflow, `${label} dialog overflow`).toBeLessThanOrEqual(1);
}

async function expectDialogSurface(
  page: Page,
  dialogTestId: string,
  theme: "light" | "dark",
  label: string,
) {
  const result = await page.evaluate((id) => {
    const dialog = document.querySelector(`[data-testid="${id}"]`);
    if (!dialog) return null;
    const read = (el: Element | null) => {
      if (!el) return null;
      const s = getComputedStyle(el);
      return {
        bg: s.backgroundColor,
        borders: [s.borderTopWidth, s.borderRightWidth, s.borderBottomWidth, s.borderLeftWidth],
        shadow: s.boxShadow,
      };
    };
    return {
      outer: read(dialog),
      header: read(dialog.querySelector('[data-slot="alert-dialog-header"]')),
      body: read(dialog.querySelector('[data-slot="alert-dialog-description"]')),
      footer: read(dialog.querySelector('[data-slot="alert-dialog-footer"]')),
    };
  }, dialogTestId);
  expect(result, `${label} dialog missing`).not.toBeNull();
  const expectedBg = theme === "light" ? "rgb(255, 255, 255)" : "rgb(24, 24, 26)";
  expect(result?.outer?.bg, `${label} outer bg`).toBe(expectedBg);
  expect(result?.outer?.borders, `${label} outer border`).toEqual(["0px", "0px", "0px", "0px"]);
  expect(result?.outer?.shadow, `${label} outer shadow`).not.toContain("inset");
  for (const [part, style] of [
    ["header", result?.header],
    ["body", result?.body],
    ["footer", result?.footer],
  ] as const) {
    expect(style, `${label} ${part} missing`).not.toBeNull();
    expect(style?.bg, `${label} ${part} bg`).toBe("rgba(0, 0, 0, 0)");
    expect(style?.borders, `${label} ${part} border`).toEqual(["0px", "0px", "0px", "0px"]);
  }
}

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

function seedOpenPmWorkTask(home: string, projectId: string, pmSessionId: string, suffix = "1") {
  const db = new DatabaseSync(join(home, "agentflow.db"));
  const now = new Date().toISOString();
  const planId = `plan-e2e-${Date.now()}-${suffix}`;
  const planSha = "0123456789abcdef";
  const noteId = `note-${planId}`;
  const sliceId = `slice-open-${Date.now()}-${suffix}`;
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
  if (waitForSidebar) {
    await page.goto(`${server.url}/projects/${projectId}`);
    await expect(page.locator("aside").first()).toBeVisible();
  } else {
    await page.goto(`${server.url}/projects`);
    await page.getByTestId("mobile-nav-button").click();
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

async function expectCloseRestoresFocus(
  page: Page,
  dialog: Locator,
  trigger: Locator,
  close: "escape" | "cancel",
  touch = false,
) {
  if (close === "escape") {
    await page.keyboard.press("Escape");
  } else {
    const cancelBtn = dialog.getByRole("button", { name: "취소" });
    await (touch ? cancelBtn.tap() : cancelBtn.click());
  }
  await expect(dialog).toBeHidden();
  await expect(trigger).toBeFocused();
}

test("archive and project removal dialogs show open PM work tasks against real server (#2778)", async ({
  browser,
}) => {
  test.setTimeout(120_000);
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

    const sliceId = seedOpenPmWorkTask(server.home, projectId, pmSessionId, "session");
    const projectSliceId = seedOpenPmWorkTask(server.home, projectId, pmSessionId, "project");

    const wtRes = await apiJson<{ session?: { id: string }; sessionId?: string }>(
      server.url,
      "POST",
      "/sessions",
      server.token,
      {
        projectId,
        role: "agent",
        provider: "claude",
        purpose: "Open draft task session",
      },
    );
    expect([200, 201]).toContain(wtRes.status);
    const wtSessionId = wtRes.json.session?.id ?? wtRes.json.sessionId ?? "";
    expect(wtSessionId).toBeTruthy();

    const linkDb = new DatabaseSync(join(server.home, "agentflow.db"));
    try {
      linkDb
        .prepare("UPDATE sessions SET parent_session_id = ? WHERE id = ?")
        .run(pmSessionId, wtSessionId);
      linkDb
        .prepare("UPDATE pm_swarm_slices SET session_id = ? WHERE slice_id = ?")
        .run(wtSessionId, sliceId);
    } finally {
      linkDb.close();
    }

    const viewRes = await apiJson<{ schema: string; tasks: { id: string; status: string }[] }>(
      server.url,
      "GET",
      `/sessions/${pmSessionId}/work-tasks`,
      server.token,
    );
    expect(viewRes.status).toBe(200);
    expect(viewRes.json.schema).toBe("desk-work-tasks/1");
    expect(viewRes.json.tasks.some((t) => t.id === sliceId)).toBe(true);

    const mobileCtx = await browser.newContext({
      hasTouch: true,
      viewport: { width: 320, height: 740 },
    });
    const mobilePage = await mobileCtx.newPage();
    await openProjectInSidebar(mobilePage, server, projectId, false);
    const mobileNav = mobilePage.getByTestId("mobile-nav");
    await expect(mobileNav).toBeVisible();
    const mobileGroup = mobileNav.locator(`[data-project-id="${projectId}"]`);
    await expect(mobileGroup).toBeVisible();
    const mobileProjectDelete = mobileGroup.getByTestId(`sidebar-project-delete-${projectId}`);
    await mobileProjectDelete.tap();

    const mobileDialog = mobilePage.getByTestId(`archive-project-dialog-${projectId}`);
    await expect(mobileDialog).toBeVisible();
    await expect(mobileDialog.getByTestId(`open-work-task-${sliceId}`)).toBeVisible();
    await setTheme(mobilePage, "light");
    await expectNoHorizontalOverflow(
      mobilePage,
      `archive-project-dialog-${projectId}`,
      "proj light 320",
    );
    await expectDialogSurface(
      mobilePage,
      `archive-project-dialog-${projectId}`,
      "light",
      "proj light 320",
    );
    await captureIfRequested(mobilePage, "project-remove-light-320.png");
    await setTheme(mobilePage, "dark");
    await expectNoHorizontalOverflow(
      mobilePage,
      `archive-project-dialog-${projectId}`,
      "proj dark 320",
    );
    await expectDialogSurface(
      mobilePage,
      `archive-project-dialog-${projectId}`,
      "dark",
      "proj dark 320",
    );
    await captureIfRequested(mobilePage, "project-remove-dark-320.png");
    await expectCloseRestoresFocus(mobilePage, mobileDialog, mobileProjectDelete, "escape");

    const mobilePmDelete = mobileGroup.getByTestId(`sidebar-project-task-delete-${wtSessionId}`);
    await expect(mobilePmDelete).toBeVisible();
    await mobilePmDelete.tap();
    const mobileSessionDialog = mobilePage.getByTestId(`delete-task-dialog-${wtSessionId}`);
    await expect(mobileSessionDialog).toBeVisible();
    await expect(mobileSessionDialog.getByTestId("archive-stop-work-tasks-btn")).toContainText(
      "작업을 멈추고 보관하기",
    );
    await expect(mobileSessionDialog.getByTestId("archive-keep-work-tasks-btn")).toContainText(
      "작업은 두고 보관하기",
    );
    await setTheme(mobilePage, "light");
    await expectNoHorizontalOverflow(
      mobilePage,
      `delete-task-dialog-${wtSessionId}`,
      "session light 320",
    );
    await expectDialogSurface(
      mobilePage,
      `delete-task-dialog-${wtSessionId}`,
      "light",
      "session light 320",
    );
    await captureIfRequested(mobilePage, "session-archive-light-320.png");
    await setTheme(mobilePage, "dark");
    await expectNoHorizontalOverflow(
      mobilePage,
      `delete-task-dialog-${wtSessionId}`,
      "session dark 320",
    );
    await expectDialogSurface(
      mobilePage,
      `delete-task-dialog-${wtSessionId}`,
      "dark",
      "session dark 320",
    );
    await captureIfRequested(mobilePage, "session-archive-dark-320.png");
    await expectCloseRestoresFocus(mobilePage, mobileSessionDialog, mobilePmDelete, "cancel", true);
    await mobileCtx.close();

    const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const page = await ctx.newPage();
    await openProjectInSidebar(page, server, projectId);

    const group = page.locator("aside").first().locator(`[data-project-id="${projectId}"]`);
    await expect(group).toBeVisible();
    await page.goto(`${server.url}/sessions/${wtSessionId}`);
    const moreBtn = page.getByLabel(/더보기|More/).first();
    const threadArchiveItem = page.getByTestId("thread-archive-session");
    const openHeaderArchiveDialog = async () => {
      await moreBtn.click();
      await expect(threadArchiveItem).toBeVisible();
      await threadArchiveItem.click();
      const target = page.getByTestId(`delete-task-dialog-${wtSessionId}`);
      await expect(target).toBeVisible();
      return target;
    };
    const headerDialog = await openHeaderArchiveDialog();
    await expect(headerDialog.getByTestId("archive-stop-work-tasks-btn")).toContainText(
      "작업을 멈추고 보관하기",
    );
    await expect(headerDialog.getByTestId("archive-keep-work-tasks-btn")).toContainText(
      "작업은 두고 보관하기",
    );
    await setTheme(page, "light");
    await expectNoHorizontalOverflow(
      page,
      `delete-task-dialog-${wtSessionId}`,
      "session-3btn light 1440",
    );
    await expectDialogSurface(
      page,
      `delete-task-dialog-${wtSessionId}`,
      "light",
      "session-3btn light 1440",
    );
    await captureIfRequested(page, "session-archive-light-1440.png");
    await setTheme(page, "dark");
    await expectNoHorizontalOverflow(
      page,
      `delete-task-dialog-${wtSessionId}`,
      "session-3btn dark 1440",
    );
    await expectDialogSurface(
      page,
      `delete-task-dialog-${wtSessionId}`,
      "dark",
      "session-3btn dark 1440",
    );
    await captureIfRequested(page, "session-archive-dark-1440.png");

    await expectCloseRestoresFocus(page, headerDialog, moreBtn, "cancel");
    await openHeaderArchiveDialog();

    const keepResPromise = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" &&
        res.url().endsWith(`/api/sessions/${wtSessionId}/archive`),
    );
    await headerDialog.getByTestId("archive-keep-work-tasks-btn").click();
    const keepRes = await keepResPromise;
    expect(keepRes.status()).toBeLessThan(300);
    expect(keepRes.request().postDataJSON()?.workTasks).toBeUndefined();
    await expect(headerDialog).toBeHidden();
    await expect(page.getByText(/대화를 보관했어요|Chat archived/)).toBeVisible();
    await expect(
      page.getByRole("button", { name: /^(?:보관함 열기|Open the archive)$/ }),
    ).toBeVisible();

    const unarchiveRes = await apiJson(
      server.url,
      "POST",
      `/sessions/${wtSessionId}/unarchive`,
      server.token,
      {},
    );
    expect(unarchiveRes.status).toBeLessThan(300);

    await setTheme(page, "light");
    await page.goto(`${server.url}/sessions/${wtSessionId}`);
    const stopDialog = await openHeaderArchiveDialog();
    const stopResPromise = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" &&
        res.url().endsWith(`/api/sessions/${wtSessionId}/archive`),
    );
    await stopDialog.getByTestId("archive-stop-work-tasks-btn").click();
    const stopRes = await stopResPromise;
    expect(stopRes.status()).toBeLessThan(300);
    expect(stopRes.request().postDataJSON()).toMatchObject({ workTasks: "stop" });
    await expect(stopDialog).toBeHidden();

    const sessionStopDb = new DatabaseSync(join(server.home, "agentflow.db"));
    try {
      const row = sessionStopDb
        .prepare("SELECT stopped_at FROM pm_swarm_slices WHERE slice_id = ?")
        .get(sliceId) as { stopped_at?: string | null } | undefined;
      expect(row?.stopped_at).toBeTruthy();
    } finally {
      sessionStopDb.close();
    }

    await openProjectInSidebar(page, server, projectId);

    const deleteBtn = group.getByTestId(`sidebar-project-delete-${projectId}`);
    await group.locator("a").first().hover();
    await deleteBtn.click();

    const dialog = page.getByTestId(`archive-project-dialog-${projectId}`);
    await expect(dialog).toBeVisible();
    await expect(dialog.getByTestId(`open-work-task-${projectSliceId}`)).toBeVisible();
    await expect(dialog.getByTestId("archive-project-stop-work-tasks-btn")).toContainText(
      "모두 멈추고 프로젝트 제거하기",
    );

    await setTheme(page, "light");
    await expectNoHorizontalOverflow(
      page,
      `archive-project-dialog-${projectId}`,
      "proj light 1440",
    );
    await expectDialogSurface(
      page,
      `archive-project-dialog-${projectId}`,
      "light",
      "proj light 1440",
    );
    await captureIfRequested(page, "project-remove-light-1440.png");
    await setTheme(page, "dark");
    await expectNoHorizontalOverflow(page, `archive-project-dialog-${projectId}`, "proj dark 1440");
    await expectDialogSurface(
      page,
      `archive-project-dialog-${projectId}`,
      "dark",
      "proj dark 1440",
    );
    await captureIfRequested(page, "project-remove-dark-1440.png");

    await expectCloseRestoresFocus(page, dialog, deleteBtn, "cancel");
    await group.locator("a").first().hover();
    await deleteBtn.click();
    await expect(dialog).toBeVisible();

    const removeResPromise = page.waitForResponse(
      (res) =>
        (res.request().method() === "DELETE" && res.url().endsWith(`/api/projects/${projectId}`)) ||
        (res.request().method() === "POST" && res.url().endsWith("/api/af/project-remove")),
    );
    await dialog.getByTestId("archive-project-stop-work-tasks-btn").click();
    const removeRes = await removeResPromise;
    expect(removeRes.request().postDataJSON()).toMatchObject({ workTasks: "stop" });
    expect(removeRes.status()).toBeLessThan(300);

    const db = new DatabaseSync(join(server.home, "agentflow.db"));
    try {
      const row = db
        .prepare("SELECT stopped_at FROM pm_swarm_slices WHERE slice_id = ?")
        .get(projectSliceId) as { stopped_at?: string | null } | undefined;
      expect(row?.stopped_at).toBeTruthy();
    } finally {
      db.close();
    }
    await ctx.close();
  } finally {
    await server.stop();
  }
});
