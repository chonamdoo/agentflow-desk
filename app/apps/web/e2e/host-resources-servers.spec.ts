import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import type {
  HostLocalServer,
  HostResourcesChangedPayload,
  HostResourcesSnapshot,
  HostStatusResponse,
} from "../src/generated/contracts";

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

async function api<T>(page: Page, method: string, path: string, body?: unknown): Promise<T> {
  const res = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
    data: body,
  });
  expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
  return (await res.json()) as T;
}

function saveShotPath(filename: string, fallback: (name: string) => string): string {
  const dir = process.env.NARA_SCREENSHOT_DIR;
  if (dir) {
    mkdirSync(dir, { recursive: true });
    return join(dir, filename);
  }
  return fallback(filename);
}

function makeSnapshot(overrides: Partial<HostResourcesSnapshot> = {}): HostResourcesSnapshot {
  return {
    hostName: "맥북",
    cpuCores: 12,
    loadAvg1m: 2.1,
    cpuBusyRatio: 0.18,
    overloaded: false,
    pressureKind: null,
    memoryTotalBytes: 34_359_738_368,
    memoryUsedBytes: 18_000_000_000,
    diskTotalBytes: 994_662_584_320,
    diskFreeBytes: 212_400_000_000,
    diskLow: false,
    waitingTasksCount: 0,
    sampledAt: "2026-12-26T05:00:00Z",
    ...overrides,
  };
}

function makeServers(projectId: string): {
  three: HostLocalServer[];
  five: HostLocalServer[];
} {
  const three: HostLocalServer[] = [
    {
      port: 5173,
      host: "localhost",
      url: "http://localhost:5173",
      label: "웹 개발 서버",
      source: "project",
      projectId,
    },
    {
      port: 4226,
      host: "localhost",
      url: "http://localhost:4226",
      label: "sccache",
      source: "agent",
    },
    {
      port: 3000,
      host: "localhost",
      url: "http://localhost:3000",
      label: "로컬 API",
      source: "host",
    },
  ];
  const five: HostLocalServer[] = [
    ...three,
    {
      port: 5174,
      host: "localhost",
      url: "http://localhost:5174",
      label: "관리자 화면",
      source: "project",
      projectId,
    },
    {
      port: 6006,
      host: "localhost",
      url: "http://localhost:6006",
      label: "부품 갤러리",
      source: "project",
      projectId,
    },
  ];
  return { three, five };
}

async function setTheme(page: Page, theme: "dark" | "light") {
  await page.evaluate((next) => {
    document.documentElement.classList.toggle("dark", next === "dark");
    document.documentElement.setAttribute("data-theme", next);
  }, theme);
  await page.waitForTimeout(180);
}

async function measureLayout(page: Page, checkTouchTargets: boolean) {
  return page.evaluate((checkTouch) => {
    const overflowX = document.documentElement.scrollWidth - window.innerWidth;
    const alert = document.querySelector('[data-testid="host-resource-alert"]');
    const header = document.querySelector('[data-chat-header="true"]');
    const headerRect = header?.getBoundingClientRect();
    const alertRect = alert?.getBoundingClientRect();
    const headerAlertOverlap =
      headerRect && alertRect
        ? alertRect.top < headerRect.bottom - 1 &&
          alertRect.bottom > headerRect.top + 1 &&
          alertRect.left < headerRect.right - 1 &&
          alertRect.right > headerRect.left + 1
        : false;
    const smallTargets: string[] = [];
    if (checkTouch) {
      for (const selector of [
        '[data-testid="host-resource-bar-view"]',
        '[data-testid="host-servers-toggle"]',
        '[data-testid="host-server-row"]',
        '[data-testid="host-servers-more"]',
      ]) {
        for (const el of document.querySelectorAll(selector)) {
          const rect = el.getBoundingClientRect();
          if (rect.width > 0 && rect.height > 0 && rect.height < 43.5) {
            smallTargets.push(`${selector}:${Math.round(rect.height)}`);
          }
        }
      }
    }
    return { overflowX, headerAlertOverlap, smallTargets };
  }, checkTouchTargets);
}

