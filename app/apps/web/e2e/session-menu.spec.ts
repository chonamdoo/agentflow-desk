import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

/** JSON call to the server under test with the install token. */
async function api<T>(page: Page, method: string, path: string, body?: unknown): Promise<T> {
  const res = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
    data: body,
  });
  expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
  return (await res.json()) as T;
}

type SnapshotSession = { id: string; projectId: string; role: string; archivedAt?: string | null };

/** The demo repo's project (created by an earlier spec, or here). */
async function projectId(page: Page): Promise<string> {
  const repo = env("CODEDEN_E2E_REPO");
  const snap = await api<{ projects: { id: string; path: string }[] }>(page, "GET", "/snapshot");
  const norm = (p: string) => p.replaceAll("\\", "/").toLowerCase();
  const found = snap.projects.find((p) => norm(p.path) === norm(repo));
  if (found) return found.id;
  const created = await api<{ project: { id: string } }>(page, "POST", "/projects", {
    source: { type: "local", path: repo },
  });
  return created.project.id;
}

const archivedCount = async (page: Page, project: string) => {
  const snap = await api<{ sessions: SnapshotSession[] }>(page, "GET", "/snapshot");
  return snap.sessions.filter((s) => s.projectId === project && s.role === "agent" && s.archivedAt)
    .length;
};

test("archive a session from the sidebar, find it under archived, unarchive it, delete it for good", async ({
  page,
  browser,
}) => {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await api(page, "POST", "/setup/complete");
  const project = await projectId(page);
  const title = `Archive me from the sidebar ${Date.now()}`;
  const started = await api<{ status: string; sessionId: string }>(page, "POST", "/sessions", {
    projectId: project,
    role: "agent",
    provider: "codex",
    purpose: title,
    workKey: `task:e2e-archive-${Date.now()}`,
  });
  expect(started.status).toBe("started");
  const before = await archivedCount(page, project);

  await page.evaluate((id) => {
    const state = { expandedProjects: { [id]: true } };
    localStorage.setItem("codeden.layout", JSON.stringify({ state, version: 0 }));
  }, project);
  await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${project}`);

  const sidebar = page.locator("aside").first();
  const group = sidebar.locator(`[data-project-id="${project}"]`);
  const row = group.getByTestId(`sidebar-project-task-${started.sessionId}`);
  const deleteBtn = group.getByTestId(`sidebar-project-task-delete-${started.sessionId}`);

  await test.step("archive the session from the sidebar task row", async () => {
    await expect(row).toBeVisible();
    await row.hover();
    await deleteBtn.click();
    const dialog = page.getByTestId(`delete-task-dialog-${started.sessionId}`);
    await expect(dialog).toBeVisible();
    await dialog.getByTestId("confirm-task-delete-btn").click();
    await expect(page.getByText(/대화를 보관했어요|Chat archived/)).toBeVisible();
    await expect(row).toHaveCount(0);
    await page.getByRole("button", { name: /^(?:보관함 열기|Open the archive)$/ }).click();
    await expect(page).toHaveURL(/tab=work.*archived=true/);
  });

  await test.step("the project lists it under archived", async () => {
    await page.getByTestId("project-tab-work").click();
    const archivedTab = page.getByRole("tab", {
      name: new RegExp(`^(?:보관됨|Archived) · ${before + 1}$`),
    });
    await expect(archivedTab).toBeVisible();
    await archivedTab.click();
    await expect(page).toHaveURL(/archived=true/);
    await expect(archivedTab).toHaveAttribute("aria-selected", "true");
    await expect(page.locator("main").getByText(title)).toBeVisible();
  });

  await test.step("unarchive brings it back to the sidebar", async () => {
    await page
      .getByRole("button", { name: new RegExp(`^(?:Unarchive|보관 해제) ${title}$`) })
      .click();
    await expect(
      page.getByText(
        (await page.locator("html").getAttribute("lang")) === "ko"
          ? "대화를 사이드바에 복구했어요"
          : "Session restored to the sidebar",
        { exact: true },
      ),
    ).toBeVisible();
    await expect(row).toBeVisible();
    await expect(page.locator("main").getByText(title)).toHaveCount(0);
    expect(await archivedCount(page, project)).toBe(before);
  });

  await test.step("the archive dialog fits a phone-width screen", async () => {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(`${env("CODEDEN_E2E_URL")}/projects`);
    await page.getByRole("button", { name: /^(?:메뉴 열기|Open menu)$/ }).click();
    await page
      .getByTestId(`sidebar-project-task-delete-${started.sessionId}`)
      .last()
      .click({ force: true });
    const dialog = page.getByTestId(`delete-task-dialog-${started.sessionId}`);
    await expect(dialog.getByTestId("confirm-task-delete-btn")).toBeVisible();
    expect(await dialog.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
  });

  await api(page, "POST", `/sessions/${started.sessionId}/stop`, {});

  await test.step("delete permanently removes it here and on another open page", async () => {
    await page.setViewportSize({ width: 1440, height: 900 });
    const otherContext = await browser.newContext();
    try {
      const otherPage = await otherContext.newPage();
      await otherPage.goto(env("CODEDEN_E2E_LAUNCH_URL"));
      await otherPage.goto(`${env("CODEDEN_E2E_URL")}/sessions/${started.sessionId}`);
      await expect(otherPage.getByRole("heading", { name: title }).first()).toBeVisible();

      await row.click({ button: "right" });
      await page.getByRole("menuitem", { name: /^(?:영구 삭제|Delete permanently)/ }).click();
      const dialog = page.getByTestId(`permanent-delete-dialog-${started.sessionId}`);
      await expect(dialog).toContainText(title);
      await dialog.getByTestId("confirm-permanent-delete-btn").click();
      await expect(page.getByText(/대화를 삭제했어요|Conversation deleted/)).toBeVisible();
      await expect(row).toHaveCount(0);

      await expect(
        otherPage.getByText(
          /다른 기기에서 이 대화가 삭제됐어요|This conversation was deleted on another device/,
        ),
      ).toBeVisible();
      await expect(otherPage).not.toHaveURL(new RegExp(started.sessionId));

      const gone = await page.request.get(
        `${env("CODEDEN_E2E_URL")}/api/sessions/${started.sessionId}`,
        { headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` } },
      );
      expect(gone.status()).toBe(404);
      await page.reload();
      await expect(group).toBeVisible();
      await expect(row).toHaveCount(0);
    } finally {
      await otherContext.close();
    }
  });
});

