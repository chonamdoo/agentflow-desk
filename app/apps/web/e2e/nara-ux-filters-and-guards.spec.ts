import { type ChildProcess, execFileSync, spawn } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

const provider = String.raw`
import { appendFileSync, existsSync } from "node:fs";
import { createInterface } from "node:readline";
import { setTimeout as sleep } from "node:timers/promises";
import { dirname, join } from "node:path";
const args = process.argv.slice(2);
const out = (value) => console.log(JSON.stringify(value));
if (args.includes("--version")) { console.log("claude 2.1.300"); process.exit(0); }
if (args[0] === "auth") {
  out({loggedIn:true, authMethod:"oauth", email:"nara-ux@example.test"});
  process.exit(0);
}
const argTags = [...args.join(" ").matchAll(/NUX-([A-Z0-9]+)/g)];
let input;
const readInput = () =>
  (input ??= createInterface({input: process.stdin, crlfDelay: Infinity})[Symbol.asyncIterator]());
const streamInput = args.some((a, i) => a === "--input-format" && args[i + 1] === "stream-json");
let stdinText = "";
if (argTags.length === 0) {
  if (streamInput) {
    stdinText = (await readInput().next()).value ?? "";
  } else {
    for await (const line of readInput()) stdinText += line + "\n";
  }
}
const tags = argTags.length > 0 ? argTags : [...stdinText.matchAll(/NUX-([A-Z0-9]+)/g)];
const tag = tags.at(-1)?.[1] ?? "NONE";
const dir = dirname(process.argv[1]);
appendFileSync(join(dir, "hits"), tag + "\n");
if (tag.endsWith("HOLD")) {
  const gate = join(dir, "release");
  for (let i = 0; i < 600 && !existsSync(gate); i++) await sleep(50);
  if (!existsSync(gate)) process.exit(1);
}
if (tag === "FIRST") {
  const target = join(process.cwd(), "deploy-check.sh");
  out({type:"assistant", message:{id:"m-tool-" + process.pid, role:"assistant",
    model:"claude-fable-5-2", content:[{type:"tool_use", id:"tu-" + process.pid, name:"Edit", input:{file_path:target, old_string:"echo ok", new_string:"echo ok"}}]}});
  out({type:"user", message:{role:"user", content:[{type:"tool_result", tool_use_id:"tu-" + process.pid, content:"Updated deploy-check.sh"}]}});
}
const text = "reply " + tag;
out({type:"assistant", message:{id:"m-" + process.pid, role:"assistant",
  model:"claude-fable-5-2", content:[{type:"text",text}]}});
out({type:"result", subtype:"success", session_id:"probe-" + process.pid, result:text});
process.exit(0);
`;

async function startProjectServer(cwd: string): Promise<{ child: ChildProcess }> {
  const script =
    "const http=require('node:http');const s=http.createServer((_q,r)=>{r.writeHead(200,{'content-type':'text/html'});r.end('<!doctype html><title>Nara Server</title><h1>ok</h1>');});s.listen(0,'127.0.0.1',()=>{process.stdout.write(s.address().port+'\\n');});process.on('SIGTERM',()=>s.close(()=>process.exit(0)));";
  const child = spawn(process.execPath, ["-e", script], {
    cwd,
    env: { ...process.env, NODE_OPTIONS: "" },
    stdio: ["ignore", "pipe", "pipe"],
  });
  await new Promise<number>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error("project server start timed out")), 5_000);
    child.stdout?.on("data", (chunk: Buffer) => {
      const parsed = Number(chunk.toString("utf8").trim().split("\n")[0]);
      if (Number.isInteger(parsed) && parsed > 0) {
        clearTimeout(timer);
        resolve(parsed);
      }
    });
    child.once("exit", (code) => {
      clearTimeout(timer);
      reject(new Error(`project server exited: ${code}`));
    });
  });
  return { child };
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

function shotPath(filename: string, fallback: (name: string) => string): string {
  const dir = process.env.NARA_SCREENSHOT_DIR;
  if (dir) {
    mkdirSync(dir, { recursive: true });
    return join(dir, filename);
  }
  return fallback(filename);
}

