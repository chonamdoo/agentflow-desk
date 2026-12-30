import { mkdirSync, unlinkSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import { deflateSync } from "node:zlib";
import { expect, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import { processesMentioning } from "./support/process-sweep";
import { startE2eServer } from "./support/server";

const shellQuote = (value: string) => `'${value.replaceAll("'", "'\\''")}'`;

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

function fakeClaudeSubagentScript(base: string): string {
  return `
import { existsSync, writeFileSync } from "node:fs";
import { createInterface } from "node:readline";

const base = ${JSON.stringify(base)};
const args = process.argv.slice(2);

if (args.includes("--version") || args.includes("-v")) {
  process.stdout.write("2.1.353 (Claude Code)\\n");
  process.exit(0);
}

const out = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
const baselinePath = base + "/baseline-done";
const releasePath = base + "/gate-release";

if (!existsSync(baselinePath)) {
  writeFileSync(baselinePath, "done\\n");
  const filler = Array.from(
    { length: 32 },
    (_, i) => "Line " + (i + 1) + ": real server transcript overflow check for live activity dock.",
  ).join("\\n\\n");
  out({
    type: "assistant",
    message: {
      id: "msg-overflow-1",
      content: [{ type: "text", text: filler }],
    },
  });
  out({
    type: "result",
    subtype: "success",
    is_error: false,
    result: filler,
    session_id: "claude-e2e-nara-dock",
  });
  process.exit(0);
}

out({
  type: "assistant",
  message: {
    id: "msg-sub-1",
    content: [
      {
        type: "tool_use",
        id: "child-dock-1",
        name: "Agent",
        input: {
          description: "Verify live activity dock",
          subagent_type: "explore",
          prompt: "Verify concurrent live activity pill and AgentsSheet",
        },
      },
    ],
  },
});

out({
  type: "system",
  subtype: "task_started",
  task_id: "task-child-dock-1",
  tool_use_id: "child-dock-1",
  task_type: "local_agent",
  description: "Verify live activity dock",
});

let stopped = false;
if (args.includes("--input-format")) {
  const rl = createInterface({ input: process.stdin, crlfDelay: Infinity });
  rl.on("line", (line) => {
    if (!line.trim()) return;
    let msg;
    try {
      msg = JSON.parse(line);
    } catch {
      return;
    }
    if (msg?.type === "control_request" && msg?.request?.subtype === "stop_task") {
      const reqId = String(msg.request_id ?? "");
      const taskId = String(msg.request.task_id ?? "");
      out({
        type: "control_response",
        response: { subtype: "success", request_id: reqId, response: {} },
      });
      if (taskId === "task-child-dock-1") {
        stopped = true;
        out({
          type: "system",
          subtype: "task_notification",
          task_id: taskId,
          tool_use_id: "child-dock-1",
          status: "stopped",
          summary: "Stopped via AgentsSheet",
        });
      }
    }
  });
}

const started = Date.now();
while (!existsSync(releasePath) && Date.now() - started < 60_000) {
  await new Promise((done) => setTimeout(done, 50));
}

if (!stopped) {
  out({
    type: "system",
    subtype: "task_notification",
    task_id: "task-child-dock-1",
    tool_use_id: "child-dock-1",
    status: "completed",
    summary: "Completed dock verification",
  });
}

out({
  type: "assistant",
  message: { content: [{ type: "text", text: "Dock E2E completed cleanly" }] },
});
out({
  type: "result",
  subtype: "success",
  is_error: false,
  result: "Dock E2E completed cleanly",
  session_id: "claude-e2e-nara-dock",
});
process.exit(0);
`;
}

function createFakeClaudeBin(base: string): string {
  const binDir = join(base, "af-bin");
  mkdirSync(binDir, { recursive: true });
  const script = join(base, "fake-claude-nara.mjs");
  writeFileSync(script, fakeClaudeSubagentScript(base));
  const bin = join(binDir, "fake-claude");
  writeFileSync(
    bin,
    `#!/bin/sh\nexec ${shellQuote(process.execPath)} ${shellQuote(script)} "$@"\n`,
    { mode: 0o755 },
  );
  return bin;
}

function crc32(bytes: Buffer): number {
  let crc = 0xffffffff;
  for (const byte of bytes) {
    crc ^= byte;
    for (let i = 0; i < 8; i += 1) {
      crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
    }
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function pngChunk(type: string, data: Buffer): Buffer {
  const typeBytes = Buffer.from(type, "ascii");
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length, 0);
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(Buffer.concat([typeBytes, data])), 0);
  return Buffer.concat([len, typeBytes, data, crcBuf]);
}

function makeSolidPng(width: number, height: number, r: number, g: number, b: number): Buffer {
  const signature = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8;
  ihdr[9] = 2;
  const row = Buffer.alloc(1 + width * 3);
  for (let x = 0; x < width; x += 1) {
    row[1 + x * 3] = r;
    row[2 + x * 3] = g;
    row[3 + x * 3] = b;
  }
  const raw = Buffer.concat(Array.from({ length: height }, () => row));
  return Buffer.concat([
    signature,
    pngChunk("IHDR", ihdr),
    pngChunk("IDAT", deflateSync(raw)),
    pngChunk("IEND", Buffer.alloc(0)),
  ]);
}

function installSwitchableFakeAdb(base: string): {
  binDir: string;
  failFlagPath: string;
  recoveredFrameFlagPath: string;
} {
  const binDir = join(base, "fake-adb-switch-bin");
  mkdirSync(binDir, { recursive: true });
  const frame1Path = join(binDir, "frame1.png");
  const frame2Path = join(binDir, "frame2.png");
  const dumpPath = join(binDir, "dumpsys.txt");
  const failFlagPath = join(binDir, "fail-capture");
  const recoveredFrameFlagPath = join(binDir, "use-frame-2");
  const adbPath = join(binDir, "adb");
  writeFileSync(frame1Path, FAKE_ANDROID_PNG);
  writeFileSync(frame2Path, makeSolidPng(120, 240, 32, 160, 96));
  writeFileSync(dumpPath, "mDreamingLockscreen=false\n");
  writeFileSync(
    adbPath,
    `#!/bin/sh
if [ "$3" = "exec-out" ]; then
  if [ -f '${failFlagPath.replaceAll("'", "'\\''")}' ]; then
    exit 1
  fi
  if [ -f '${recoveredFrameFlagPath.replaceAll("'", "'\\''")}' ]; then
    cat '${frame2Path.replaceAll("'", "'\\''")}'
    exit 0
  fi
  cat '${frame1Path.replaceAll("'", "'\\''")}'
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
  return { binDir, failFlagPath, recoveredFrameFlagPath };
}

test("mirror preserves draft and surface on X close, recovers new frames after capture failure, and clears frame on paired device revocation against real server", async ({
  browser,
  page,
}) => {
  let failFlagPath = "";
  let recoveredFrameFlagPath = "";
  const server = await startE2eServer({
    useAfStub: true,
    env: (base, serverEnv) => {
      const adb = installSwitchableFakeAdb(base);
      failFlagPath = adb.failFlagPath;
      recoveredFrameFlagPath = adb.recoveredFrameFlagPath;
      const currentPath = serverEnv.PATH ?? process.env.PATH ?? "";
      return {
        ...serverEnv,
        PATH: currentPath ? `${adb.binDir}${delimiter}${currentPath}` : adb.binDir,
      };
    },
  });
  const headers = { authorization: `Bearer ${server.token}` };
  let pairedContext: Awaited<ReturnType<typeof browser.newContext>> | null = null;
  try {
    await page.setViewportSize({ width: 1280, height: 800 });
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
        purpose: "Mirror recovery and revoke E2E",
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
        data: {
          kind: "android",
          targetId: "avd-pixel-recover",
          viewerMode: "expanded",
          maxFps: 15,
        },
      },
    );
    expect(createdRes.status(), await createdRes.text()).toBe(201);

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/sessions/${sessionId}`);

    const composerInput = page.locator("[data-composer-editor]").first();
    await expect(composerInput).toBeVisible();
    await composerInput.fill("보존할 초안");
    await expectComposerValue(composerInput, "보존할 초안");

    await page.getByTestId("live-surface-chip").click();
    const panel = page.getByTestId("live-surface-panel");
    const frameImg = panel.locator('img[alt$="live frame"]');
    await expect(panel).toBeVisible();
    await expect(frameImg).toBeVisible({ timeout: 10_000 });
    await expect
      .poll(() => frameImg.evaluate((el) => (el as HTMLImageElement).naturalWidth))
      .toBe(108);
    const initialSrc = await frameImg.getAttribute("src");
    expect(initialSrc).toBeTruthy();

    writeFileSync(recoveredFrameFlagPath, "1");
    writeFileSync(failFlagPath, "1");
    await expect(page.getByTestId("live-surface-disconnected-notice")).toBeVisible({
      timeout: 10_000,
    });
    await expect(frameImg).toHaveCount(0);

    unlinkSync(failFlagPath);
    await expect(frameImg).toBeVisible({ timeout: 10_000 });
    await expect
      .poll(() => frameImg.evaluate((el) => (el as HTMLImageElement).naturalWidth))
      .toBe(120);
    const recoveredSrc = await frameImg.getAttribute("src");
    expect(recoveredSrc).toBeTruthy();
    expect(recoveredSrc).not.toBe(initialSrc);

    await page.getByTestId("live-surface-close").click();
    await expect(panel).toBeHidden();
    await expectComposerValue(composerInput, "보존할 초안");

    const listAfterClose = await page.request.get(
      `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/live-surfaces`,
      { headers },
    );
    expect(listAfterClose.status()).toBe(200);
    expect((await listAfterClose.json()).surfaces).toHaveLength(1);

    const pairRes = await page.request.post(`${server.url}/api/network/mobile-pair`, {
      headers,
      data: { scope: "mobile:standard", allowLoopback: true },
    });
    expect(pairRes.status(), await pairRes.text()).toBe(200);
    const pair = (await pairRes.json()) as { code: string; environmentId: string };
    const exRes = await page.request.post(`${server.url}/api/auth/pair/exchange`, {
      data: {
        code: pair.code,
        deviceName: "Revoke Mirror Device",
        scope: "mobile:standard",
        env: pair.environmentId,
      },
    });
    expect(exRes.status(), await exRes.text()).toBe(200);
    const ex = (await exRes.json()) as {
      sessionId: string;
      sessionToken: string;
      boundHost: string;
    };

    pairedContext = await browser.newContext({
      extraHTTPHeaders: { authorization: `Bearer ${ex.sessionToken}` },
      viewport: { width: 1280, height: 800 },
    });
    const pairedPage = await pairedContext.newPage();
    await pairedPage.goto(`http://${ex.boundHost}/sessions/${sessionId}`);
    await pairedPage.getByTestId("live-surface-chip").click();
    const pairedPanel = pairedPage.getByTestId("live-surface-panel");
    const pairedFrameImg = pairedPanel.locator('img[alt$="live frame"]');
    await expect(pairedFrameImg).toBeVisible({ timeout: 10_000 });
    await expect
      .poll(() => pairedFrameImg.evaluate((el) => (el as HTMLImageElement).naturalWidth))
      .toBe(120);

    const revokeRes = await page.request.delete(
      `${server.url}/api/network/devices/${encodeURIComponent(ex.sessionId)}`,
      { headers },
    );
    expect(revokeRes.status(), await revokeRes.text()).toBe(200);
    expect(await revokeRes.json()).toMatchObject({ revoked: true });

    await expect(pairedFrameImg).toHaveCount(0, { timeout: 10_000 });
    await expect(
      pairedPage.getByRole("heading", { name: "호스트 접속 링크로 다시 연결하세요" }),
    ).toBeVisible({ timeout: 10_000 });
    const listAfterRevoke = await page.request.get(
      `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/live-surfaces`,
      { headers },
    );
    expect(listAfterRevoke.status()).toBe(200);
    const { surfaces: surfacesAfterRevoke } = (await listAfterRevoke.json()) as {
      surfaces: Array<{ surfaceId: string }>;
    };
    expect(surfacesAfterRevoke).toHaveLength(1);
    const surfaceIdAfterRevoke = surfacesAfterRevoke[0]?.surfaceId ?? "";
    expect(surfaceIdAfterRevoke).toBeTruthy();
    const revokedTicketRes = await page.request.post(
      `http://${ex.boundHost}/api/live-surfaces/${encodeURIComponent(surfaceIdAfterRevoke)}/ticket`,
      { headers: { authorization: `Bearer ${ex.sessionToken}` } },
    );
    expect([401, 403]).toContain(revokedTicketRes.status());
    await expectComposerValue(composerInput, "보존할 초안");
  } finally {
    await pairedContext?.close();
    await server.stop();
  }
});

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
    await expect(page.getByTestId("live-surface-chip")).toContainText("기기 2대 열림");

    const composerInput = page.locator("[data-composer-editor]").first();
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
    const dialog = page.getByTestId("live-surface-panel");
    const canvas = page.getByTestId("live-surface-canvas");
    await expect(dialog).toBeVisible();
    await expect(page.getByTestId("live-surface-mirror-bar")).toBeVisible();
    await expect(page.getByTestId("live-surface-device-name")).toBeVisible();

    await page.setViewportSize({ width: 1280, height: 800 });
    await expect(dialog).toHaveAttribute("data-mode", "docked");
    await expect(canvas).toBeVisible();
    await expect
      .poll(async () => {
        const box = await canvas.boundingBox();
        return box !== null && box.width > 100 && box.height > 100;
      })
      .toBe(true);

    const expand = page.getByTestId("live-surface-expand");
    const threadBody = page.getByTestId("thread-body-below-header");
    const actions = page.getByTestId("ambient-actions").filter({ visible: true }).last();
    await expand.click();
    await expect(threadBody).toHaveAttribute("inert", "");
    const bannerSpace = await page.addStyleTag({
      content: 'main:has([data-chat-header="true"]) { padding-top: 66px }',
    });
    await expect
      .poll(async () => {
        const header = await actions.boundingBox();
        const panel = await dialog.boundingBox();
        return (
          header !== null && panel !== null && header.y >= 66 && header.y + header.height <= panel.y
        );
      })
      .toBe(true);
    await actions.click();
    await page.getByRole("menuitem", { name: /^(?:내보내기|Export)$/ }).hover();
    await expect(page.getByTestId("thread-copy-json")).toBeVisible();
    await page.keyboard.press("Escape");
    await actions.focus();
    await page.keyboard.press("Enter");
    const exportMenuItem = page.getByRole("menuitem", { name: /^(?:내보내기|Export)$/ });
    await exportMenuItem.focus();
    await page.keyboard.press("ArrowRight");
    await expect(page.getByTestId("thread-copy-json")).toBeVisible();
    await page.keyboard.press("Escape");
    await bannerSpace.evaluate((el) => el.parentNode?.removeChild(el));
    await expand.click();
    await expect(threadBody).not.toHaveAttribute("inert", "");

    await page.setViewportSize({ width: 390, height: 844 });
    await expect(dialog).toHaveAttribute("data-mode", "fullscreen");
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
    await expect(canvas).toHaveAttribute("data-rotated", "true");
    await expect(menu).toBeHidden();

    await page.getByTestId("live-surface-more").click();
    await expect(menu).toBeVisible();
    await canvas.click({ force: true });
    await expect(menu).toBeHidden();
    await expect(dialog).toBeVisible();

    await page.setViewportSize({ width: 667, height: 375 });
    await expect(dialog).toHaveAttribute("data-mode", "fullscreen");
    await expect(canvas).toBeVisible();
    await expect
      .poll(async () => {
        const box = await canvas.boundingBox();
        return box !== null && box.width > 100 && box.height > 100;
      })
      .toBe(true);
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
    await expect(dialog).toHaveAttribute("data-mode", "docked");
    await page.getByTestId("live-surface-switcher").click();
    await expect(menu).toHaveAttribute("data-mode", "switch");
    await page.keyboard.press("Escape");
    await expect(menu).toBeHidden();
    await expect(dialog).toBeVisible();

    await page.setViewportSize({ width: 390, height: 844 });
    await expect(dialog).toHaveAttribute("data-mode", "fullscreen");
    await page.getByTestId("live-surface-more").click();
    await page.getByTestId("live-surface-switch-trigger").click();
    await expect(menu).toHaveAttribute("data-mode", "switch");
    await page.getByTestId(`live-surface-switch-item-${surface2.surfaceId}`).click();
    await expect(page.getByTestId("live-surface-device-name")).toHaveText(surface2.displayName);

    await page.getByTestId("live-surface-more").click();
    await expect(page.getByTestId("live-surface-power-off")).toContainText("실행 화면 종료");
    await page.getByTestId("live-surface-power-off").click();
    await expect(page.getByTestId("live-surface-power-off-confirm")).toBeVisible();
    await page.getByTestId("live-surface-power-off-confirm-btn").click();
    await expect(dialog).toBeVisible();
    await expect(page.getByTestId("live-surface-device-name")).toHaveText(surface1.displayName);

    await page.getByTestId("live-surface-more").click();
    await page.getByTestId("live-surface-power-off").click();
    await expect(page.getByTestId("live-surface-power-off-confirm")).toBeVisible();
    await page.getByTestId("live-surface-power-off-confirm-btn").click();
    await expect(dialog).toBeHidden();
    await expect(pill).toBeHidden();

    const chromeRes = await page.request.post(
      `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/live-surfaces`,
      {
        headers,
        data: { kind: "chrome", url: "https://example.local", viewerMode: "expanded", maxFps: 15 },
      },
    );
    expect(chromeRes.status(), await chromeRes.text()).toBe(201);
    await expect(pill).toBeVisible();
    await page.getByTestId("live-surface-chip").click();
    await expect(dialog).toBeVisible();

    await page.setViewportSize({ width: 1280, height: 800 });
    await expect(dialog).toHaveAttribute("data-mode", "docked");
    await expect(canvas).toBeVisible();
    await expect
      .poll(async () => {
        const box = await canvas.boundingBox();
        return box !== null && box.width > 100 && box.height > 100;
      })
      .toBe(true);

    await page.setViewportSize({ width: 667, height: 375 });
    await expect(dialog).toHaveAttribute("data-mode", "fullscreen");
    await page.getByTestId("live-surface-more").click();
    await expect(page.getByTestId("live-surface-rotate")).toBeHidden();
    await page.keyboard.press("Escape");
    await page.getByTestId("live-surface-text-toggle").click();
    const textBar = page.getByTestId("live-surface-text-bar");
    await expect(textBar).toBeVisible();

    const landscapeCanvasBox = await canvas.boundingBox();
    const textBarBox = await textBar.boundingBox();
    const chromeToolbarBox = await page.getByTestId("live-surface-toolbar").boundingBox();
    if (!landscapeCanvasBox || !textBarBox || !chromeToolbarBox) {
      throw new Error("Chrome preview, text input and toolbar must all be visible");
    }
    expect(landscapeCanvasBox.width).toBeGreaterThan(100);
    expect(landscapeCanvasBox.height).toBeGreaterThan(100);
    expect(landscapeCanvasBox.y + landscapeCanvasBox.height).toBeLessThanOrEqual(textBarBox.y + 1);
    expect(textBarBox.y + textBarBox.height).toBeLessThanOrEqual(375);
    expect(chromeToolbarBox.y + chromeToolbarBox.height).toBeLessThanOrEqual(375);

    await page.getByTestId("live-surface-more").click();
    await page.getByTestId("live-surface-power-off").click();
    await expect(page.getByTestId("live-surface-power-off-confirm")).toBeVisible();
    await page.getByTestId("live-surface-power-off-confirm-btn").click();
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

