import { execFileSync } from "node:child_process";
import { appendFileSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const VIEWPORTS = [
  { width: 320, height: 740 },
  { width: 1280, height: 900 },
] as const;
const THEMES = ["light", "dark"] as const;

let server: E2eServer;
let holdFile = "";
let editFile = "";

test.beforeAll(async () => {
  test.setTimeout(120_000);
  server = await startE2eServer({
    env: (base, env) => {
      holdFile = join(base, "hold-turn");
      editFile = join(base, "edit-turn");
      const script = join(base, "work-assist-provider.mjs");
      writeFileSync(
        script,
        `import { existsSync, mkdirSync, writeFileSync } from "node:fs";
const out = (v) => process.stdout.write(JSON.stringify(v) + "\\n");
if (!process.argv.includes("--version")) {
  out({ type: "thread.started", thread_id: "work-assist-" + process.pid });
  while (existsSync(${JSON.stringify(holdFile)})) {
    await new Promise((done) => setTimeout(done, 200));
  }
  if (existsSync(${JSON.stringify(editFile)})) {
    mkdirSync("migrations", { recursive: true });
    writeFileSync("migrations/0001_init.sql", "create table demo (id integer);\\n");
    mkdirSync(".github/workflows", { recursive: true });
    writeFileSync(".github/workflows/ci.yml", "name: ci\\non: push\\n");
    const changes = [
      { path: "migrations/0001_init.sql", kind: "add", diff: "+create table demo (id integer);" },
      { path: ".github/workflows/ci.yml", kind: "add", diff: "+name: ci\\n+on: push" },
    ];
    out({ type: "item.completed", item: { id: "f1", type: "file_change", status: "completed", changes } });
  }
  out({ type: "item.completed", item: { id: "m1", type: "agent_message", text: "WORK_ASSIST_REPLY" } });
  out({ type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } });
}
`,
      );
      const bin = join(base, "af-bin", "work-assist-provider");
      writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
        mode: 0o755,
      });
      return { ...env, AFDESK_TEST: "1", AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
});

test.afterAll(async () => {
  if (holdFile) rmSync(holdFile, { force: true });
  await server?.stop();
});

async function api(page: Page, method: string, path: string, data?: unknown) {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data,
  });
  expect(res.ok(), `${method} ${path}: ${await res.text()}`).toBe(true);
  return res.json();
}

async function sessionOf(page: Page, id: string) {
  const detail = await api(page, "GET", `/sessions/${id}`);
  return detail.session as { cwd: string; status: string; title: string };
}

function addWorktree(name: string) {
  const path = join(dirname(server.repo), name);
  execFileSync("git", ["worktree", "add", "-q", "-b", name, path], {
    cwd: server.repo,
    stdio: "ignore",
  });
  return path;
}

async function createSession(page: Page, projectId: string, text: string, worktreePath?: string) {
  const { sessionId } = (await api(page, "POST", "/sessions", {
    projectId,
    role: "agent",
    provider: "codex",
    input: { text },
    ...(worktreePath ? { worktreePath } : {}),
  })) as { sessionId: string };
  return sessionId;
}

async function waitForReply(page: Page, sessionId: string) {
  await expect
    .poll(async () => JSON.stringify(await api(page, "GET", `/sessions/${sessionId}/snapshot`)), {
      timeout: 30_000,
    })
    .toContain("WORK_ASSIST_REPLY");
  await expect.poll(async () => (await sessionOf(page, sessionId)).status).not.toBe("running");
}

async function applyTheme(page: Page, theme: "light" | "dark") {
  await api(page, "PATCH", "/settings", { appearance: { theme } });
  await expect(page.locator("html")).toHaveClass(
    theme === "dark" ? /(^|\s)dark(\s|$)/ : /^(?!.*(^|\s)dark(\s|$))/,
  );
}

async function measureMatrix(
  page: Page,
  name: string,
  open: () => Promise<Locator>,
  evidenceDir: string,
) {
  for (const viewport of VIEWPORTS) {
    for (const theme of THEMES) {
      await page.setViewportSize(viewport);
      const target = await open();
      await applyTheme(page, theme);
      await target.scrollIntoViewIfNeeded();
      await expect(target).toBeVisible();
      const measured = await target.evaluate((element) => {
        const box = element.getBoundingClientRect();
        const clipped = [element, ...element.querySelectorAll("*")].filter((node) => {
          const el = node as HTMLElement;
          const style = getComputedStyle(el);
          if (style.display === "inline" || el.clientWidth <= 1) return false;
          return el.scrollWidth > el.clientWidth + 1;
        }).length;
        return {
          pageOverflow: document.documentElement.scrollWidth - window.innerWidth,
          left: Math.round(box.left),
          right: Math.round(box.right),
          width: Math.round(box.width),
          clipped,
        };
      });
      console.log(`[measure] ${name} ${viewport.width} ${theme} ${JSON.stringify(measured)}`);
      expect(measured.pageOverflow).toBeLessThanOrEqual(0);
      expect(measured.left).toBeGreaterThanOrEqual(0);
      expect(measured.right).toBeLessThanOrEqual(viewport.width);
      expect(measured.clipped).toBe(0);
      await page.screenshot({
        path: join(evidenceDir, `${name}-${viewport.width}-${theme}.png`),
      });
    }
  }
}

test("work assist and phone account management render and act on the real server", async ({
  page,
}, testInfo) => {
  test.setTimeout(240_000);
  const evidenceDir = process.env.AF_EVIDENCE_DIR?.trim() || testInfo.outputDir;
  mkdirSync(evidenceDir, { recursive: true });
  const pageErrors: string[] = [];
  page.on("pageerror", (err) => pageErrors.push(err.message));

  await page.goto(server.launchUrl);
  await api(page, "POST", "/setup/complete", {});
  await api(page, "PATCH", "/settings", { appearance: { language: "ko", theme: "light" } });
  const { project } = (await api(page, "POST", "/projects", {
    source: { type: "local", path: server.repo },
  })) as { project: { id: string } };

  const toggle = page.getByTestId("mobile-account-management-toggle");
  const storedAllowance = async () =>
    (await api(page, "GET", "/settings")).mobile.allowAccountManagement;
  await page.goto(`${server.url}/settings/providers`);
  await expect(toggle).toBeEnabled();
  await expect(toggle).not.toBeChecked();
  expect(await storedAllowance()).toBe(false);
  await toggle.click();
  await expect(toggle).toBeChecked();
  await expect.poll(storedAllowance).toBe(true);
  await page.reload();
  await expect(toggle).toBeChecked();
  await measureMatrix(
    page,
    "account-management",
    async () => {
      await page.goto(`${server.url}/settings/providers`);
      await expect(toggle).toBeChecked();
      return toggle.locator("xpath=ancestor::*[.//text()[contains(., '모바일에서')]][1]");
    },
    evidenceDir,
  );
  await toggle.click();
  await expect(toggle).not.toBeChecked();
  await expect.poll(storedAllowance).toBe(false);
  await page.reload();
  await expect(toggle).toBeEnabled();
  await expect(toggle).not.toBeChecked();

  await page.setViewportSize(VIEWPORTS[1]);
  const firstCwd = addWorktree("work-assist-a");
  const secondCwd = addWorktree("work-assist-b");
  const first = await createSession(page, project.id, "first change", firstCwd);
  await waitForReply(page, first);
  const second = await createSession(page, project.id, "second change", secondCwd);
  await waitForReply(page, second);
  expect((await sessionOf(page, first)).cwd).toBe(firstCwd);
  expect((await sessionOf(page, second)).cwd).toBe(secondCwd);
  appendFileSync(join(firstCwd, "README.md"), "First chat was here.\n");
  appendFileSync(join(secondCwd, "README.md"), "Second chat was here.\n");

  const conflicts = page.getByTestId("worktree-conflict-notice");
  await measureMatrix(
    page,
    "conflict-new-session",
    async () => {
      await page.goto(`${server.url}/projects/${project.id}/new`);
      await expect(conflicts).toContainText("README.md");
      return conflicts;
    },
    evidenceDir,
  );
  await measureMatrix(
    page,
    "conflict-session",
    async () => {
      await page.goto(`${server.url}/sessions/${first}`);
      await expect(conflicts).toContainText("README.md");
      return conflicts;
    },
    evidenceDir,
  );
  await expect(conflicts.locator(`a[href="/sessions/${second}"]`)).toBeVisible();
  await expect(conflicts.locator(`a[href="/sessions/${first}"]`)).toHaveCount(0);

  writeFileSync(editFile, "");
  const risky = await createSession(page, project.id, "change the schema");
  await waitForReply(page, risky);
  rmSync(editFile);
  const briefing = page.getByTestId("diff-risk-briefing");
  await measureMatrix(
    page,
    "risk-briefing",
    async () => {
      await page.goto(`${server.url}/sessions/${risky}`);
      await expect(page.getByText("WORK_ASSIST_REPLY").first()).toBeVisible();
      await page.keyboard.press("Alt+1");
      await expect(briefing).toContainText("migrations/0001_init.sql");
      return briefing;
    },
    evidenceDir,
  );
  await expect(briefing).toHaveAttribute("data-risk-tier", "human_required");
  await expect(briefing).toContainText("DB 마이그레이션");
  await expect(briefing).toContainText(".github/workflows/ci.yml");

  writeFileSync(holdFile, "");
  const held = await createSession(page, project.id, "slow turn");
  const timing = page.getByTestId("turn-timing");
  await measureMatrix(
    page,
    "turn-timing",
    async () => {
      await page.goto(`${server.url}/sessions/${held}`);
      await expect(timing).toContainText("제한 시간");
      return timing;
    },
    evidenceDir,
  );
  const served = await api(page, "GET", `/sessions/${held}/snapshot`);
  expect(served.turnTiming.startedAtSource).toBe("agent.turn.started");
  expect(served.turnTiming.isRunDoneTruth).toBe(false);
  rmSync(holdFile);
  await waitForReply(page, held);
  await expect(timing).toHaveCount(0);

  const feedbackItem = "work-assist-feedback-item";
  seedPrFeedback(feedbackItem, first);
  const fix = page.getByTestId("inbox-pr-feedback-fix");
  await measureMatrix(
    page,
    "pr-feedback-fix",
    async () => {
      await page.goto(`${server.url}/inbox`);
      await expect(fix).toBeEnabled();
      return fix.locator("xpath=ancestor::article[1]");
    },
    evidenceDir,
  );
  const turnCount = async () =>
    (await api(page, "GET", `/sessions/${first}/snapshot`)).turns.length as number;
  const before = await turnCount();
  const clicked = page.waitForResponse((res) =>
    res.url().endsWith(`/api/inbox/${feedbackItem}/pr-feedback/fix`),
  );
  await fix.click();
  expect((await clicked).status()).toBe(202);
  await expect.poll(turnCount).toBe(before + 1);
  await expect(fix).toHaveCount(0);

  expect(pageErrors).toEqual([]);
});

function seedPrFeedback(itemId: string, sessionId: string) {
  const db = new DatabaseSync(join(server.home, "agentflow.db"));
  try {
    db.exec("PRAGMA busy_timeout = 5000;");
    const { project_id } = db
      .prepare("SELECT project_id FROM sessions WHERE id = ?")
      .get(sessionId) as { project_id: string };
    const now = new Date().toISOString();
    const pr = JSON.stringify({
      repository: "codeden-e2e/demo",
      number: 42,
      url: "https://github.com/codeden-e2e/demo/pull/42",
      state: "open",
      title: "Fix widget",
      headSha: "a".repeat(40),
    });
    db.prepare(
      "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, project_id, session_id, pr, attempts, created_at, updated_at) VALUES (?, 'pr_review', 'open', 'normal', 'needs_you', ?, ?, ?, ?, ?, 1, ?, ?)",
    ).run(
      itemId,
      "[PR #42] 체크 실패: Fix widget",
      "실패한 체크: ci/test",
      project_id,
      sessionId,
      pr,
      now,
      now,
    );
    db.prepare(
      "INSERT INTO session_pr_links (session_id, repository, pr_number, created_at) VALUES (?, 'codeden-e2e/demo', 42, ?)",
    ).run(sessionId, now);
    db.prepare(
      "INSERT INTO session_pr_feedback_deliveries (session_id, repository, pr_number, head_sha, inbox_item_id, category, summary_json, created_at, updated_at) VALUES (?, 'codeden-e2e/demo', 42, ?, ?, 'ci_failure', ?, ?, ?)",
    ).run(
      sessionId,
      "a".repeat(40),
      itemId,
      JSON.stringify({ failingChecks: ["ci/test"] }),
      now,
      now,
    );
  } finally {
    db.close();
  }
}
