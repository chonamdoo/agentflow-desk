import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import { startE2eServer } from "./support/server";

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

async function api<T>(
  page: Page,
  baseUrl: string,
  token: string,
  method: string,
  path: string,
  body?: unknown,
): Promise<T> {
  const res = await page.request.fetch(`${baseUrl}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${token}` },
    data: body,
  });
  expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
  return (await res.json()) as T;
}

async function ensureProjectId(
  page: Page,
  baseUrl: string,
  token: string,
  repo: string,
): Promise<string> {
  const snap = await api<{ projects: { id: string; path: string }[] }>(
    page,
    baseUrl,
    token,
    "GET",
    "/snapshot",
  );
  const norm = (p: string) => p.replaceAll("\\", "/").toLowerCase();
  const found = snap.projects.find((p) => norm(p.path) === norm(repo));
  if (found) return found.id;
  const created = await api<{ project: { id: string } }>(
    page,
    baseUrl,
    token,
    "POST",
    "/projects",
    {
      source: { type: "local", path: repo },
    },
  );
  return created.project.id;
}

function writeSlowStreamProviderStub(baseDir: string): string {
  const stubScript = join(baseDir, "c03-slow-provider.mjs");
  const scriptSource = [
    "const args = process.argv.slice(2);",
    'let stdinText = "";',
    'process.stdin.setEncoding("utf8");',
    'process.stdin.on("data", (chunk) => { stdinText += chunk; });',
    "const finish = () => {",
    '  const combined = args.join(" ") + " " + stdinText;',
    '  const isSlow = combined.includes("[slow-stream]") && !combined.includes("retry-after-cancel");',
    '  if (args.includes("exec")) {',
    '    process.stdout.write(JSON.stringify({ type: "thread.started", thread_id: "e2e-c03-thread" }) + "\\n");',
    "    if (isSlow) {",
    '      process.stdout.write(JSON.stringify({ type: "item.started", item: { id: "m-slow-1", type: "agent_message", text: "chunk-1-before-disconnect" } }) + "\\n");',
    "      setTimeout(() => {",
    '        process.stdout.write(JSON.stringify({ type: "item.completed", item: { id: "m-slow-1", type: "agent_message", text: "LATE_UNEXPECTED_COMPLETION" } }) + "\\n");',
    '        process.stdout.write(JSON.stringify({ type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } }) + "\\n");',
    "        process.exit(0);",
    "      }, 15000);",
    "      return;",
    "    }",
    '    const reply = combined.includes("retry-after-cancel") ? "retry-after-cancel-done" : "ok";',
    '    process.stdout.write(JSON.stringify({ type: "item.completed", item: { id: "m-fast-1", type: "agent_message", text: reply } }) + "\\n");',
    '    process.stdout.write(JSON.stringify({ type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } }) + "\\n");',
    "    process.exit(0);",
    "    return;",
    "  }",
    '  process.stdout.write(JSON.stringify({ type: "result", subtype: "success", session_id: "e2e-c03-session", result: "ok" }) + "\\n");',
    "  process.exit(0);",
    "};",
    "if (process.stdin.isTTY) {",
    "  finish();",
    "} else {",
    "  let done = false;",
    "  const once = () => { if (!done) { done = true; finish(); } };",
    '  process.stdin.once("end", once);',
    "  setTimeout(once, 150);",
    "}",
  ].join("\n");
  writeFileSync(stubScript, `${scriptSource}\n`, "utf8");
  const wrapperPath = join(baseDir, "c03-slow-provider");
  const escaped = [process.execPath, stubScript]
    .map((arg) => `'${arg.replaceAll("'", "'\\''")}'`)
    .join(" ");
  writeFileSync(wrapperPath, `#!/bin/sh\nexec ${escaped} "$@"\n`, { mode: 0o755 });
  return wrapperPath;
}

