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

test("unified live activity pill and minimal floating mirroring bar work end-to-end against real server", async ({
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

    const createdRes = await page.request.post(
      `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/live-surfaces`,
      {
        headers,
        data: { kind: "android", targetId: "avd-pixel-nara", viewerMode: "expanded", maxFps: 15 },
      },
    );
    expect(createdRes.status(), await createdRes.text()).toBe(201);

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/sessions/${sessionId}`);

    const pill = page.getByTestId("live-activity-pill");
    await expect(pill).toBeVisible();
    await expect(pill).toHaveAttribute("data-mode", "devices");
    await expect(page.getByTestId("live-surface-chip")).toBeVisible();

    await page.evaluate(() => {
      document.documentElement.setAttribute("data-keyboard-open", "true");
    });
    await expect(pill).toBeHidden();
    await page.evaluate(() => {
      document.documentElement.removeAttribute("data-keyboard-open");
    });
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
    await page.keyboard.press("Escape");
    await expect(menu).toBeHidden();
    await expect(dialog).toBeVisible();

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