async function setupFixture(page: Page) {
  let dir = "";
  const server = await startE2eServer({
    pinPath: true,
    env(base, env) {
      dir = join(base, "nara-ux-filters");
      mkdirSync(dir);
      const script = join(dir, "provider.mjs");
      const cli = join(dir, "claude");
      writeFileSync(script, provider);
      const command = [process.execPath, script]
        .map((p) => `'${p.replaceAll("'", "'\\''")}'`)
        .join(" ");
      writeFileSync(cli, `#!/bin/sh\nexec ${command} "$@"\n`, { mode: 0o755 });
      return {
        ...withClaudeDiscovery(base, env),
        AFDESK_TEST_PROVIDER_BIN: cli,
        PATH: `${dir}:${env.PATH}`,
      };
    },
  });
  const hits = () =>
    existsSync(join(dir, "hits"))
      ? readFileSync(join(dir, "hits"), "utf8").trim().split("\n").filter(Boolean)
      : [];
  const release = () => writeFileSync(join(dir, "release"), "ok");
  const api = async <T>(path: string, data?: unknown, method = data ? "POST" : "GET") => {
    const res = await page.request.fetch(`${server.url}/api${path}`, {
      method,
      data,
      headers: { authorization: `Bearer ${server.token}` },
    });
    expect(res.ok(), `${method} ${path} (${res.status()})`).toBeTruthy();
    return (await res.json()) as T;
  };
  const model = { provider: "claude", model: discoveredModel };
  await api(
    "/settings",
    {
      appearance: { language: "ko" },
      providers: {
        allowlist: [{ ...model, account: "default" }],
        pm: model,
        orchestrator: model,
      },
    },
    "PATCH",
  );
  await page.goto(server.launchUrl);
  await api("/setup/complete", {});
  const execFile = join(server.repo, "deploy-check.sh");
  writeFileSync(execFile, "#!/bin/sh\necho ok\n");
  chmodSync(execFile, 0o755);
  writeFileSync(join(server.repo, "notes.txt"), "hello world\n");
  execFileSync("git", ["add", "deploy-check.sh", "notes.txt"], { cwd: server.repo });
  execFileSync(
    "git",
    [
      "-c",
      "user.name=E2E",
      "-c",
      "user.email=e2e@example.test",
      "commit",
      "-m",
      "add fixture files",
    ],
    { cwd: server.repo },
  );
  const created = await api<{ project: { id: string } }>("/projects", {
    source: { type: "local", path: server.repo },
  });
  return { server, projectId: created.project.id, model, api, hits, release, close: server.stop };
}