test("host resources overload alerts, WS servers omission vs clear, routing, copy, and responsive layouts", async ({
  page,
}, info) => {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await api(page, "POST", "/setup/complete", {});
  await page.evaluate(() => localStorage.clear());

  const liveStatus = await api<HostStatusResponse>(page, "GET", "/host/status");
  expect(liveStatus.mode).toBeTruthy();
  expect(liveStatus.hostResources).toBeTruthy();
  expect(Array.isArray(liveStatus.servers)).toBe(true);

  const repo = env("CODEDEN_E2E_REPO");
  const snap = await api<{ projects: { id: string; path: string }[] }>(page, "GET", "/snapshot");
  const norm = (p: string) => p.replaceAll("\\", "/").toLowerCase();
  let projectId = snap.projects.find((p) => norm(p.path) === norm(repo))?.id;
  if (!projectId) {
    const created = await api<{ project: { id: string } }>(page, "POST", "/projects", {
      source: { type: "local", path: repo },
    });
    projectId = created.project.id;
  }

  const created = await api<{ sessionId: string }>(page, "POST", "/sessions", {
    projectId,
    role: "agent",
    provider: "claude",
    purpose: "호스트 자원 알림 및 로컬 서버 목록 검증",
    workKey: `task:host-resources-${Date.now()}`,
  });

  const { three, five } = makeServers(projectId);
  let seq = 500_000;
  let activeWs: { send(data: string): void } | null = null;
  const pushHostResources = (payload: HostResourcesChangedPayload) => {
    expect(activeWs, "active websocket route").toBeTruthy();
    seq += 1;
    activeWs?.send(
      JSON.stringify({
        type: "events",
        events: [
          {
            seq,
            sessionId: null,
            ts: new Date().toISOString(),
            type: "host.resources.changed",
            payload,
          },
        ],
      }),
    );
  };

  await page.addInitScript(() => {
    const opened: { url: string; target: string; features: string }[] = [];
    const copied: string[] = [];
    (window as unknown as Record<string, unknown>).__openedUrls = opened;
    (window as unknown as Record<string, unknown>).__copiedUrls = copied;
    window.open = (url?: string | URL, target?: string, features?: string) => {
      opened.push({
        url: String(url ?? ""),
        target: String(target ?? ""),
        features: String(features ?? ""),
      });
      return null;
    };
    Object.defineProperty(navigator, "clipboard", {
      value: {
        writeText: async (text: string) => {
          copied.push(text);
        },
      },
      configurable: true,
    });
  });

  await page.route("**/api/host/status", (route) =>
    route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        mode: "normal",
        headlessHost: false,
        canResume: false,
        instanceId: liveStatus.instanceId,
        hostResources: makeSnapshot(),
        servers: [],
      } satisfies HostStatusResponse),
    }),
  );

  await page.routeWebSocket(/\/ws(\?|$)/, (ws) => {
    activeWs = ws;
    const server = ws.connectToServer();
    ws.onMessage((message) => server.send(message));
    server.onMessage((message) => {
      if (typeof message === "string") {
        try {
          const parsed = JSON.parse(message) as {
            type?: string;
            events?: { type?: string }[];
          };
          if (parsed.type === "events" && Array.isArray(parsed.events)) {
            const filtered = parsed.events.filter((ev) => ev.type !== "host.resources.changed");
            if (filtered.length === 0) return;
            if (filtered.length !== parsed.events.length) {
              ws.send(JSON.stringify({ ...parsed, events: filtered }));
              return;
            }
          }
        } catch {
          ws.send(message);
          return;
        }
      }
      ws.send(message);
    });
    ws.onClose(() => {
      if (activeWs === ws) activeWs = null;
    });
  });

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(`${env("CODEDEN_E2E_URL")}/sessions/${created.sessionId}`);
  const closePanel = page.getByRole("button", { name: "Close panel" });
  await expect(closePanel).toBeVisible();
  await closePanel.click();

  const overview = page.getByTestId("nara-overview-card");
  await expect(overview).toBeVisible();
  await expect(page.getByTestId("host-resource-alert")).toHaveCount(0);
  await expect(page.getByTestId("host-servers-section")).toContainText("없음");

  await expect.poll(() => activeWs !== null).toBe(true);

  pushHostResources({
    hostResources: makeSnapshot({
      loadAvg1m: 22.6,
      cpuBusyRatio: 0.94,
      overloaded: true,
      pressureKind: "cpu",
      waitingTasksCount: 2,
    }),
    servers: three,
  });

  await expect(overview.getByTestId("host-resource-alert")).toBeVisible();
  await expect(page.getByTestId("host-resource-alert")).toHaveCount(1);
  await expect(overview.getByTestId("host-resource-alert")).toContainText("맥북이 바빠요");
  await expect(overview.getByTestId("host-resource-alert")).toContainText("CPU 94%");
  await expect(overview.getByTestId("host-resource-alert")).toContainText("대기 2");
  await expect(overview.getByTestId("host-server-row")).toHaveCount(3);
  await expect(overview.getByTestId("host-servers-more")).toHaveCount(0);

  pushHostResources({
    hostResources: makeSnapshot({
      cpuBusyRatio: 0.41,
      pressureKind: "memory",
      memoryUsedBytes: 31_568_009_626,
    }),
  });
  await expect(overview.getByTestId("host-resource-alert")).toContainText("메모리가 거의 다 찼어요");
  await expect(overview.getByTestId("host-server-row")).toHaveCount(3);

  pushHostResources({
    hostResources: makeSnapshot({
      pressureKind: "disk",
      diskLow: true,
      diskFreeBytes: 4_200_000_000,
    }),
    servers: five,
  });
  await expect(overview.getByTestId("host-resource-alert")).toContainText("저장 공간이 부족해요");
  await expect(overview.getByTestId("host-resource-alert")).toContainText("남은 공간 4.2 GB");
  await expect(overview.getByTestId("host-server-row")).toHaveCount(3);
  const moreBtn = overview.getByTestId("host-servers-more");
  await expect(moreBtn).toContainText("더 보기 (2)");
  await moreBtn.click();
  await expect(overview.getByTestId("host-server-row")).toHaveCount(5);
  await expect(moreBtn).toContainText("접기");

  const copyButtons = overview.getByTestId("host-server-copy");
  await copyButtons.first().click();
  const copiedUrls = await page.evaluate(
    () => (window as unknown as { __copiedUrls: string[] }).__copiedUrls,
  );
  expect(copiedUrls).toContain("http://localhost:5173");

  const agentRow = overview.locator('[data-source="agent"] [data-testid="host-server-row"]');
  await agentRow.first().click();
  const openedUrls = await page.evaluate(
    () =>
      (window as unknown as { __openedUrls: { url: string; target: string; features: string }[] })
        .__openedUrls,
  );
  expect(openedUrls).toContainEqual({
    url: "http://localhost:4226",
    target: "_blank",
    features: "noopener,noreferrer",
  });

  await setTheme(page, "dark");
  const desktopDarkLayout = await measureLayout(page, false);
  expect(desktopDarkLayout.overflowX).toBeLessThanOrEqual(0);
  expect(desktopDarkLayout.headerAlertOverlap).toBe(false);
  await page.screenshot({
    path: saveShotPath("host-resources-1440-dark.png", (n) => info.outputPath(n)),
    fullPage: true,
    animations: "disabled",
  });

  await setTheme(page, "light");
  const desktopLightLayout = await measureLayout(page, false);
  expect(desktopLightLayout.overflowX).toBeLessThanOrEqual(0);
  expect(desktopLightLayout.headerAlertOverlap).toBe(false);
  await page.screenshot({
    path: saveShotPath("host-resources-1440-light.png", (n) => info.outputPath(n)),
    fullPage: true,
    animations: "disabled",
  });

  await overview.locator('[data-source="project"] [data-testid="host-server-row"]').first().click();
  await expect(page.getByTestId("browser-panel").or(page.getByTestId("browser-closed")).or(page.getByTestId("browser-unavailable"))).toBeVisible();
  await expect(page.getByTestId("host-resource-alert")).toHaveCount(1);
  await expect(page.getByTestId("host-resource-bar-view")).toBeVisible();

  await page.getByRole("button", { name: "Close panel" }).click();
  await page.setViewportSize({ width: 390, height: 844 });
  await setTheme(page, "dark");
  await expect(page.getByTestId("host-resource-bar-view")).toBeVisible();
  const mobile390Dark = await measureLayout(page, true);
  expect(mobile390Dark.overflowX).toBeLessThanOrEqual(0);
  expect(mobile390Dark.smallTargets).toEqual([]);
  await page.screenshot({
    path: saveShotPath("host-resources-390-dark.png", (n) => info.outputPath(n)),
    fullPage: true,
    animations: "disabled",
  });

  await setTheme(page, "light");
  await page.screenshot({
    path: saveShotPath("host-resources-390-light.png", (n) => info.outputPath(n)),
    fullPage: true,
    animations: "disabled",
  });

  await page.getByTestId("host-resource-bar-view").click();
  const sheet = page.getByTestId("host-resources-sheet");
  await expect(sheet).toBeVisible();
  await expect(sheet.getByTestId("host-server-row")).toHaveCount(3);
  await expect(sheet.getByTestId("host-server-copy")).toHaveCount(0);
  const mobileSheetCheck = await measureLayout(page, true);
  expect(mobileSheetCheck.smallTargets).toEqual([]);
  await page.keyboard.press("Escape");
  await expect(sheet).toHaveCount(0);

  await page.setViewportSize({ width: 320, height: 844 });
  await setTheme(page, "dark");
  const mobile320Dark = await measureLayout(page, true);
  expect(mobile320Dark.overflowX).toBeLessThanOrEqual(0);
  expect(mobile320Dark.smallTargets).toEqual([]);
  await page.screenshot({
    path: saveShotPath("host-resources-320-dark.png", (n) => info.outputPath(n)),
    fullPage: true,
    animations: "disabled",
  });

  await setTheme(page, "light");
  const mobile320Light = await measureLayout(page, true);
  expect(mobile320Light.overflowX).toBeLessThanOrEqual(0);
  await page.screenshot({
    path: saveShotPath("host-resources-320-light.png", (n) => info.outputPath(n)),
    fullPage: true,
    animations: "disabled",
  });

  await page.setViewportSize({ width: 1440, height: 900 });
  pushHostResources({
    hostResources: makeSnapshot(),
    servers: [],
  });
  await expect(page.getByTestId("host-resource-alert")).toHaveCount(0);
  await expect(page.getByTestId("host-servers-section")).toContainText("없음");
});
