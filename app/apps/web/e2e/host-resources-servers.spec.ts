import { type ChildProcess, spawn } from "node:child_process";
import { mkdirSync, realpathSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import type { HostStatusResponse } from "../src/generated/contracts";
import { startE2eServer } from "./support/server";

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

async function startProjectServer(cwd: string): Promise<{ child: ChildProcess; port: number }> {
  const script =
    "const http=require('node:http');const s=http.createServer((_q,r)=>{r.writeHead(200,{'content-type':'text/html'});r.end('<!doctype html><title>Project Server</title><h1>ok</h1>');});s.listen(0,'127.0.0.1',()=>{process.stdout.write(s.address().port+'\\n');});process.on('SIGTERM',()=>s.close(()=>process.exit(0)));";
  const child = spawn(process.execPath, ["-e", script], {
    cwd,
    env: { ...process.env, NODE_OPTIONS: "" },
    stdio: ["ignore", "pipe", "pipe"],
  });
  const port = await new Promise<number>((resolve, reject) => {
    let stdout = "";
    let stderr = "";
    const timer = setTimeout(() => {
      reject(
        new Error(
          `startProjectServer timed out (exec=${process.execPath}, stdout=${JSON.stringify(stdout)}, stderr=${JSON.stringify(stderr)})`,
        ),
      );
    }, 5_000);
    const done = (fn: () => void) => {
      clearTimeout(timer);
      fn();
    };
    child.once("error", (err) => done(() => reject(err)));
    child.once("exit", (code) =>
      done(() =>
        reject(new Error(`project server exited early: ${code} stderr=${JSON.stringify(stderr)}`)),
      ),
    );
    child.stderr?.on("data", (chunk: Buffer) => {
      stderr += chunk.toString("utf8");
    });
    child.stdout?.on("data", (chunk: Buffer) => {
      stdout += chunk.toString("utf8");
      const line = stdout.trim().split("\n")[0];
      const parsed = Number(line);
      if (Number.isInteger(parsed) && parsed > 0) {
        done(() => resolve(parsed));
      }
    });
  });
  return { child, port };
}

async function stopChild(child: ChildProcess): Promise<void> {
  if (child.exitCode !== null || child.killed) return;
  await new Promise<void>((resolve) => {
    const timer = setTimeout(() => {
      child.kill("SIGKILL");
      resolve();
    }, 3_000);
    child.once("exit", () => {
      clearTimeout(timer);
      resolve();
    });
    child.kill("SIGTERM");
  });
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
      for (const [selector, minHeight] of [
        ['[data-testid="host-resource-bar-view"]', 43.5],
        ['[data-testid="host-resources-sheet-trigger"]', 47.5],
        ['[data-testid="host-servers-toggle"]', 47.5],
        ['[data-testid="host-server-row"]', 55.5],
        ['[data-testid="host-servers-more"]', 47.5],
      ] as const) {
        for (const el of document.querySelectorAll(selector)) {
          const rect = el.getBoundingClientRect();
          if (rect.width > 0 && rect.height > 0 && rect.height < minHeight) {
            smallTargets.push(`${selector}:${Math.round(rect.height)}<${minHeight}`);
          }
        }
      }
    }
    return { overflowX, headerAlertOverlap, smallTargets };
  }, checkTouchTargets);
}