test("Nara UX filters, queued 3-buttons & clamp, turn summary/file bundle guard, CJK Escape, host-row 44px, and landscape/mobile captures", async ({
  page,
}, info) => {
  test.setTimeout(150_000);
  const { server, projectId, model, api, hits, release, close } = await setupFixture(page);
  const projectServer = await startProjectServer(server.repo);
  try {
    const started = await api<{ status: string; sessionId: string }>("/sessions", {
      projectId,
      ...model,
      role: "agent",
      autonomy: "supervised",
      workKey: `e2e:nara-ux-filters-${Date.now()}`,
      purpose: "Verify Nara UX filters and guards",
      input: { text: "NUX-HOLD" },
    });
    expect(started.status).toBe("started");
    const sessionPath = `/sessions/${started.sessionId}`;

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${server.url}${sessionPath}`);
    await expect.poll(hits, { timeout: 20_000 }).toEqual(["HOLD"]);

    const filterGroup = page.getByTestId("sidebar-status-filter");
    await expect(filterGroup).toBeVisible();
    const filterGrid = await filterGroup.evaluate((el) => {
      const rects = Array.from(el.querySelectorAll("button")).map((b) => b.getBoundingClientRect());
      const rows = new Set(rects.map((r) => Math.round(r.top)));
      const cols = new Set(rects.map((r) => Math.round(r.left)));
      return {
        buttonCount: rects.length,
        rows: rows.size,
        cols: cols.size,
        overflow: el.scrollWidth - el.clientWidth,
        computed: getComputedStyle(el).gridTemplateColumns,
      };
    });
    expect(filterGrid.buttonCount).toBe(4);
    expect(filterGrid.rows, filterGrid.computed).toBe(2);
    expect(filterGrid.cols, filterGrid.computed).toBe(2);
    expect(filterGrid.overflow).toBeLessThanOrEqual(0);
    await expect(page.getByTestId("sidebar-filter-all")).toContainText("1");
    await expect(page.getByTestId("sidebar-filter-running")).toContainText("1");

    await page.getByTestId("sidebar-filter-waiting").click();
    await expect(page.getByTestId("sidebar-filter-empty")).toBeVisible();
    await page.getByTestId("sidebar-filter-reset").click();
    await expect(page.getByTestId("sidebar-filter-all")).toHaveAttribute("aria-pressed", "true");

    const composer = page.getByLabel("메시지", { exact: true });
    for (const msg of ["첫 대기 말 NUX-FIRST", "둘째 대기 말 NUX-SECOND"]) {
      await composer.fill(msg);
      const posted = page.waitForResponse(
        (r) => r.request().method() === "POST" && r.url().endsWith("/messages"),
      );
      await composer.press("Enter");
      expect((await posted).ok()).toBe(true);
    }

    await expect(page.getByTestId("queued-message")).toHaveCount(1);
    await expect(page.getByTestId("queued-waiting-toggle")).toContainText("기다리는 말 1");
    await expect(page.getByTestId("queued-send-now-warning")).toContainText(
      "지금 보내면 하던 답을 멈춰요",
    );
    await expect(page.getByTestId("queued-after-turn-btn")).toHaveAttribute("aria-pressed", "true");

    await setTheme(page, "dark");
    await page.screenshot({
      path: shotPath("nara-ux-1440-dark.png", (n) => info.outputPath(n)),
      fullPage: true,
    });
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth),
    ).toBe(0);

    await setTheme(page, "light");
    await page.screenshot({
      path: shotPath("nara-ux-1440-light.png", (n) => info.outputPath(n)),
      fullPage: true,
    });

    await page.getByTestId("queued-cancel-btn").click();
    await expectComposerValue(composer, "둘째 대기 말 NUX-SECOND");
    await expect(page.getByTestId("queued-waiting-toggle")).toHaveCount(0);
    await expect(page.getByTestId("queued-message")).toHaveCount(1);

    await page.getByTestId("queued-send-now-btn").click();
    await expect.poll(hits, { timeout: 30_000 }).toEqual(["HOLD", "FIRST"]);
    await expect(page.getByText("reply FIRST", { exact: true }).first()).toBeVisible({
      timeout: 30_000,
    });

    const turnSummary = page.getByTestId("turn-summary-row").first();
    await expect(turnSummary).toBeVisible({ timeout: 10_000 });
    await turnSummary.click();
    await expect(page.getByTestId("turn-summary-steps").first()).toBeVisible();

    const bundle = page.getByTestId("turn-file-bundle").first();
    await expect(bundle).toBeVisible();
    const bundleExecBtn = bundle.getByTestId("turn-bundle-file").first();
    await expect(bundleExecBtn).toHaveAttribute("data-executable", "true");

    await setTheme(page, "dark");
    await page.screenshot({
      path: shotPath("nara-ux-turn-files-1440-dark.png", (n) => info.outputPath(n)),
      fullPage: true,
    });

    await bundleExecBtn.click();
    const alert = page.getByRole("alertdialog");
    await expect(alert).toBeVisible();
    await expect(alert).toContainText("이 파일은 바로 실행하지 않아요");
    await expect(alert.getByRole("button", { name: "Finder에서 보기" })).toHaveCount(0);
    await alert.evaluate((el) => {
      el.dispatchEvent(
        new KeyboardEvent("keydown", { key: "Escape", isComposing: true, bubbles: true }),
      );
      window.dispatchEvent(
        new KeyboardEvent("keydown", { key: "Escape", keyCode: 229, bubbles: true }),
      );
    });
    await expect(alert).toBeVisible();
    await alert.getByRole("button", { name: "내용 보기" }).click();
    await expect(alert).toHaveCount(0);
    await expect(page.getByTestId("files-tree")).toBeVisible();
    await expect(page.getByText("파일을 선택하세요")).toHaveCount(0);
    await expect(page.getByTitle("deploy-check.sh", { exact: true })).toBeVisible();

    await page
      .getByRole("button", { name: /Close panel|패널 닫기/ })
      .first()
      .click();
    const overviewHostRow = page.getByTestId("host-server-row").first();
    await expect(overviewHostRow).toBeVisible({ timeout: 10_000 });
    const overviewMetrics = await overviewHostRow.evaluate((el) => {
      const rect = el.getBoundingClientRect();
      const title = el.querySelector("b");
      const subtitle = el.querySelector("small");
      return {
        height: Math.round(rect.height),
        titleSize: title ? getComputedStyle(title).fontSize : "",
        subtitleSize: subtitle ? getComputedStyle(subtitle).fontSize : "",
      };
    });
    expect(overviewMetrics.height).toBe(44);
    expect(overviewMetrics.titleSize).toBe("13px");
    expect(overviewMetrics.subtitleSize).toBe("12px");

    await composer.fill("NUX-HOLD");
    await composer.press("Enter");
    await expect.poll(hits, { timeout: 15_000 }).toEqual(["HOLD", "FIRST", "HOLD"]);
    const longLine = Array.from({ length: 40 }, (_, i) => `줄 ${i + 1}: 긴 대기 말 검증`).join(
      "\n",
    );
    for (const msg of ["큐1", "큐2", "큐3", "큐4", "큐5", longLine]) {
      await composer.fill(msg);
      const posted = page.waitForResponse(
        (r) => r.request().method() === "POST" && r.url().endsWith("/messages"),
      );
      await composer.press("Enter");
      expect((await posted).ok()).toBe(true);
    }
    await page.getByTestId("queued-waiting-toggle").click();
    for (const [w, h] of [
      [1440, 900],
      [390, 844],
    ] as const) {
      await page.setViewportSize({ width: w, height: h });
      await page.waitForTimeout(150);
      const composerBottom = await composer.evaluate((el) => el.getBoundingClientRect().bottom);
      expect(composerBottom, `composer visible at ${w}x${h}`).toBeLessThanOrEqual(h);
    }
    release();

    for (const [width, height] of [
      [390, 844],
      [320, 740],
    ] as const) {
      await page.setViewportSize({ width, height });
      await page.waitForTimeout(180);
      await setTheme(page, "dark");
      await page.screenshot({
        path: shotPath(`nara-ux-${width}-dark.png`, (n) => info.outputPath(n)),
        fullPage: true,
      });
      expect(
        await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth),
      ).toBe(0);

      await setTheme(page, "light");
      await page.screenshot({
        path: shotPath(`nara-ux-${width}-light.png`, (n) => info.outputPath(n)),
        fullPage: true,
      });
    }

    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(`${server.url}/inbox`);
    const navBtn = page.getByTestId("mobile-nav-button");
    await expect(navBtn).toBeVisible();
    await navBtn.click();
    const drawer = page.getByTestId("mobile-nav");
    await expect(drawer).toBeVisible();
    await expect(drawer.getByTestId("sidebar-filter-unread")).toContainText("0");
    await drawer.getByTestId("sidebar-filter-waiting").click();
    await expect(drawer).toBeVisible();
    const minTarget = await drawer
      .getByTestId("sidebar-status-filter")
      .evaluate((el) =>
        Math.min(
          ...Array.from(el.querySelectorAll("button")).map((b) => b.getBoundingClientRect().height),
        ),
      );
    expect(minTarget).toBeGreaterThanOrEqual(43.5);
    await drawer.evaluate((el) => {
      el.dispatchEvent(
        new KeyboardEvent("keydown", { key: "Escape", isComposing: true, bubbles: true }),
      );
    });
    await expect(drawer).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(drawer).toHaveCount(0);

    await page.setViewportSize({ width: 844, height: 390 });
    await page.goto(`${server.url}${sessionPath}`);
    await page.waitForTimeout(200);
    await setTheme(page, "dark");
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth),
    ).toBe(0);
    await expect(page.getByTestId("mobile-nav-button")).toBeVisible();
    await page.screenshot({
      path: shotPath("nara-ux-landscape-844x390-dark.png", (n) => info.outputPath(n)),
      fullPage: true,
    });
    await page.getByTestId("mobile-nav-button").click();
    const landDrawer = page.getByTestId("mobile-nav");
    await expect(landDrawer).toBeVisible();
    const waitClipped = await landDrawer
      .getByTestId("sidebar-filter-waiting")
      .evaluate((el) => el.scrollWidth > el.clientWidth + 1);
    expect(waitClipped).toBe(false);
    await page.keyboard.press("Escape");
  } finally {
    await stopChild(projectServer.child);
    await close();
  }
});