test("unified pill handles agents/both concurrent states, AgentsSheet, and animated scroll-to-bottom dock against real server", async ({
  page,
}) => {
  test.setTimeout(90_000);
  let dir = "";
  const server = await startE2eServer({
    pinPath: true,
    env: (base, serverEnv) => {
      dir = base;
      const fakeAdbDir = installFakeAdb(base);
      const fakeClaudeBin = createFakeClaudeBin(base);
      const currentPath = serverEnv.PATH ?? process.env.PATH ?? "";
      return {
        ...serverEnv,
        AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: "1",
        AFDESK_TEST_PROVIDER_BIN: fakeClaudeBin,
        PATH: currentPath ? `${fakeAdbDir}${delimiter}${currentPath}` : fakeAdbDir,
      };
    },
  });
  const headers = { authorization: `Bearer ${server.token}` };
  try {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(server.launchUrl);
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    const projRes = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { source: { type: "local", path: server.repo } },
    });
    expect(projRes.ok(), await projRes.text()).toBe(true);
    const { project } = await projRes.json();

    const patchRes = await page.request.patch(`${server.url}/api/projects/${project.id}`, {
      headers,
      data: { defaultProvider: "claude", autonomy: "supervised" },
    });
    expect(patchRes.ok(), await patchRes.text()).toBe(true);

    const sessRes = await page.request.post(`${server.url}/api/sessions`, {
      headers,
      data: {
        projectId: project.id,
        role: "agent",
        provider: "claude",
        autonomy: "supervised",
        input: { text: "prepare scrollable baseline transcript" },
      },
    });
    expect(sessRes.ok(), await sessRes.text()).toBe(true);
    const sessJson = (await sessRes.json()) as { sessionId?: string; session?: { id: string } };
    const sessionId = sessJson.sessionId ?? sessJson.session?.id ?? "";
    expect(sessionId).toBeTruthy();

    await expect
      .poll(
        async () => {
          const r = await page.request.get(
            `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/snapshot?turns=5`,
            { headers },
          );
          if (!r.ok()) return "";
          const j = (await r.json()) as { session?: { status?: string } };
          return j.session?.status ?? "";
        },
        { timeout: 20_000 },
      )
      .toMatch(/^(idle|completed)$/);

    const createdRes = await page.request.post(
      `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/live-surfaces`,
      {
        headers,
        data: { kind: "android", targetId: "avd-pixel-both", viewerMode: "expanded", maxFps: 15 },
      },
    );
    expect(createdRes.status(), await createdRes.text()).toBe(201);
    const surface = (await createdRes.json()) as { surfaceId: string };

    await page.goto(`${server.url}/sessions/${sessionId}`);

    const msgRes = await page.request.post(
      `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/messages`,
      {
        headers,
        data: {
          input: { text: "verify concurrent live activity dock", attachments: [] },
          whenBusy: "queue",
        },
      },
    );
    expect(msgRes.ok(), await msgRes.text()).toBe(true);

    const dock = page.getByTestId("live-activity-dock");
    const pill = page.getByTestId("live-activity-pill");
    const scrollBtn = page.getByTestId("scroll-to-bottom-button");
    await expect(pill).toBeVisible({ timeout: 20_000 });
    await expect(pill).toHaveAttribute("data-mode", "both", { timeout: 20_000 });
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

    const delRes = await page.request.delete(
      `${server.url}/api/live-surfaces/${encodeURIComponent(surface.surfaceId)}`,
      { headers },
    );
    expect(delRes.ok(), await delRes.text()).toBe(true);
    await expect(pill).toHaveAttribute("data-mode", "agents", { timeout: 20_000 });

    await page.getByTestId("subagent-wait-strip").click();
    const sheet = page.getByTestId("agents-sheet");
    await expect(sheet).toBeVisible();
    await expect(sheet.getByTestId("agents-sheet-row")).toHaveCount(1);
    await sheet.getByText("Verify live activity dock").click();
    await expect(sheet.getByTestId("agents-sheet-detail")).toBeVisible();
    await sheet.getByTestId("agents-sheet-back").click();
    await expect(sheet.getByTestId("agents-sheet-detail")).toHaveCount(0);
    await expect(sheet.getByTestId("agents-sheet-stop")).toBeVisible({ timeout: 15_000 });
    await sheet.getByTestId("agents-sheet-stop").click();
    await expect(page.getByText("하위 작업 멈춤을 요청했습니다.")).toBeVisible({ timeout: 10_000 });
    await page.keyboard.press("Escape");
    await expect(sheet).toHaveCount(0);

    await expect(dock).toHaveCount(0, { timeout: 20_000 });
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

    writeFileSync(join(dir, "gate-release"), "");
    await expect(page.getByText("Dock E2E completed cleanly")).toBeVisible({ timeout: 15_000 });
  } finally {
    try {
      if (dir) writeFileSync(join(dir, "gate-release"), "");
    } finally {
      await server.stop();
    }
    if (dir) {
      await expect.poll(() => processesMentioning(dir), { timeout: 10_000 }).toEqual([]);
    }
  }
});