test("real server local project servers list, sorting, pagination, copy, routing, and responsive sheet", async ({
  page,
}, info) => {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await api(page, "POST", "/setup/complete", {});
  await page.evaluate(() => localStorage.clear());

  const repo = realpathSync(env("CODEDEN_E2E_REPO"));
  const snap = await api<{ projects: { id: string; path: string }[] }>(page, "GET", "/snapshot");
  const norm = (p: string) => p.replaceAll("\\", "/").toLowerCase();
  let projectId = snap.projects.find((p) => norm(p.path) === norm(repo))?.id;
  if (!projectId) {
    const createdProject = await api<{ project: { id: string } }>(page, "POST", "/projects", {
      source: { type: "local", path: repo },
    });
    projectId = createdProject.project.id;
  }

  const spawned: { child: ChildProcess; port: number }[] = [];
  try {
    for (let i = 0; i < 4; i += 1) {
      spawned.push(await startProjectServer(repo));
    }
    const expectedPorts = spawned.map((item) => item.port).sort((a, b) => a - b);

    await expect
      .poll(
        async () => {
          const status = await api<HostStatusResponse>(page, "GET", "/host/status");
          const matched = (status.servers ?? []).filter(
            (srv) => srv.source === "project" && srv.projectId === projectId,
          );
          const matchedPorts = matched.map((srv) => srv.port).sort((a, b) => a - b);
          return expectedPorts.every((port) => matchedPorts.includes(port));
        },
        { timeout: 15_000, intervals: [500, 1000] },
      )
      .toBe(true);

    const created = await api<{ sessionId: string }>(page, "POST", "/sessions", {
      projectId,
      role: "agent",
      provider: "claude",
      purpose: "실서버 로컬 프로젝트 서버 목록 검증",
      workKey: `task:host-resources-${Date.now()}`,
    });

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

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${env("CODEDEN_E2E_URL")}/sessions/${created.sessionId}`);
    const closePanel = page.getByRole("button", { name: /^(오른쪽 패널 토글|Toggle right panel)$/ });
    await expect(closePanel).toBeVisible();
    await closePanel.click();

    const overview = page.getByTestId("nara-overview-card");
    await expect(overview).toBeVisible();
    const serversSection = overview.getByTestId("host-servers-section");
    await expect(serversSection).toBeVisible();
    await expect(serversSection.getByTestId("host-server-row")).toHaveCount(3);

    const initialPorts = await serversSection
      .locator("[data-source][data-port]")
      .evaluateAll((nodes) =>
        nodes.map((node) => ({
          source: node.getAttribute("data-source"),
          projectId: node.getAttribute("data-project-id"),
          port: Number(node.getAttribute("data-port")),
        })),
      );
    expect(initialPorts.map((p) => p.source)).toEqual(["project", "project", "project"]);
    expect(initialPorts.map((p) => p.projectId)).toEqual([projectId, projectId, projectId]);
    expect(initialPorts.map((p) => p.port)).toEqual(expectedPorts.slice(0, 3));

    const moreBtn = serversSection.getByTestId("host-servers-more");
    await expect(moreBtn).toBeVisible();
    await moreBtn.click();
    await expect(moreBtn).toContainText("접기");
    const expandedCount = await serversSection.getByTestId("host-server-row").count();
    expect(expandedCount).toBeGreaterThanOrEqual(4);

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

    await serversSection.getByTestId("host-server-copy").first().click();
    const copiedUrls = await page.evaluate(
      () => (window as unknown as { __copiedUrls: string[] }).__copiedUrls,
    );
    expect(copiedUrls).toContain(`http://localhost:${expectedPorts[0]}`);

    await serversSection
      .locator(`[data-port="${expectedPorts[0]}"] [data-testid="host-server-row"]`)
      .click();
    await expect(
      page
        .getByTestId("browser-panel")
        .or(page.getByTestId("browser-closed"))
        .or(page.getByTestId("browser-unavailable")),
    ).toBeVisible();

    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(`${env("CODEDEN_E2E_URL")}/sessions/${created.sessionId}`);
    const mobileTrigger = page
      .getByTestId("host-resource-bar-view")
      .or(page.getByTestId("host-resources-sheet-trigger"));
    await expect(mobileTrigger).toBeVisible();
    await expect(page.locator("[data-sonner-toast][data-type='error']")).toHaveCount(0);

    await setTheme(page, "dark");
    const mobile390Closed = await measureLayout(page, true);
    expect(mobile390Closed.overflowX).toBeLessThanOrEqual(0);
    expect(mobile390Closed.smallTargets).toEqual([]);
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

    await mobileTrigger.click();
    const sheet = page.getByTestId("host-resources-sheet");
    await expect(sheet).toBeVisible();
    await expect(sheet.getByTestId("host-server-copy")).toHaveCount(0);
    const sheetSources = await sheet
      .locator("[data-source]")
      .evaluateAll((nodes) => nodes.map((node) => node.getAttribute("data-source")));
    expect(sheetSources.length).toBeGreaterThanOrEqual(3);
    expect(sheetSources.every((src) => src === "project")).toBe(true);
    await expect(sheet.getByTestId("host-servers-more")).toBeVisible();

    await setTheme(page, "dark");
    const mobile390Sheet = await measureLayout(page, true);
    expect(mobile390Sheet.overflowX).toBeLessThanOrEqual(0);
    expect(mobile390Sheet.smallTargets).toEqual([]);
    await page.screenshot({
      path: saveShotPath("host-resources-390-sheet-dark.png", (n) => info.outputPath(n)),
      fullPage: true,
      animations: "disabled",
    });

    await setTheme(page, "light");
    await page.screenshot({
      path: saveShotPath("host-resources-390-sheet-light.png", (n) => info.outputPath(n)),
      fullPage: true,
      animations: "disabled",
    });

    await page.setViewportSize({ width: 320, height: 844 });
    await setTheme(page, "dark");
    const mobile320Sheet = await measureLayout(page, true);
    expect(mobile320Sheet.overflowX).toBeLessThanOrEqual(0);
    expect(mobile320Sheet.smallTargets).toEqual([]);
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

    await page.keyboard.press("Escape");
    await expect(sheet).toHaveCount(0);

    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(`${env("CODEDEN_E2E_URL")}/inbox`);
    const inboxTrigger = page
      .getByTestId("host-resource-bar-view")
      .or(page.getByTestId("host-resources-sheet-trigger"));
    await expect(inboxTrigger).toBeVisible();
    await inboxTrigger.click();
    const inboxSheet = page.getByTestId("host-resources-sheet");
    await expect(inboxSheet).toBeVisible();
    const toggle = inboxSheet.getByTestId("host-servers-toggle");
    if (await toggle.isVisible()) {
      await toggle.click();
    }
    const inboxRow = inboxSheet.getByTestId("host-server-row").first();
    await expect(inboxRow).toBeVisible();
    expect(await inboxRow.evaluate((el) => el.tagName)).toBe("DIV");
    const openedOnMobile = await page.evaluate(
      () =>
        (window as unknown as { __openedUrls: { url: string; target: string; features: string }[] })
          .__openedUrls,
    );
    expect(openedOnMobile).toEqual([]);
  } finally {
    await Promise.all(spawned.map((item) => stopChild(item.child)));
  }
});