test("archived Korean list hides unarchive on PM rows, opens archived PM, and keeps 3-button rows within narrow widths", async ({
  page,
}) => {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await api(page, "POST", "/setup/complete");
  await api(page, "PATCH", "/settings", { appearance: { language: "ko", theme: "light" } });
  const repo = env("CODEDEN_E2E_REPO");
  const project = await projectId(page);
  const evidenceDir = process.env.AF_EVIDENCE_DIR;
  if (evidenceDir) {
    mkdirSync(evidenceDir, { recursive: true });
  }

  const parent = mkdtempSync(join(tmpdir(), "af-e2e-arch-row-"));
  const worktreePath = join(parent, "wt");
  const branch = `e2e-arch-row-${Date.now()}`;
  execFileSync("git", ["worktree", "add", "-b", branch, worktreePath], {
    cwd: repo,
    stdio: "pipe",
  });

  try {
    const pm = await api<{ session: { id: string } }>(
      page,
      "POST",
      `/orchestration/projects/${encodeURIComponent(project)}/pm`,
      {},
    );
    await api(page, "POST", `/sessions/${pm.session.id}/archive`, {});

    const wtTitle = `보관 워크트리 작업 제목 확인용 긴 이름 ${Date.now()}`;
    const wt = await api<{ status: string; sessionId: string }>(page, "POST", "/sessions", {
      projectId: project,
      role: "agent",
      provider: "codex",
      purpose: wtTitle,
      workKey: `task:e2e-arch-wt-${Date.now()}`,
      worktreePath,
      owned: true,
      managed: true,
      origin: "desk_created",
      worktreeOrigin: "desk_created",
    });
    expect(wt.status).toBe("started");
    await api(page, "POST", `/sessions/${wt.sessionId}/archive`, { force: true });

    await page.evaluate(() => {
      localStorage.setItem("codeden.locale", JSON.stringify({ state: { lang: "ko" }, version: 0 }));
    });
    const archivedUrl = `${env("CODEDEN_E2E_URL")}/projects/${encodeURIComponent(project)}?tab=work&archived=true`;
    await page.setViewportSize({ width: 320, height: 844 });
    await page.goto(archivedUrl);

    const pmRow = page.locator(`[data-session-id="${pm.session.id}"]`);
    const wtRow = page.locator(`[data-session-id="${wt.sessionId}"]`);
    await expect(pmRow).toBeVisible();
    await expect(wtRow).toBeVisible();

    await expect(pmRow.getByText("읽기 전용")).toBeVisible();
    await expect(pmRow.getByRole("link", { name: /^열기 / })).toBeVisible();
    await expect(pmRow.getByRole("button", { name: /^보관 해제 / })).toHaveCount(0);

    await expect(wtRow.getByTestId(`review-worktree-removal-${wt.sessionId}`)).toBeVisible();
    await expect(wtRow.getByRole("link", { name: /^열기 / })).toBeVisible();
    await expect(wtRow.getByRole("button", { name: /^보관 해제 / })).toBeVisible();

    const checkRowLayout = async (width: number) => {
      await page.setViewportSize({ width, height: 844 });
      await expect(wtRow).toBeVisible();
      const metrics = await wtRow.evaluate((el) => {
        const titleLink = el.querySelector('a[href*="/sessions/"]');
        const titleWidth = titleLink ? titleLink.getBoundingClientRect().width : 0;
        const rowOverflow = el.scrollWidth - el.clientWidth;
        const docOverflow =
          document.documentElement.scrollWidth - document.documentElement.clientWidth;
        return { titleWidth, rowOverflow, docOverflow };
      });
      expect(metrics.rowOverflow, `row overflow at ${width}px`).toBe(0);
      expect(metrics.docOverflow, `doc overflow at ${width}px`).toBe(0);
      expect(metrics.titleWidth, `title width at ${width}px`).toBeGreaterThan(80);
    };

    await checkRowLayout(320);
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "archived-light-320.png") });
    }
    await checkRowLayout(360);
    await checkRowLayout(390);

    await page.setViewportSize({ width: 1440, height: 900 });
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "archived-light-1440.png") });
    }

    await api(page, "PATCH", "/settings", { appearance: { language: "ko", theme: "dark" } });
    await page.setViewportSize({ width: 320, height: 844 });
    await page.goto(archivedUrl);
    await expect(wtRow).toBeVisible();
    await expect(page.locator("html")).toHaveClass(/dark/);
    await checkRowLayout(320);
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "archived-dark-320.png") });
    }

    await page.setViewportSize({ width: 1440, height: 900 });
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "archived-dark-1440.png") });
    }

    await pmRow.getByRole("link", { name: /^열기 / }).click();
    await expect(page).toHaveURL(new RegExp(`/sessions/${pm.session.id}`));
  } finally {
    try {
      execFileSync("git", ["worktree", "remove", "--force", worktreePath], {
        cwd: repo,
        stdio: "pipe",
      });
    } catch {}
    try {
      execFileSync("git", ["branch", "-D", branch], { cwd: repo, stdio: "pipe" });
    } catch {}
    try {
      rmSync(parent, { recursive: true, force: true });
    } catch {}
    await api(page, "PATCH", "/settings", { appearance: { language: "en", theme: "light" } });
  }
});

