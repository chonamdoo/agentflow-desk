import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { test as base, expect, type Page } from "@playwright/test";
import { startLoopbackProxy } from "./support/loopback-proxy";
import { type E2eServer, startE2eServer } from "./support/server";

const test = base.extend<{ desk: Awaited<ReturnType<typeof setup>> }>({
  desk: async ({ page }, use) => {
    const server = await startE2eServer();
    try {
      await use(await setup(page, server));
    } finally {
      await server.stop();
    }
  },
});

async function setup(page: Page, server: E2eServer) {
  const api = async (method: string, path: string, data?: unknown) => {
    const response = await page.request.fetch(`${server.url}/api${path}`, {
      method,
      data,
      headers: { authorization: `Bearer ${server.token}` },
    });
    expect(response.ok(), `${method} ${path} ${response.status()}`).toBe(true);
    return response.json();
  };
  await api("POST", "/setup/complete", {});
  const { project } = await api("POST", "/projects", {
    source: { type: "local", path: server.repo },
  });
  const create = async (
    projectId: string,
    role: string,
    purpose: string,
    provider: "codex" | "claude" = "codex",
  ) => {
    const { sessionId } = await api("POST", "/sessions", {
      projectId,
      provider,
      role,
      purpose,
    });
    return sessionId as string;
  };
  const sessionId = await create(project.id, "agent", "before rename");
  const message = async (text: string, id = sessionId) => {
    const path = `/sessions/${id}`;
    await api("POST", `${path}/messages`, { text });
    await expect
      .poll(async () => (await api("GET", path)).turns.at(-1)?.status, {
        intervals: [20, 50, 100],
      })
      .toBe("completed");
  };
  const results = page.getByTestId("search-results-list");
  return {
    server,
    api,
    project,
    sessionId,
    create,
    message,
    results,
    rows: results.getByRole("link"),
  };
}

async function delayResponses(page: Page) {
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Network.enable");
  await cdp.send("Network.emulateNetworkConditions", {
    offline: false,
    latency: 800,
    downloadThroughput: -1,
    uploadThroughput: -1,
  });
  return cdp;
}

test("switches project, role and query without retaining previous results or location chips", async ({
  page,
  desk,
}) => {
  const { api, project, create, message, rows, results, server } = desk;
  const folder = join(server.userHome, "other986");
  mkdirSync(folder);
  const other = (await api("POST", "/projects", { source: { type: "local", path: folder } }))
    .project;
  await message("검색 task986");
  await message("검색 chat986", await create(project.id, "pm", "PM session"));
  await message("검색 other986", await create(other.id, "agent", "other session"));
  await page.goto(server.launchUrl);
  const response = page.waitForResponse(
    (r) =>
      r.url().includes("/api/search/transcripts?") &&
      new URL(r.url()).searchParams.get("q") === "검색",
  );
  await page.goto(`${server.url}/search?q=검색`);
  expect((await (await response).json()).hits).toHaveLength(3);
  await expect(rows).toHaveCount(3);
  const chips = page.getByTestId("search-location-chips");
  const promptChip = chips.getByRole("button", { name: /^(?:요청|Prompt) · 3$/ });
  await promptChip.click();
  await expect(promptChip).toHaveAttribute("aria-pressed", "true");
  const cdp = await delayResponses(page);
  const select = async (name: RegExp, option: string | RegExp, key: string, value: string) => {
    await page.getByRole("combobox", { name }).click();
    const request = page.waitForRequest(
      (r) =>
        r.url().includes("/api/search/transcripts?") &&
        new URL(r.url()).searchParams.get(key) === value,
    );
    await page.getByRole("option", { name: option, exact: true }).click();
    const pending = await request;
    await expect(rows).toHaveCount(0);
    expect(pending.existingResponse()).toBeNull();
  };
  await select(/프로젝트|Project/, project.name, "projectId", project.id);
  await expect(rows).toHaveCount(2);
  await expect(
    chips.getByRole("button", { name: /^(?:전체 위치|All locations) · 2$/ }),
  ).toHaveAttribute("aria-pressed", "true");
  await expect(results).not.toContainText("other986");
  await select(/역할|Role/, /프로젝트 대화|Project chat/, "role", "pm");
  await expect(rows).toHaveCount(1);
  await expect(rows.first()).toContainText("chat986");
  await select(/역할|Role/, /작업|Tasks/, "role", "agent");
  await expect(rows).toHaveCount(1);
  await expect(rows.first()).toContainText("task986");
  await select(/프로젝트|Project/, other.name, "projectId", other.id);
  await expect(rows.first()).toContainText("other986");
  await expect(results).not.toContainText("task986");
  await cdp.detach();
  await page
    .getByRole("searchbox", { name: /^(대화 기록 검색|Search transcripts)$/ })
    .fill("absent986");
  await expect(rows).toHaveCount(0);
  await expect(page.getByText(/^(일치하는 결과 없음|No matches)$/)).toBeVisible();
});

test("device revocation yields a real 401 and reauthentication instead of offline", async ({
  page,
  desk,
}) => {
  const { api, message, rows, server } = desk;
  await message("private986");
  const scope = "mobile:readonly";
  const { code } = await api("POST", "/network/mobile-pair", { scope, allowLoopback: true });
  const { sessionToken, boundHost } = await api("POST", "/auth/pair/exchange", {
    scope,
    code,
    deviceName: "search986",
  });
  await page.setExtraHTTPHeaders({ authorization: `Bearer ${sessionToken}` });
  expect(boundHost).toBe(`127.0.0.1:${new URL(server.url).port}`);
  let revokeBeforeSearch = false;
  const revokedBeforeForward: string[] = [];
  const proxy = await startLoopbackProxy({
    target: `http://${boundHost}`,
    onRequest: async (ctx) => {
      if (!revokeBeforeSearch || ctx.method !== "GET") return undefined;
      if (ctx.pathname !== "/api/search/transcripts" || !ctx.url.includes("?")) return undefined;
      revokeBeforeSearch = false;
      await api("DELETE", "/network/devices");
      revokedBeforeForward.push(ctx.url);
      return undefined;
    },
  });
  try {
    const searchUrl = proxy.rewriteUrl(`http://${boundHost}/search?q=private986`);
    expect(new URL(searchUrl).origin).toBe(proxy.origin);
    await page.goto(searchUrl);
    await expect(rows.first()).toContainText("private986");
    const denied = page.waitForResponse(
      (r) => r.url().includes("/api/search/transcripts?") && r.status() === 401,
    );
    revokeBeforeSearch = true;
    await page.evaluate(() => window.dispatchEvent(new Event("visibilitychange")));
    await denied;
    expect(revokedBeforeForward).toHaveLength(1);
    await expect(page.getByTestId("unauthorized")).toBeVisible();
    await expect(page.getByText(/^(오프라인|Offline)$/)).toHaveCount(0);
    await expect(rows).toHaveCount(0);
  } finally {
    revokeBeforeSearch = false;
    await proxy.close();
  }
});