test("C03 #822 offline send preserves draft with zero requests, reconnect fires zero phantom auto-sends, and explicit retry sends once", async ({
  browser,
}) => {
  const baseUrl = env("CODEDEN_E2E_URL");
  const launchUrl = env("CODEDEN_E2E_LAUNCH_URL");
  const token = env("CODEDEN_E2E_TOKEN");
  const repo = env("CODEDEN_E2E_REPO");

  const context = await browser.newContext({
    viewport: { width: 390, height: 844 },
    hasTouch: true,
    isMobile: true,
  });
  const page = await context.newPage();

  try {
    await page.goto(launchUrl);
    await api(page, baseUrl, token, "POST", "/setup/complete", {});
    await api(page, baseUrl, token, "PATCH", "/settings", {
      providers: { orchestrator: { provider: "codex" }, pm: { provider: "codex" } },
    });
    const projectId = await ensureProjectId(page, baseUrl, token, repo);

    await page.goto(`${baseUrl}/projects/${projectId}/pm`);
    const textarea = page.getByLabel(/^(Message|메시지)$/);
    await expect(textarea).toBeVisible();

    await textarea.fill("Initial PM baseline turn");
    await textarea.press("Enter");
    await expect(page.getByText("Initial PM baseline turn").first()).toBeVisible({
      timeout: 30_000,
    });
    await expect(page.getByRole("button", { name: "답변 멈추기" })).toHaveCount(0, {
      timeout: 30_000,
    });

    const postRequests: { phase: string; url: string }[] = [];
    let phase = "offline";
    page.on("request", (req) => {
      if (
        req.method() === "POST" &&
        /\/api\/(orchestration\/projects\/[^/]+\/pm\/messages|sessions\/[^/]+\/messages)/.test(
          req.url(),
        )
      ) {
        postRequests.push({ phase, url: req.url() });
      }
    });

    const offlineDraft = "Offline draft must not auto-send on reconnect 822";
    await textarea.fill(offlineDraft);
    await context.setOffline(true);

    const sendButton = page.getByRole("button", { name: /^(Send|전송|보내기)$/ });
    await sendButton.click();
    await textarea.press("Enter");

    await expectComposerValue(textarea, offlineDraft);
    expect(postRequests.filter((r) => r.phase === "offline")).toHaveLength(0);

    phase = "reconnected";
    await context.setOffline(false);
    await page.waitForTimeout(1500);

    expect(postRequests.filter((r) => r.phase === "reconnected")).toHaveLength(0);
    await expectComposerValue(textarea, offlineDraft);

    phase = "explicit-retry";
    await sendButton.click();
    await expectComposerValue(textarea, "");
    await expect
      .poll(() => postRequests.filter((r) => r.phase === "explicit-retry").length, {
        timeout: 15_000,
      })
      .toBe(1);
    await expect(page.getByText(offlineDraft).first()).toBeVisible({ timeout: 30_000 });
    await expect(page.getByRole("button", { name: "답변 멈추기" })).toHaveCount(0, {
      timeout: 30_000,
    });
    expect(postRequests.filter((r) => r.phase === "explicit-retry")).toHaveLength(1);
  } finally {
    await context.close();
  }
});

test("C03 #822 disconnected stream reconnect cancel stops running turn without revival and allows single explicit retry", async ({
  browser,
}) => {
  const server = await startE2eServer({
    legacyFixture: true,
    env: (base, baseEnv) => ({
      ...baseEnv,
      AFDESK_TEST_PROVIDER_BIN: writeSlowStreamProviderStub(base),
    }),
  });
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  const page = await context.newPage();

  try {
    await page.goto(server.launchUrl);
    await api(page, server.url, server.token, "POST", "/setup/complete", {});
    const projectId = await ensureProjectId(page, server.url, server.token, server.repo);

    const started = await api<{ status: string; sessionId: string }>(
      page,
      server.url,
      server.token,
      "POST",
      "/sessions",
      {
        projectId,
        provider: "codex",
        purpose: "C03 disconnect cancel test",
        input: { text: "start streaming [slow-stream]" },
      },
    );
    expect(started.status).toBe("started");

    const interruptRequests: string[] = [];
    const retryPosts: string[] = [];
    page.on("request", (req) => {
      if (
        req.method() === "POST" &&
        req.url().endsWith(`/api/sessions/${started.sessionId}/interrupt`)
      ) {
        interruptRequests.push(req.url());
      }
      if (
        req.method() === "POST" &&
        /\/api\/(sessions\/[^/]+\/messages|orchestration\/projects\/[^/]+\/pm\/messages)$/.test(
          req.url(),
        )
      ) {
        retryPosts.push(req.url());
      }
    });

    await page.goto(`${server.url}/sessions/${started.sessionId}`);
    const stopButton = page.getByRole("button", { name: "답변 멈추기" });
    await expect(stopButton).toBeVisible({ timeout: 30_000 });

    await context.setOffline(true);
    await stopButton.click();
    expect(interruptRequests).toHaveLength(0);

    await context.setOffline(false);
    await page.waitForTimeout(1000);
    expect(interruptRequests).toHaveLength(0);

    await stopButton.click();
    await expect.poll(() => interruptRequests.length, { timeout: 15_000 }).toBe(1);
    await expect(stopButton).toHaveCount(0, { timeout: 30_000 });

    const snapAfterCancel = await api<{
      turns: { status: string }[];
    }>(page, server.url, server.token, "GET", `/sessions/${started.sessionId}/snapshot`);
    expect(snapAfterCancel.turns.some((t) => t.status === "running")).toBe(false);

    const textarea = page.getByLabel(/^(Message|메시지)$/);
    await textarea.fill("retry-after-cancel");
    await textarea.press("Enter");
    await expect.poll(() => retryPosts.length, { timeout: 15_000 }).toBe(1);
    await expect(page.getByText("retry-after-cancel-done").first()).toBeVisible({
      timeout: 30_000,
    });
    expect(retryPosts).toHaveLength(1);
    await expect(page.getByText("LATE_UNEXPECTED_COMPLETION")).toHaveCount(0);
  } finally {
    await context.close();
    await server.stop();
  }
});

