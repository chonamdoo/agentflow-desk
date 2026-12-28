import { mkdirSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const FAKE_ANDROID_PNG = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAGwAAADwCAYAAADlwoH1AAABbklEQVR42u3RMQ0AAAjAMIxgCf24AQf8JD1mYI2sHv0pTAAmYAIGTMAEDJiACRgwARMwYAImYMAETMCACZiAARMwAQMmYAIGzARgAiZgwARMwIAJmIABEzABAyZgAgZMwAQMmIAJGDABEzBgAiZgwARMwAQMmIAJGDABEzBgAiZgwARMwIAJmIABEzABAyZgAgZMwAQMmIAJmIABEzABAyZgAgZMwAQMmIAJGDABEzBgAiZgwARMwIAJmIABEzABEzBgAiZgwARMwIAJmIABEzABAyZgAgZMwAQMmIAJGDABEzBgAiZgwEwAJmACBkzABAyYgAkYMAETMGACJmDABEzAgAmYgAETMAEDJmACBswIYAImYMAETMCACZiAARMwAQMmYAIGTMAEDJiACRgwARMwYAImYMAETMAEDJiACRgwARMwYAImYMAETMCACZiAARMwAQMmYAIGTMAEDJiACZiAARMwAQMmYAIGTMB0tTByp91nN01CAAAAAElFTkSuQmCC",
  "base64",
);

function installFakeAdb(base: string): string {
  const binDir = join(base, "fake-adb-bin");
  mkdirSync(binDir, { recursive: true });
  const framePath = join(binDir, "frame.png");
  const dumpPath = join(binDir, "dumpsys.txt");
  const adbPath = join(binDir, "adb");
  writeFileSync(framePath, FAKE_ANDROID_PNG);
  writeFileSync(dumpPath, "mDreamingLockscreen=false\n");
  writeFileSync(
    adbPath,
    `#!/bin/sh
if [ "$3" = "exec-out" ]; then
  cat '${framePath.replaceAll("'", "'\\''")}'
  exit 0
fi
if [ "$4" = "dumpsys" ]; then
  cat '${dumpPath.replaceAll("'", "'\\''")}'
  exit 0
fi
exit 0
`,
    { mode: 0o755 },
  );
  return binDir;
}

