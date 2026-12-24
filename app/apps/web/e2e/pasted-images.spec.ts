import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { type E2eServer, startE2eServer } from "./support/server";

function echoProvider(base: string, env: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const dir = join(base, "providers");
  mkdirSync(dir, { recursive: true });
  const bin = join(dir, "claude");
  writeFileSync(
    bin,
    [
      `#!${process.execPath}`,
      "const args = process.argv.slice(2);",
      'const idx = args.indexOf("-p");',
      'const raw = idx >= 0 ? (args[idx + 1] ?? "") : "";',
      'const marker = "[User Message]";',
      "const markerIdx = raw.lastIndexOf(marker);",
      "const prompt = (markerIdx >= 0 ? raw.slice(markerIdx + marker.length) : raw).trim();",
      'console.log(JSON.stringify({ type: "result", subtype: "success", session_id: "e2e-pasted-images", result: "Echo: " + prompt }));',
    ].join("\n"),
    { mode: 0o755 },
  );
  return {
    ...withClaudeDiscovery(base, env),
    PATH: `${dir}:${env.PATH ?? ""}`,
    AFDESK_TEST_PROVIDER_BIN: bin,
  };
}

async function api<T>(
  page: Page,
  server: E2eServer,
  method: string,
  path: string,
  body?: unknown,
): Promise<T> {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data: body,
  });
  const json = (await res.json().catch(() => null)) as T;
  expect(res.status(), `${method} ${path}: ${JSON.stringify(json)}`).toBeLessThan(300);
  return json;
}

async function setupServer(page: Page, server: E2eServer): Promise<string> {
  await page.goto(server.launchUrl);
  await api(page, server, "POST", "/setup/complete", {});
  await api(page, server, "PATCH", "/settings", {
    providers: {
      allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      orchestrator: { provider: "claude", model: discoveredModel },
      pm: { provider: "claude", model: discoveredModel },
    },
  });
  const created = await api<{ project: { id: string } }>(page, server, "POST", "/projects", {
    source: { type: "local", path: server.repo },
  });
  return created.project.id;
}

const PNG_B64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

const messageInput = (page: Page) => page.getByLabel(/^(Message|메시지)$/);

async function pasteImage(page: Page) {
  const composer = messageInput(page);
  await composer.evaluate((el, b64) => {
    const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
    const data = new DataTransfer();
    data.items.add(new File([bytes], "image.png", { type: "image/png" }));
    el.dispatchEvent(
      new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }),
    );
  }, PNG_B64);
  await expect(page.getByRole("button", { name: "Remove image.png" })).toBeAttached();
}

async function settle(page: Page) {
  const approve = page.getByRole("button", { name: /^(Approve|승인)$/, exact: true });
  await expect(async () => {
    if (await approve.isVisible()) await approve.click();
    await expect(page.getByRole("button", { name: /^(Stop|답변 멈추기)$/ })).toHaveCount(0, {
      timeout: 1000,
    });
  }).toPass({ timeout: 30_000 });
}

const transcriptThumbnail = (page: Page) => page.locator('img[src*="/api/artifacts/"]').first();

const loaded = (img: ReturnType<Page["locator"]>) =>
  expect
    .poll(() => img.evaluate((el: HTMLImageElement) => (el.complete ? el.naturalWidth : 0)))
    .toBeGreaterThan(0);

async function expectLoaded(page: Page) {
  const img = transcriptThumbnail(page);
  await expect(img).toBeVisible({ timeout: 30_000 });
  await expect(img).toHaveAttribute("alt", "image.png");
  await loaded(img);
}

async function expectOpensInViewer(page: Page) {
  await page.getByRole("button", { name: "View image.png" }).first().click();
  const viewer = page.getByRole("dialog");
  await expect(viewer.getByRole("heading", { name: "image.png" })).toBeVisible();
  const full = viewer.getByRole("img", { name: "image.png" });
  await expect(full).toHaveAttribute("src", /\/api\/artifacts\//);
  await loaded(full);
  await page.keyboard.press("Escape");
  await expect(viewer).toHaveCount(0);
}

async function pasteSendAndReload(page: Page, text: string) {
  await settle(page);
  await pasteImage(page);
  const composer = messageInput(page);
  await composer.fill(text);
  await composer.press("Enter");
  await expect(page.getByText(text, { exact: true }).first()).toBeVisible();
  await expectLoaded(page);
  await page.reload();
  await expectLoaded(page);
  await expectOpensInViewer(page);
}

test("a pasted image shows as a thumbnail in a project session, also after a reload", async ({
  page,
}) => {
  const server = await startE2eServer({ pinPath: true, env: echoProvider });
  try {
    const project = await setupServer(page, server);
    const started = await api<{ status: string; sessionId: string }>(
      page,
      server,
      "POST",
      "/sessions",
      {
        projectId: project,
        provider: "claude",
        model: discoveredModel,
        purpose: "Look at pasted images",
        input: { text: "Get ready for an image" },
      },
    );
    expect(started.status).toBe("started");
    await page.goto(`${server.url}/sessions/${started.sessionId}`);
    await expect(page.getByText("Echo: Get ready for an image")).toBeVisible({ timeout: 30_000 });
    await pasteSendAndReload(page, "What is in this screenshot?");
  } finally {
    await server.stop();
  }
});

test("a pasted image shows as a thumbnail in the orchestrator chat, also after a reload", async ({
  page,
}) => {
  const server = await startE2eServer({ pinPath: true, env: echoProvider });
  try {
    await setupServer(page, server);
    await page.goto(`${server.url}/home`);
    const composer = messageInput(page);
    await composer.fill("Hello orchestrator");
    await composer.press("Enter");
    await expect(page.getByText(/^Echo: /).first()).toBeVisible({ timeout: 30_000 });
    await pasteSendAndReload(page, "Here are two screenshots of the bug");
  } finally {
    await server.stop();
  }
});
