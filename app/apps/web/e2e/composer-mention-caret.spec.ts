import { Snapshot } from "@codeden/contracts";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const FOLLOW_UP = "U07 real mention and attachment persistence";
const EXPECTED_MESSAGE = `@README.md ${FOLLOW_UP}`;

interface SessionDetailResponse {
  items?: Array<{
    item?: {
      kind?: string;
      input?: {
        text?: string;
      };
    };
  }>;
  queuedMessages?: unknown[];
}

let server: E2eServer;

async function expectNoShortcutButtons(page: Page) {
  const box = page.locator("fieldset.message-box").first();
  await expect(box).toBeVisible({ timeout: 15_000 });
  await expect(box.locator(".message-shortcuts")).toHaveCount(0);
  await expect(box.getByRole("button", { name: /^@\s*(멘션|Mention)$/ })).toHaveCount(0);
  await expect(box.getByRole("button", { name: /^\/\s*(스킬|Skills)$/ })).toHaveCount(0);
}

test.describe("real af-desk-server composer mention caret determinism (#1169)", () => {
  test.beforeAll(async () => {
    test.setTimeout(120_000);
    server = await startE2eServer();
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("preserves exact predetermined text after 0ms post-mention typing, F5 reload, and real server send", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    const authHeaders = { authorization: `Bearer ${server.token}` };
    const setupRes = await page.request.fetch(`${server.url}/api/setup/complete`, {
      method: "POST",
      headers: authHeaders,
      data: {},
    });
    expect(setupRes.status()).toBeLessThan(300);

    const projectRes = await page.request.fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers: authHeaders,
      data: { name: "Mention Caret E2E", path: server.repo, defaultBranch: "main" },
    });
    expect(projectRes.status(), await projectRes.text()).toBe(201);
    const { project } = (await projectRes.json()) as { project: { id: string } };

    const origin = new URL(server.url).origin;
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${origin}/auth/callback?token=${encodeURIComponent(server.token)}`, {
      waitUntil: "networkidle",
    });

    const browserAuthCheck = await page.evaluate(async (expectedProjectId) => {
      const [settingsRes, snapshotRes] = await Promise.all([
        fetch("/api/settings"),
        fetch("/api/snapshot"),
      ]);
      const snapshot = snapshotRes.ok ? await snapshotRes.json() : null;
      return {
        settingsStatus: settingsRes.status,
        snapshotStatus: snapshotRes.status,
        snapshot,
        hasProject: Boolean(
          snapshot &&
            Array.isArray((snapshot as { projects?: { id: string }[] }).projects) &&
            (snapshot as { projects: { id: string }[] }).projects.some(
              (p) => p.id === expectedProjectId,
            ),
        ),
      };
    }, project.id);
    expect(browserAuthCheck.settingsStatus).toBe(200);
    expect(browserAuthCheck.snapshotStatus).toBe(200);
    expect(browserAuthCheck.hasProject).toBe(true);
    const preSessionSnapshot = Snapshot.safeParse(browserAuthCheck.snapshot);
    expect(
      preSessionSnapshot.success,
      preSessionSnapshot.success ? "" : JSON.stringify(preSessionSnapshot.error.issues.slice(0, 5)),
    ).toBe(true);

    await page.goto(`${origin}/projects/${encodeURIComponent(project.id)}/new`);
    await expectNoShortcutButtons(page);
    const newTextarea = page.locator("fieldset textarea").first();
    await expect(newTextarea).toBeVisible({ timeout: 15_000 });
    await newTextarea.click();
    await page.keyboard.type("@", { delay: 10 });

    const newReadmeOption = page.locator('[role="listbox"] [role="option"]', {
      hasText: "README.md",
    });
    await expect(newReadmeOption.first()).toBeVisible({ timeout: 10_000 });
    await newReadmeOption.first().click();

    const newPostMention = await newTextarea.evaluate((el) => {
      const ta = el as HTMLTextAreaElement;
      return { value: ta.value, start: ta.selectionStart, end: ta.selectionEnd };
    });
    expect(newPostMention.value).toBe("@README.md ");
    expect(newPostMention.start).toBe("@README.md ".length);
    expect(newPostMention.end).toBe("@README.md ".length);

    await page.keyboard.type(FOLLOW_UP, { delay: 0 });
    expect(await newTextarea.inputValue()).toBe(EXPECTED_MESSAGE);

    await page.reload({ waitUntil: "networkidle" });
    await expect(newTextarea).toBeVisible({ timeout: 15_000 });
    expect(await newTextarea.inputValue()).toBe(EXPECTED_MESSAGE);

    const sessionRes = await page.request.fetch(`${server.url}/api/sessions`, {
      method: "POST",
      headers: authHeaders,
      data: {
        projectId: project.id,
        provider: "claude",
        model: "claude-sonnet-4-6",
        purpose: "caret-determinism",
        role: "agent",
        workKey: "issue:1169",
        autonomy: "supervised",
        cwd: server.repo,
      },
    });
    expect(sessionRes.status(), await sessionRes.text()).toBe(201);
    const { session } = (await sessionRes.json()) as { session: { id: string } };

    const postSessionSnapshotRes = await page.request.fetch(`${server.url}/api/snapshot`, {
      headers: authHeaders,
    });
    expect(postSessionSnapshotRes.status()).toBe(200);
    const postSessionSnapshot = Snapshot.safeParse(await postSessionSnapshotRes.json());
    expect(
      postSessionSnapshot.success,
      postSessionSnapshot.success
        ? ""
        : JSON.stringify(postSessionSnapshot.error.issues.slice(0, 5)),
    ).toBe(true);

    await page.goto(`${origin}/sessions/${encodeURIComponent(session.id)}`);
    await expectNoShortcutButtons(page);
    const sessionTextarea = page.locator("fieldset textarea").first();
    await expect(sessionTextarea).toBeVisible({ timeout: 15_000 });
    await sessionTextarea.click();
    await page.keyboard.type("@", { delay: 10 });

    const sessionReadmeOption = page.locator('[role="listbox"] [role="option"]', {
      hasText: "README.md",
    });
    await expect(sessionReadmeOption.first()).toBeVisible({ timeout: 10_000 });
    await sessionReadmeOption.first().click();

    const sessionPostMention = await sessionTextarea.evaluate((el) => {
      const ta = el as HTMLTextAreaElement;
      return { value: ta.value, start: ta.selectionStart, end: ta.selectionEnd };
    });
    expect(sessionPostMention.value).toBe("@README.md ");
    expect(sessionPostMention.start).toBe("@README.md ".length);
    expect(sessionPostMention.end).toBe("@README.md ".length);

    await page.keyboard.type(FOLLOW_UP, { delay: 0 });
    expect(await sessionTextarea.inputValue()).toBe(EXPECTED_MESSAGE);

    const sendRespPromise = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" &&
        res.url().endsWith(`/api/sessions/${encodeURIComponent(session.id)}/messages`),
      { timeout: 15_000 },
    );
    await page.keyboard.press("Enter");
    const sendResp = await sendRespPromise;
    expect(sendResp.status()).toBe(200);

    let persistedUserTexts: string[] = [];
    await expect
      .poll(
        async () => {
          const detailRes = await page.request.fetch(
            `${server.url}/api/sessions/${encodeURIComponent(session.id)}`,
            { headers: authHeaders },
          );
          if (!detailRes.ok()) return 0;
          const detail = (await detailRes.json()) as SessionDetailResponse;
          persistedUserTexts = (detail.items ?? [])
            .filter((entry) => entry.item?.kind === "user_message")
            .map((entry) => entry.item?.input?.text ?? "");
          return persistedUserTexts.length;
        },
        { timeout: 15_000 },
      )
      .toBe(1);

    expect(persistedUserTexts).toEqual([EXPECTED_MESSAGE]);
    expect(pageErrors).toEqual([]);
  });

  test("shows bots before 300ms /files response and caps rapid 5-char /files requests", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    const authHeaders = { authorization: `Bearer ${server.token}` };
    const setupRes = await page.request.fetch(`${server.url}/api/setup/complete`, {
      method: "POST",
      headers: authHeaders,
      data: {},
    });
    expect(setupRes.status()).toBeLessThan(300);

    const projectRes = await page.request.fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers: authHeaders,
      data: { name: "Mention Perf E2E", path: server.repo, defaultBranch: "main" },
    });
    expect(projectRes.status(), await projectRes.text()).toBe(201);
    const { project } = (await projectRes.json()) as { project: { id: string } };

    for (const bot of [
      {
        botId: "mention-alpha-bot",
        slug: "mention-alpha-bot",
        displayName: "Alpha Mention Bot",
        role: "coordinator",
        agentHarness: "claude",
        model: "claude-sonnet-4-6",
      },
      {
        botId: "mention-beta-bot",
        slug: "mention-beta-bot",
        displayName: "Beta Mention Bot",
        role: "coding",
        agentHarness: "claude",
        model: "claude-sonnet-4-6",
      },
    ]) {
      const botRes = await page.request.fetch(`${server.url}/api/bots`, {
        method: "POST",
        headers: authHeaders,
        data: bot,
      });
      expect(botRes.status(), await botRes.text()).toBe(201);
    }

    const sessionRes = await page.request.fetch(`${server.url}/api/sessions`, {
      method: "POST",
      headers: authHeaders,
      data: {
        projectId: project.id,
        provider: "claude",
        model: "claude-sonnet-4-6",
        purpose: "mention-perf-3308",
        role: "orchestrator",
        workKey: "issue:3308",
        autonomy: "supervised",
        cwd: server.repo,
      },
    });
    expect(sessionRes.status(), await sessionRes.text()).toBe(201);
    const { session } = (await sessionRes.json()) as { session: { id: string } };

    const origin = new URL(server.url).origin;
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${origin}/auth/callback?token=${encodeURIComponent(server.token)}`, {
      waitUntil: "networkidle",
    });

    const sessionFilesPath = `/api/sessions/${encodeURIComponent(session.id)}/files`;
    const sessionCommandsPath = `/api/sessions/${encodeURIComponent(session.id)}/commands`;
    let sessionCommandsRequests = 0;
    let sessionFilesResponses = 0;
    page.on("request", (req) => {
      if (new URL(req.url()).pathname === sessionCommandsPath) {
        sessionCommandsRequests += 1;
      }
    });
    page.on("response", (res) => {
      if (new URL(res.url()).pathname === sessionFilesPath) {
        sessionFilesResponses += 1;
      }
    });
    await page.route(`**${sessionFilesPath}`, async (route) => {
      await new Promise((resolve) => setTimeout(resolve, 300));
      await route.continue().catch(() => undefined);
    });

    await page.goto(`${origin}/sessions/${encodeURIComponent(session.id)}`);
    const sessionTextarea = page.locator("fieldset textarea").first();
    await expect(sessionTextarea).toBeVisible({ timeout: 15_000 });
    expect(sessionCommandsRequests).toBe(0);

    const [botsPrefetchRes, commandsPrefetchRes] = await Promise.all([
      page.waitForResponse(
        (res) => res.request().method() === "GET" && new URL(res.url()).pathname === "/api/bots",
        { timeout: 10_000 },
      ),
      page.waitForResponse(
        (res) =>
          res.request().method() === "GET" && new URL(res.url()).pathname === sessionCommandsPath,
        { timeout: 10_000 },
      ),
      sessionTextarea.click(),
    ]);
    expect(botsPrefetchRes.status()).toBe(200);
    expect(commandsPrefetchRes.status()).toBe(200);

    await page.keyboard.type("@", { delay: 0 });
    const alphaBotOption = page.locator('[role="listbox"] [role="option"]', {
      hasText: "Alpha Mention Bot",
    });
    const betaBotOption = page.locator('[role="listbox"] [role="option"]', {
      hasText: "Beta Mention Bot",
    });
    await expect(alphaBotOption.first()).toBeVisible({ timeout: 5_000 });
    await expect(betaBotOption.first()).toBeVisible({ timeout: 5_000 });
    expect(sessionFilesResponses).toBe(0);

    const betaIndex = Number(await betaBotOption.first().getAttribute("data-index"));
    const alphaIndex = Number(await alphaBotOption.first().getAttribute("data-index"));
    const lowerIndex = Math.max(alphaIndex, betaIndex);
    const lowerName = alphaIndex > betaIndex ? "Alpha Mention Bot" : "Beta Mention Bot";
    expect(lowerIndex).toBeGreaterThan(0);
    for (let step = 0; step < lowerIndex; step += 1) await page.keyboard.press("ArrowDown");
    const selectedOption = page.locator('[role="listbox"] [role="option"][aria-selected="true"]');
    await expect(selectedOption).toContainText(lowerName);

    const sessionReadmeOption = page.locator('[role="listbox"] [role="option"]', {
      hasText: "README.md",
    });
    await expect(sessionReadmeOption.first()).toBeVisible({ timeout: 10_000 });
    await expect(selectedOption).toContainText(lowerName);

    const projectFilesPath = `/api/projects/${encodeURIComponent(project.id)}/files`;
    let projectFilesRequests = 0;
    await page.route(`**${projectFilesPath}`, async (route) => {
      projectFilesRequests += 1;
      await new Promise((resolve) => setTimeout(resolve, 300));
      await route.continue().catch(() => undefined);
    });

    await page.goto(`${origin}/projects/${encodeURIComponent(project.id)}/new`);
    const newTextarea = page.locator("fieldset textarea").first();
    await expect(newTextarea).toBeVisible({ timeout: 15_000 });
    await newTextarea.click();
    await page.keyboard.type("@readm", { delay: 10 });

    const newReadmeOption = page.locator('[role="listbox"] [role="option"]', {
      hasText: "README.md",
    });
    await expect(newReadmeOption.first()).toBeVisible({ timeout: 10_000 });
    expect(projectFilesRequests).toBeGreaterThanOrEqual(1);
    expect(projectFilesRequests).toBeLessThanOrEqual(2);
    expect(pageErrors).toEqual([]);
  });
});