test("low disk space cannot be hidden, and a restarting server shows one reconnecting line", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({
    pinPath: true,
    env: (base, current) => {
      const bin = join(base, "df-bin");
      mkdirSync(bin);
      writeFileSync(
        join(bin, "df"),
        "#!/bin/sh\necho 'Filesystem 1024-blocks Used Available Capacity Mounted on'\necho '/dev/disk1 100000000 99000000 1000000 99% /'\n",
        { mode: 0o755 },
      );
      return { ...current, PATH: `${bin}:${current.PATH}` };
    },
  });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    for (const [method, path, data] of [
      ["POST", "setup/complete", {}],
      ["PATCH", "settings", { appearance: { language: "ko" } }],
    ] as const) {
      const res = await page.request.fetch(`${server.url}/api/${path}`, { method, headers, data });
      expect(res.ok(), path).toBe(true);
    }
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/inbox`);
    await page.getByTestId("host-resource-bar-view").click();
    const sheet = page.getByTestId("host-resources-sheet");
    const note = sheet.locator("[data-pressure-kind]");
    await expect(note).toBeVisible();
    if ((await note.getAttribute("data-pressure-kind")) !== "disk") {
      await note.getByTestId("host-alert-more").click();
      await note.getByTestId("host-alert-mute-hour").click();
    }
    await expect(note).toHaveAttribute("data-pressure-kind", "disk");
    await expect(note).toContainText("저장 공간이 부족해요");
    await expect(note.getByRole("button")).toHaveCount(0);
    await page.keyboard.press("Escape");

    const banner = page.getByTestId("host-disconnect-banner");
    const restarted = server.restart();
    await expect(banner).toContainText(/에 다시 연결하는 중|연결이 끊겼어요/);
    await restarted;
    await page.goto(server.launchUrl);
    await expect(page.getByTestId("host-resource-bar-view")).toBeVisible();
    await expect(banner).toHaveCount(0);
  } finally {
    await server.stop();
  }
});