test("C03 #822 wide web (1280x800) NewSessionPage offline Enter preserves draft, reconnect fires zero phantom POST /api/sessions, and explicit retry starts once", async ({
  browser,
}) => {
  const baseUrl = env("CODEDEN_E2E_URL");
  const launchUrl = env("CODEDEN_E2E_LAUNCH_URL");
  const token = env("CODEDEN_E2E_TOKEN");
  const repo = env("CODEDEN_E2E_REPO");

  const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
  const page = await context.newPage();

  try {
    await page.goto(launchUrl);
    await api(page, baseUrl, token, "POST", "/setup/complete", {});
    const projectId = await ensureProjectId(page, baseUrl, token, repo);

    const beforeSnap = await api<{ sessions: { id: string }[] }>(
      page,
      baseUrl,
      token,
      "GET",
      "/snapshot",
    );
    const beforeCount = beforeSnap.sessions.length;

    await page.goto(`${baseUrl}/projects/${projectId}/new`);
    const textarea = page.getByLabel(/^(Message|메시지)$/);
    await expect(textarea).toBeVisible();

    const sessionPosts: { phase: string; url: string }[] = [];
    let phase = "offline";
    page.on("request", (req) => {
      if (req.method() === "POST" && /\/api\/sessions$/.test(req.url())) {
        sessionPosts.push({ phase, url: req.url() });
      }
    });

    const draftText = "Offline new session draft 822 must stay intact";
    await textarea.fill(draftText);
    await context.setOffline(true);

    await textarea.press("Enter");
    const sendButton = page.getByRole("button", { name: /^(Send|전송|보내기)$/ });
    await sendButton.click();

    await expectComposerValue(textarea, draftText);
    expect(sessionPosts.filter((r) => r.phase === "offline")).toHaveLength(0);

    phase = "reconnected";
    await context.setOffline(false);
    await page.waitForTimeout(1500);

    expect(sessionPosts.filter((r) => r.phase === "reconnected")).toHaveLength(0);
    await expectComposerValue(textarea, draftText);
    expect(page.url()).toContain(`/projects/${projectId}/new`);

    const reconnectSnap = await api<{ sessions: { id: string }[] }>(
      page,
      baseUrl,
      token,
      "GET",
      "/snapshot",
    );
    expect(reconnectSnap.sessions.length).toBe(beforeCount);

    phase = "explicit-retry";
    await sendButton.click();
    await expect
      .poll(() => sessionPosts.filter((r) => r.phase === "explicit-retry").length, {
        timeout: 15_000,
      })
      .toBe(1);
    await expect(page).toHaveURL(/\/sessions\/[^/]+/, { timeout: 30_000 });
    expect(sessionPosts.filter((r) => r.phase === "explicit-retry")).toHaveLength(1);

    const afterSnap = await api<{ sessions: { id: string }[] }>(
      page,
      baseUrl,
      token,
      "GET",
      "/snapshot",
    );
    expect(afterSnap.sessions.length).toBe(beforeCount + 1);
  } finally {
    await context.close();
  }
});
