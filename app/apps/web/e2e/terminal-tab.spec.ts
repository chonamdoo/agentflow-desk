import { existsSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

test.use({ locale: "ko-KR", viewport: { width: 1440, height: 900 } });
test.setTimeout(120_000);

let server: E2eServer;
let session: { id: string; cwd: string; worktreePath: string | null };

async function call(method: string, path: string, body?: unknown) {
  const res = await fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}`, "content-type": "application/json" },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
  const text = await res.text();
  expect(res.ok, `${method} ${path} ${res.status} ${text}`).toBe(true);
  return JSON.parse(text);
}

test.beforeEach(async () => {
  server = await startE2eServer();
  await call("POST", "/setup/complete", {});
  await call("PATCH", "/settings", { appearance: { language: "ko" } });
  const { project } = await call("POST", "/projects", {
    source: { type: "local", path: server.repo },
  });
  const started = await call("POST", "/sessions", {
    projectId: project.id,
    role: "agent",
    provider: "claude",
    purpose: "Terminal tab",
    workKey: "task:terminal-tab",
  });
  const id = started.sessionId ?? started.session.id;
  await expect
    .poll(async () => {
      ({ session } = await call("GET", `/sessions/${id}`));
      return session.worktreePath;
    })
    .not.toBeNull();
});

test.afterEach(async () => {
  await server?.stop();
});

const tab = (page: Page, name: string) => page.getByRole("tab", { name, exact: true });
const screen = (page: Page) => page.getByTestId("terminal");
const made = (name: string) => existsSync(join(session.worktreePath ?? session.cwd, name));

function terminalSockets(page: Page) {
  const urls: string[] = [];
  page.on("websocket", (socket) => {
    if (new URL(socket.url()).pathname === "/ws/pty") urls.push(socket.url());
  });
  return urls;
}

async function type(page: Page, line: string) {
  await screen(page).click();
  await page.keyboard.type(line);
  await page.keyboard.press("Enter");
}

test("the terminal tab runs in the session's folder and is kept while other tabs are open", async ({
  page,
}) => {
  const sockets = terminalSockets(page);
  await page.goto(server.launchUrl);
  await page.goto(`${server.url}/sessions/${session.id}`);
  await page.keyboard.press("Alt+2");
  await tab(page, "터미널").click();
  await expect(page.getByRole("button", { name: "비우기" })).toBeEnabled();
  await type(page, "touch made-here; echo ready-$((40+2))");
  await expect(screen(page)).toContainText("ready-42");
  expect(made("made-here")).toBe(true);

  await tab(page, "폴더").click();
  await expect(screen(page)).toHaveCount(0);
  await tab(page, "터미널").click();
  await expect(screen(page)).toContainText("ready-42");
  expect(new URL(sockets[1] ?? "").searchParams.get("ptyId")).not.toBeNull();

  await type(page, "exit");
  await expect(page.getByTestId("terminal-stopped")).toContainText("터미널이 끝났어요.");
  await page.getByRole("button", { name: "새로 열기" }).click();
  await expect(page.getByTestId("terminal-stopped")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "비우기" })).toBeEnabled();
  await expect(screen(page)).not.toContainText("ready-42");

  const opened = sockets.length;
  await page.reload();
  await expect(tab(page, "변경")).toHaveAttribute("aria-selected", "true");
  await expect(tab(page, "터미널")).toHaveAttribute("aria-selected", "false");
  expect(sockets).toHaveLength(opened);
});

for (const scope of ["mobile:standard", "mobile:readonly"]) {
  test(`a ${scope} device cannot open the terminal and sees why`, async ({ browser, request }) => {
    const pair = await call("POST", "/network/mobile-pair", { scope, allowLoopback: true });
    const exchanged = await request.post(`${server.url}/api/auth/pair/exchange`, {
      data: { code: pair.code, deviceName: scope, scope, env: pair.environmentId },
    });
    const device = await exchanged.json();
    const headers = { authorization: `Bearer ${device.sessionToken}` };
    const refused = await request.get(`http://${device.boundHost}/ws/pty`, { headers });
    expect(refused.status()).toBe(403);

    const context = await browser.newContext({
      locale: "ko-KR",
      viewport: { width: 1440, height: 900 },
      extraHTTPHeaders: headers,
    });
    try {
      const page = await context.newPage();
      const frames: unknown[] = [];
      page.on("websocket", (socket) => {
        if (new URL(socket.url()).pathname !== "/ws/pty") return;
        socket.on("framereceived", (frame) => frames.push(frame.payload));
      });
      await page.goto(`http://${device.boundHost}/sessions/${session.id}`);
      await page.keyboard.press("Alt+2");
      await tab(page, "터미널").click();
      await expect(page.getByTestId("terminal-stopped")).toContainText(
        "휴대폰처럼 연결한 기기라면 서버가 있는 컴퓨터에서 열어 주세요.",
      );
      await expect(page.getByTestId("terminal-panel")).toContainText(
        "휴대폰에서는 터미널을 열 수 없어요.",
      );
      await type(page, "touch from-device");
      await page.getByRole("button", { name: "새로 열기" }).click();
      await expect(page.getByTestId("terminal-stopped")).toBeVisible();
      expect(frames).toEqual([]);
      expect(made("from-device")).toBe(false);
    } finally {
      await context.close();
    }
  });
}