test("archived agent session replaces the composer with a restore notice and recovers after unarchive", async ({
  page,
}) => {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await api(page, "POST", "/setup/complete");
  await api(page, "PATCH", "/settings", { appearance: { language: "ko", theme: "light" } });
  const project = await projectId(page);
  const snap = await api<{ runner: { providers: { id: string }[] } }>(page, "GET", "/snapshot");
  const provider = snap.runner.providers[0]?.id ?? "codex";
  const started = await api<{ status: string; sessionId: string }>(page, "POST", "/sessions", {
    projectId: project,
    role: "agent",
    provider,
    purpose: `Archived composer guard ${Date.now()}`,
    workKey: `task:e2e-archived-composer-${Date.now()}`,
  });
  expect(started.status).toBe("started");

  await api(page, "POST", `/sessions/${started.sessionId}/archive`, { force: false });

  const sendWhileArchived = await page.request.fetch(
    `${env("CODEDEN_E2E_URL")}/api/sessions/${started.sessionId}/messages`,
    {
      method: "POST",
      headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
      data: { input: { text: "blocked message" }, whenBusy: "queue" },
    },
  );
  expect(sendWhileArchived.status()).toBe(409);
  expect(await sendWhileArchived.text()).toContain("session_archived");

  const evidenceDir = process.env.AF_EVIDENCE_DIR;
  if (evidenceDir) {
    mkdirSync(evidenceDir, { recursive: true });
  }
  await page.evaluate(() => {
    localStorage.setItem("codeden.locale", JSON.stringify({ state: { lang: "ko" }, version: 0 }));
  });
  const sessionUrl = `${env("CODEDEN_E2E_URL")}/sessions/${started.sessionId}`;
  await page.setViewportSize({ width: 320, height: 844 });
  await page.goto(sessionUrl);
  const main = page.getByRole("main");
  const notice = main.getByRole("status").filter({
    hasText: /보관된 대화라 읽기 전용|This session is archived and read-only/,
  });
  await expect(notice).toBeVisible();
  await expect(main.getByRole("combobox", { name: /^(?:메시지|Message)$/ })).toHaveCount(0);
  if (evidenceDir) {
    expect(await notice.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
    await page.screenshot({ path: join(evidenceDir, "archived-composer-light-320.png") });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.screenshot({ path: join(evidenceDir, "archived-composer-light-1440.png") });
    await api(page, "PATCH", "/settings", { appearance: { language: "ko", theme: "dark" } });
    await page.setViewportSize({ width: 320, height: 844 });
    await page.goto(sessionUrl);
    await expect(notice).toBeVisible();
    await expect(page.locator("html")).toHaveClass(/dark/);
    expect(await notice.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
    await page.screenshot({ path: join(evidenceDir, "archived-composer-dark-320.png") });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.screenshot({ path: join(evidenceDir, "archived-composer-dark-1440.png") });
  }

  await main.getByRole("button", { name: /^(?:보관 해제|Unarchive)$/ }).click();
  await expect(main.getByRole("combobox", { name: /^(?:메시지|Message)$/ })).toBeVisible();

  const afterRestore = await api<{ session: SnapshotSession }>(
    page,
    "GET",
    `/sessions/${started.sessionId}`,
  );
  expect(afterRestore.session.archivedAt).toBeNull();

  await api(page, "POST", `/sessions/${started.sessionId}/stop`, {});
  await api(page, "PATCH", "/settings", { appearance: { language: "en", theme: "light" } });
});