test("unified live activity pill, scroll-to-bottom dock, multi-device switching, and minimal floating mirroring bar work end-to-end against real server", async ({
  page,
}) => {
  const server = await startE2eServer({
    useAfStub: true,
    env: (base, serverEnv) => {
      const fakeAdbDir = installFakeAdb(base);
      const currentPath = serverEnv.PATH ?? process.env.PATH ?? "";
      return {
        ...serverEnv,
        PATH: currentPath ? `${fakeAdbDir}${delimiter}${currentPath}` : fakeAdbDir,
      };
    },
  });
  const headers = { authorization: `Bearer ${server.token}` };
  try {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    const projRes = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { path: server.repo },
    });
    expect(projRes.ok(), await projRes.text()).toBe(true);
    const { project } = await projRes.json();

    const sessRes = await page.request.post(`${server.url}/api/sessions`, {
      headers,
      data: {
        projectId: project.id,
        role: "agent",
        provider: "claude",
        purpose: "Nara Live Activity E2E",
      },
    });
    expect(sessRes.ok(), await sessRes.text()).toBe(true);
    const sessJson = (await sessRes.json()) as { sessionId?: string; session?: { id: string } };
    const sessionId = sessJson.sessionId ?? sessJson.session?.id ?? "";
    expect(sessionId).toBeTruthy();

    const createdRes1 = await page.request.post(
      `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/live-surfaces`,
      {
        headers,
        data: { kind: "android", targetId: "avd-pixel-nara-1", viewerMode: "expanded", maxFps: 15 },
      },
    );
    expect(createdRes1.status(), await createdRes1.text()).toBe(201);
    const surface1 = (await createdRes1.json()) as { surfaceId: string; displayName: string };

    const createdRes2 = await page.request.post(
      `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/live-surfaces`,
      {
        headers,
        data: { kind: "android", targetId: "avd-pixel-nara-2", viewerMode: "expanded", maxFps: 15 },
      },
    );
    expect(createdRes2.status(), await createdRes2.text()).toBe(201);
    const surface2 = (await createdRes2.json()) as { surfaceId: string; displayName: string };

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/sessions/${sessionId}`);

    const pill = page.getByTestId("live-activity-pill");
    await expect(pill).toBeVisible();
    await expect(pill).toHaveAttribute("data-mode", "devices");
    await expect(page.getByTestId("live-surface-chip")).toContainText("기기 2대");

    const composerInput = page.locator("textarea").first();
    await composerInput.focus();
    await page.evaluate(() => {
      const origDesc = Object.getOwnPropertyDescriptor(window, "visualViewport");
      (window as unknown as { __origVvDesc?: PropertyDescriptor }).__origVvDesc = origDesc;
      const target = new EventTarget();
      const vv = {
        height: 460,
        width: 390,
        scale: 1,
        offsetTop: 0,
        offsetLeft: 0,
        pageTop: 0,
        pageLeft: 0,
        addEventListener: target.addEventListener.bind(target),
        removeEventListener: target.removeEventListener.bind(target),
        dispatchEvent: target.dispatchEvent.bind(target),
      };
      (window as unknown as { __e2eVV?: typeof vv }).__e2eVV = vv;
      Object.defineProperty(window, "visualViewport", {
        configurable: true,
        get: () => vv,
      });
      vv.dispatchEvent(new Event("resize"));
      window.dispatchEvent(new Event("resize"));
    });
    await expect(page.locator("[data-e810-shell='true']")).toHaveAttribute(
      "data-keyboard-open",
      "true",
    );
    await expect(pill).toBeHidden();

    await page.evaluate(() => {
      const win = window as unknown as {
        __e2eVV?: { height: number; dispatchEvent: (e: Event) => boolean };
        __origVvDesc?: PropertyDescriptor;
      };
      if (win.__e2eVV) {
        win.__e2eVV.height = 844;
        win.__e2eVV.dispatchEvent(new Event("resize"));
      }
      window.dispatchEvent(new Event("resize"));
      if (win.__origVvDesc) {
        Object.defineProperty(window, "visualViewport", win.__origVvDesc);
      } else {
        delete (window as unknown as { visualViewport?: unknown }).visualViewport;
      }
      (document.activeElement as HTMLElement | null)?.blur();
    });
    await expect(page.locator("[data-e810-shell='true']")).not.toHaveAttribute(
      "data-keyboard-open",
      "true",
    );
    await expect(pill).toBeVisible();

    await page.setViewportSize({ width: 667, height: 375 });
    await expect(page.getByTestId("live-activity-dock")).toBeHidden();
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(pill).toBeVisible();

    await page.getByTestId("live-surface-chip").click();
    const dialog = page.getByTestId("live-surface-dialog");
    await expect(dialog).toBeVisible();
    await expect(page.getByTestId("live-surface-mirror-bar")).toBeVisible();
    await expect(page.getByTestId("live-surface-device-name")).toBeVisible();

    const overflow = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    );
    expect(overflow).toBe(0);

    await page.getByTestId("live-surface-more").click();
    const menu = page.getByTestId("live-surface-options-menu");
    await expect(menu).toBeVisible();
    const menuBox = await menu.boundingBox();
    expect(menuBox).not.toBeNull();
    if (menuBox) {
      expect(menuBox.x).toBeGreaterThanOrEqual(0);
      expect(menuBox.x + menuBox.width).toBeLessThanOrEqual(390);
      expect(menuBox.y + menuBox.height).toBeLessThanOrEqual(844);
    }

    await page.getByTestId("live-surface-rotate").click();
    await expect(page.getByTestId("live-surface-canvas")).toHaveAttribute("data-rotated", "true");
    await expect(menu).toBeHidden();

    await page.getByTestId("live-surface-more").click();
    await expect(menu).toBeVisible();
    await page.getByTestId("live-surface-canvas").click({ force: true });
    await expect(menu).toBeHidden();
    await expect(dialog).toBeVisible();

    await page.setViewportSize({ width: 667, height: 375 });
    const landscapeFooter = await page.getByTestId("live-surface-control-owner").boundingBox();
    expect(landscapeFooter).not.toBeNull();
    if (landscapeFooter) {
      expect(landscapeFooter.y + landscapeFooter.height).toBeLessThanOrEqual(375);
    }
    await page.getByTestId("live-surface-more").click();
    const landscapeMenuBox = await menu.boundingBox();
    expect(landscapeMenuBox).not.toBeNull();
    if (landscapeMenuBox) {
      expect(landscapeMenuBox.y + landscapeMenuBox.height).toBeLessThanOrEqual(375);
    }
    await page.keyboard.press("Escape");
    await expect(menu).toBeHidden();

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.getByTestId("live-surface-switcher").click();
    await expect(menu).toHaveAttribute("data-mode", "switch");
    await page.keyboard.press("Escape");
    await expect(menu).toBeHidden();
    await expect(dialog).toBeVisible();

    await page.setViewportSize({ width: 390, height: 844 });
    await page.getByTestId("live-surface-more").click();
    await page.getByTestId("live-surface-switch-trigger").click();
    await expect(menu).toHaveAttribute("data-mode", "switch");
    await page.getByTestId(`live-surface-switch-item-${surface2.surfaceId}`).click();
    await expect(page.getByTestId("live-surface-device-name")).toHaveText(surface2.displayName);

    await page.getByTestId("live-surface-more").click();
    await expect(page.getByTestId("live-surface-power-off")).toContainText("미러링 종료");
    await page.getByTestId("live-surface-power-off").click();
    await expect(dialog).toBeVisible();
    await expect(page.getByTestId("live-surface-device-name")).toHaveText(surface1.displayName);

    await page.getByTestId("live-surface-more").click();
    await page.getByTestId("live-surface-power-off").click();
    await expect(dialog).toBeHidden();
    await expect(pill).toBeHidden();

    const listAfter = await page.request.get(
      `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/live-surfaces`,
      { headers },
    );
    expect(listAfter.status()).toBe(200);
    expect((await listAfter.json()).surfaces).toEqual([]);
  } finally {
    await server.stop();
  }
});

test("unified pill handles agents/both concurrent states and animated scroll-to-bottom dock", async ({
  page,
}) => {
  const server = await startE2eServer({
    useAfStub: true,
    env: (base, serverEnv) => {
      const fakeAdbDir = installFakeAdb(base);
      const currentPath = serverEnv.PATH ?? process.env.PATH ?? "";
      return {
        ...serverEnv,
        PATH: currentPath ? `${fakeAdbDir}${delimiter}${currentPath}` : fakeAdbDir,
      };
    },
  });
  const headers = { authorization: `Bearer ${server.token}` };
  try {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    const projRes = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { path: server.repo },
    });
    expect(projRes.ok(), await projRes.text()).toBe(true);
    const { project } = await projRes.json();

    const sessRes = await page.request.post(`${server.url}/api/sessions`, {
      headers,
      data: {
        projectId: project.id,
        role: "agent",
        provider: "claude",
        purpose: "Nara Concurrent Pill & Scroll Dock E2E",
      },
    });
    expect(sessRes.ok(), await sessRes.text()).toBe(true);
    const sessJson = (await sessRes.json()) as { sessionId?: string; session?: { id: string } };
    const sessionId = sessJson.sessionId ?? sessJson.session?.id ?? "";
    expect(sessionId).toBeTruthy();

    const createdRes = await page.request.post(
      `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/live-surfaces`,
      {
        headers,
        data: { kind: "android", targetId: "avd-pixel-both", viewerMode: "expanded", maxFps: 15 },
      },
    );
    expect(createdRes.status(), await createdRes.text()).toBe(201);
    const surface = (await createdRes.json()) as { surfaceId: string };

    let includeSubagent = true;
    await page.route(`**/api/sessions/${encodeURIComponent(sessionId)}/snapshot*`, async (route) => {
      if (route.request().method() !== "GET") {
        await route.continue();
        return;
      }
      const response = await route.fetch();
      const body = (await response.json()) as {
        session: { id: string; rootThreadId: string };
        threads: Array<{ id: string }>;
        turns: Array<{ id: string; threadId: string; sessionId: string; status: string; kind: string; startedAt: string; completedAt: string | null; error: null }>;
        items: Array<Record<string, unknown>>;
      };
      const threadId = body.threads[0]?.id ?? body.session.rootThreadId;
      const nowIso = "2026-12-28T07:00:00Z";
      if (body.turns.length === 0) {
        body.turns.push({
          id: "t-e2e-1",
          threadId,
          sessionId,
          status: "running",
          kind: "work",
          startedAt: nowIso,
          completedAt: null,
          error: null,
        });
      }
      const turnId = body.turns[0]!.id;
      const fillerItems = Array.from({ length: 18 }, (_, i) => ({
        sessionId,
        threadId,
        turnId,
        position: i,
        createdAt: nowIso,
        updatedAt: nowIso,
        item: {
          id: `msg-e2e-${i}`,
          kind: "assistant_message",
          status: "completed",
          text: `Line ${i + 1}\n\n${"Scroll test content ".repeat(12)}`,
        },
      }));
      body.items = includeSubagent
        ? [
            ...fillerItems,
            {
              sessionId,
              threadId,
              turnId,
              position: 18,
              createdAt: nowIso,
              updatedAt: nowIso,
              item: {
                id: "sub-e2e-1",
                kind: "subagent",
                status: "in_progress",
                childThreadId: "th-child-e2e",
                agentType: "explore",
                description: "Verify live activity dock",
              },
            },
          ]
        : fillerItems;
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify(body),
      });
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/sessions/${sessionId}`);

    const dock = page.getByTestId("live-activity-dock");
    const pill = page.getByTestId("live-activity-pill");
    const scrollBtn = page.getByTestId("scroll-to-bottom-button");
    await expect(pill).toBeVisible();
    await expect(pill).toHaveAttribute("data-mode", "both");
    await expect(dock).toHaveAttribute("data-scroll-visible", "false");
    await expect(scrollBtn).toBeDisabled();

    const scroller = page.getByTestId("transcript-scroll");
    await expect
      .poll(() => scroller.evaluate((el) => el.scrollHeight - el.clientHeight))
      .toBeGreaterThan(200);
    await page.waitForTimeout(250);
    await scroller.evaluate((el) => {
      el.scrollTop = 0;
      el.dispatchEvent(new Event("scroll", { bubbles: true }));
    });
    await expect(dock).toHaveAttribute("data-scroll-visible", "true");
    await expect(scrollBtn).toBeEnabled();
    await expect(scrollBtn).toHaveAttribute("aria-label", "맨 아래로 이동");

    await scrollBtn.click();
    await expect(dock).toHaveAttribute("data-scroll-visible", "false");

    await page.request.delete(
      `${server.url}/api/live-surfaces/${encodeURIComponent(surface.surfaceId)}`,
      { headers },
    );
    await page.reload({ waitUntil: "domcontentloaded" });
    await expect(pill).toBeVisible();
    await expect(pill).toHaveAttribute("data-mode", "agents");

    includeSubagent = false;
    await page.reload({ waitUntil: "domcontentloaded" });
    await expect(scroller).toBeVisible();
    await expect
      .poll(() => scroller.evaluate((el) => el.scrollHeight - el.clientHeight))
      .toBeGreaterThan(200);
    await page.waitForTimeout(250);
    await expect(dock).toHaveCount(0);
    await scroller.evaluate((el) => {
      el.scrollTop = 0;
      el.dispatchEvent(new Event("scroll", { bubbles: true }));
    });
    await expect(dock).toBeVisible();
    await expect(dock).toHaveAttribute("data-activity-mode", "none");
    await expect(pill).toHaveCount(0);
    await expect(scrollBtn).toBeEnabled();
    await scrollBtn.click();
    await expect(dock).toHaveCount(0);
  } finally {
    await server.stop();
  }
});
