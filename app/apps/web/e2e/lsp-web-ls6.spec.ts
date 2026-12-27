import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { homedir } from "node:os";
import { delimiter, join } from "node:path";
import { LspReadResponseSchema } from "@codeden/contracts";
import {
  type Browser,
  type BrowserContext,
  expect,
  type Locator,
  type Page,
  test,
} from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const MAIN_RS = [
  "mod util;",
  "",
  "fn main() {",
  '    let 이름 = "😀"; let n = 없는함수(이름);',
  "    util::helper(n);",
  "}",
  "",
].join("\n");

const UTIL_RS = "pub fn helper(x: i32) -> i32 {\n    x\n}\n";

const CARGO_TOML = '[package]\nname = "ls6demo"\nversion = "0.1.0"\nedition = "2021"\n';

function findOnPath(bin: string): string | null {
  for (const dir of (process.env.PATH ?? "").split(delimiter)) {
    const candidate = join(dir, bin);
    if (dir && existsSync(candidate)) return candidate;
  }
  return null;
}

function realRustAnalyzer(): string | null {
  const found = findOnPath("rust-analyzer");
  if (!found) return null;
  try {
    const out = execFileSync(found, ["--version"], { encoding: "utf8", stdio: "pipe" });
    return /rust-analyzer \d/.test(out) ? found : null;
  } catch {
    return null;
  }
}

const RA = realRustAnalyzer();

function sha256(path: string): string {
  return createHash("sha256").update(readFileSync(path)).digest("hex");
}

async function setupProject(server: E2eServer, files: Record<string, string>) {
  const headers = { authorization: `Bearer ${server.token}`, "content-type": "application/json" };
  expect(
    (
      await fetch(`${server.url}/api/setup/complete`, {
        method: "POST",
        headers,
        body: JSON.stringify({}),
      })
    ).status,
  ).toBeLessThan(300);
  expect(
    (
      await fetch(`${server.url}/api/settings`, {
        method: "PATCH",
        headers,
        body: JSON.stringify({ appearance: { theme: "dark", language: "ko" } }),
      })
    ).status,
  ).toBeLessThan(300);
  for (const [rel, body] of Object.entries(files)) {
    const abs = join(server.repo, rel);
    mkdirSync(join(abs, ".."), { recursive: true });
    writeFileSync(abs, body, "utf8");
  }
  const git = (...args: string[]) =>
    execFileSync("git", args, { cwd: server.repo, stdio: "ignore" });
  git("add", ".");
  git("commit", "-q", "-m", "ls6 fixture");
  const proj = (await (
    await fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers,
      body: JSON.stringify({ source: { type: "local", path: server.repo } }),
    })
  ).json()) as { project?: { id: string }; id?: string };
  const projectId = proj.project?.id ?? proj.id ?? "";
  expect(projectId).not.toBe("");
  const sess = (await (
    await fetch(`${server.url}/api/sessions`, {
      method: "POST",
      headers,
      body: JSON.stringify({
        projectId,
        role: "agent",
        provider: "claude",
        purpose: "LS6 web code analysis",
        workKey: `task:ls6-${Date.now()}`,
      }),
    })
  ).json()) as { session?: { id: string; cwd?: string }; sessionId?: string };
  const sessionId = sess.session?.id ?? sess.sessionId ?? "";
  expect(sessionId).not.toBe("");
  return sessionId;
}

async function lspCapability(server: E2eServer): Promise<string> {
  const snap = (await (
    await fetch(`${server.url}/api/snapshot`, {
      headers: { authorization: `Bearer ${server.token}` },
    })
  ).json()) as { capabilities?: { items?: Record<string, { state: string }> } };
  return snap.capabilities?.items?.["lsp.manager"]?.state ?? "missing";
}

async function enableLsp(server: E2eServer) {
  const res = await fetch(`${server.url}/api/settings`, {
    method: "PATCH",
    headers: { authorization: `Bearer ${server.token}`, "content-type": "application/json" },
    body: JSON.stringify({ lsp: { enabled: true } }),
  });
  expect(res.status).toBeLessThan(300);
  await expect.poll(() => lspCapability(server), { timeout: 10_000 }).toBe("available");
}

async function openFile(
  browser: Browser,
  server: E2eServer,
  sessionId: string,
  path: string,
  origin: string = server.url,
  onPage: (page: Page) => void = () => undefined,
  onContext: (ctx: BrowserContext) => void = () => undefined,
) {
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 860 } });
  onContext(ctx);
  const page = await ctx.newPage();
  onPage(page);
  await page.goto(server.launchUrl.replace(server.url, origin), { waitUntil: "domcontentloaded" });
  await page.waitForURL((u) => !u.pathname.startsWith("/auth/callback"), { timeout: 15_000 });
  await page.goto(`${origin}/sessions/${encodeURIComponent(sessionId)}`, {
    waitUntil: "domcontentloaded",
  });
  await page.keyboard.press("Alt+2");
  const filesTab = page.getByRole("tab", { name: "폴더", exact: true }).first();
  await expect(filesTab).toBeVisible({ timeout: 15_000 });
  await filesTab.click();
  await stopFollowing(page);
  await selectFile(page, path);
  return { ctx, page };
}

async function stopFollowing(page: Page) {
  const follow = page.getByRole("button", { name: "따라가기", exact: true });
  await expect(follow).toBeVisible({ timeout: 15_000 });
  if ((await follow.getAttribute("aria-pressed")) === "true") await follow.click();
  await expect(follow).toHaveAttribute("aria-pressed", "false");
}

async function selectFile(page: Page, path: string) {
  const search = page.getByRole("textbox", { name: "파일 찾기" });
  await search.fill(path);
  const name = path.split("/").at(-1) ?? path;
  await page.getByTestId("files-tree").getByRole("button", { name }).first().click();
  await search.fill("");
}

async function shot(page: Page, name: string) {
  const dir = process.env.AF_EVIDENCE_DIR;
  if (dir) await page.screenshot({ path: join(dir, name) });
}

async function retryUntilVisible(target: Locator, attempt: () => Promise<void>) {
  const deadline = Date.now() + 60_000;
  while (!(await target.isVisible().catch(() => false))) {
    expect(Date.now(), "the language server never produced the expected result").toBeLessThan(
      deadline,
    );
    await attempt();
    await target.waitFor({ state: "visible", timeout: 500 }).catch(() => undefined);
  }
}

async function freeLoopbackPort(): Promise<number> {
  return await new Promise((resolve, reject) => {
    const srv = createServer();
    srv.once("error", reject);
    srv.listen(0, "127.0.0.1", () => {
      const addr = srv.address();
      const port = addr && typeof addr === "object" ? addr.port : 0;
      srv.close(() => (port ? resolve(port) : reject(new Error("no loopback port"))));
    });
  });
}

async function attachCookie(server: E2eServer, attachUrl: string) {
  const issue = (await (
    await fetch(`${server.url}/api/auth/device/issue`, {
      method: "POST",
      headers: { authorization: `Bearer ${server.token}`, "content-type": "application/json" },
      body: JSON.stringify({ label: "LS6 remote viewer" }),
    })
  ).json()) as { code: string; instanceId: string };
  const exchange = await fetch(`${attachUrl}/api/auth/device/exchange`, {
    method: "POST",
    headers: { "content-type": "application/json", origin: attachUrl },
    body: JSON.stringify({
      code: issue.code,
      deviceLabel: "LS6 remote viewer",
      instanceId: issue.instanceId,
    }),
  });
  expect(exchange.status).toBe(200);
  const pair = (exchange.headers.get("set-cookie") ?? "").split(";")[0] ?? "";
  const eq = pair.indexOf("=");
  expect(eq).toBeGreaterThan(0);
  return { name: pair.slice(0, eq), value: pair.slice(eq + 1) };
}

async function openCodeIntel(page: Page) {
  const toggle = page.getByRole("button", { name: "코드 분석", exact: true });
  await expect(toggle).toBeVisible({ timeout: 15_000 });
  await toggle.focus();
  await page.keyboard.press("Enter");
  await expect(toggle).toHaveAttribute("aria-expanded", "true");
  return page.getByRole("region", { name: "코드 분석" });
}

async function withRustSession(
  browser: Browser,
  body: (ctx: { server: E2eServer; page: Page; queries: string[] }) => Promise<void>,
) {
  expect(RA, "needs a real rust-analyzer: rustup component add rust-analyzer").not.toBeNull();
  test.setTimeout(150_000);
  const server = await startE2eServer({
    useAfStub: true,
    env: (_base, env) => {
      const realHome = homedir();
      return {
        ...env,
        RUSTUP_HOME: env.RUSTUP_HOME || join(realHome, ".rustup"),
        CARGO_HOME: env.CARGO_HOME || join(realHome, ".cargo"),
      };
    },
  });
  try {
    const sessionId = await setupProject(server, {
      "Cargo.toml": CARGO_TOML,
      "src/main.rs": MAIN_RS,
      "src/util.rs": UTIL_RS,
    });
    await enableLsp(server);
    const { ctx, page } = await openFile(browser, server, sessionId, "src/main.rs");
    const queries: string[] = [];
    const installCalls: string[] = [];
    page.on("request", (req) => {
      if (req.url().endsWith("/api/lsp/query")) queries.push(req.postData() ?? "");
      if (req.url().includes("/api/lsp/install")) installCalls.push(req.url());
    });
    await body({ server, page, queries });
    expect(installCalls).toEqual([]);
    await ctx.close();
  } finally {
    await server.stop();
  }
}

async function proposeRustInstall(artifact: Buffer, toolScript?: (artifactPath: string) => string) {
  let artifactPath = "";
  const server = await startE2eServer({
    useAfStub: true,
    pinPath: true,
    env: (base, env) => {
      const toolDir = join(base, "lsp-tools");
      mkdirSync(toolDir, { recursive: true });
      artifactPath = join(base, "rust-analyzer-artifact");
      writeFileSync(artifactPath, artifact);
      if (toolScript) {
        writeFileSync(join(toolDir, "curl"), toolScript(artifactPath), { mode: 0o755 });
      }
      const rest = (env.PATH ?? "")
        .split(delimiter)
        .filter((dir) => dir && !existsSync(join(dir, "rust-analyzer")));
      return { ...env, PATH: [toolDir, ...rest].join(delimiter) };
    },
  });
  const sessionId = await setupProject(server, {
    "Cargo.toml": CARGO_TOML,
    "src/main.rs": MAIN_RS,
    "src/util.rs": UTIL_RS,
  });
  await enableLsp(server);
  const previewRes = await fetch(`${server.url}/api/lsp/install/preview`, {
    method: "POST",
    headers: { authorization: `Bearer ${server.token}`, "content-type": "application/json" },
    body: JSON.stringify({
      language: "rust",
      version: "2026-03-01",
      source: {
        officialProvider: "rust-lang/rust-analyzer",
        httpsUrl:
          "https://github.com/rust-lang/rust-analyzer/releases/download/2026-03-01/rust-analyzer",
        sha256: createHash("sha256").update(artifact).digest("hex"),
        sizeBytes: artifact.length,
      },
    }),
  });
  const preview = (await previewRes.json()) as { proposal?: { approvalId?: string } };
  expect(previewRes.status, JSON.stringify(preview)).toBe(200);
  const approvalId = preview.proposal?.approvalId ?? "";
  expect(approvalId).not.toBe("");
  return { server, sessionId, approvalId };
}

test.describe("LS6 web code analysis on a real Desk server", () => {
  test("real rust-analyzer: keyboard, cancel, duplicate submit and diagnostics at Korean and emoji columns", async ({
    browser,
  }) => {
    await withRustSession(browser, async ({ page, queries }) => {
      const toggle = page.getByRole("button", { name: "코드 분석", exact: true });
      await expect(toggle).toBeVisible({ timeout: 15_000 });
      await toggle.focus();
      await page.keyboard.press("Enter");
      await expect(toggle).toHaveAttribute("aria-expanded", "true");

      const run = page.getByRole("button", { name: "진단 실행" });
      await expect(run).toBeVisible({ timeout: 15_000 });
      await run.click();
      await page.getByRole("button", { name: "취소" }).click();
      await expect(page.getByText("요청을 취소했습니다.")).toBeVisible();
      await expect(run).toBeEnabled();

      const diag = page
        .getByRole("button", { name: /^4행 27열 · 오류 · / })
        .filter({ hasText: "(E0425)" });
      let reply: unknown;
      await retryUntilVisible(diag, async () => {
        const before = queries.length;
        const response = page.waitForResponse((res) => res.url().endsWith("/api/lsp/query"));
        await run.dblclick();
        reply = await (await response).json();
        await expect(run).toBeEnabled({ timeout: 30_000 });
        expect(queries.length - before).toBe(1);
      });
      const sourceLine = Buffer.from(MAIN_RS.split("\n")[3] ?? "", "utf8");
      const startCharacter = sourceLine.indexOf("없는함수");
      const unresolved = LspReadResponseSchema.parse(reply).diagnostics.filter(
        (d) => d.code === "E0425",
      );
      expect(unresolved).toMatchObject([
        {
          path: "src/main.rs",
          severity: 1,
          range: {
            startLine: 3,
            startCharacter,
            endLine: 3,
            endCharacter: startCharacter + Buffer.byteLength("없는함수", "utf8"),
            encoding: "utf-8",
          },
        },
      ]);
      expect(JSON.parse(queries.at(-1) ?? "{}")).toMatchObject({
        language: "rust",
        operation: "diagnostics",
        path: "src/main.rs",
      });
      await diag.focus();
      await page.keyboard.press("Enter");
      await expect(page.getByText("src/main.rs 4행으로 이동했습니다.")).toBeVisible();
      await shot(page, "ls6-diagnostics.png");
    });
  });

  test("real rust-analyzer: change preview sends the unsaved buffer, shows a virtual diff, writes nothing and fits a narrow screen", async ({
    browser,
  }) => {
    await withRustSession(browser, async ({ server, page, queries }) => {
      const mainPath = join(server.repo, "src", "main.rs");
      const diskBefore = sha256(mainPath);
      await page.getByRole("button", { name: "코드 분석", exact: true }).click();
      await page.getByRole("tab", { name: "변경 미리보기" }).click();
      const box = page.getByLabel("미리보기 내용");
      await expect(box).toHaveValue(MAIN_RS);
      const draft = MAIN_RS.replace("없는함수(이름)", "이름.len() as i32").replace(
        "    util::helper(n);",
        "    util::helper(n);\n    미리보기전용();",
      );
      await box.fill(draft);
      const analyse = page.getByRole("button", { name: "미리보기 분석" });
      const region = page.getByRole("region", { name: "코드 분석" });
      const answered = region
        .getByText("문제 없음")
        .or(region.getByText(/\d+행 \d+열/))
        .first();
      const before = queries.length;
      await analyse.click();
      await expect(analyse).toBeEnabled({ timeout: 30_000 });
      await expect(answered).toBeVisible();
      expect(queries.length - before).toBe(1);
      expect(String(JSON.parse(queries.at(-1) ?? "{}").bufferText)).toBe(draft);
      await expect(
        page.getByTestId("lsp-virtual-diff").getByText("len() as i32").first(),
      ).toBeVisible({ timeout: 30_000 });
      expect(sha256(mainPath)).toBe(diskBefore);
      expect(readFileSync(mainPath, "utf8")).toBe(MAIN_RS);
      await shot(page, "ls6-preview.png");

      await page.setViewportSize({ width: 390, height: 844 });
      await stopFollowing(page);
      await selectFile(page, "src/main.rs");
      await expect(region).toBeVisible({ timeout: 15_000 });
      await region.getByRole("button", { name: "코드 분석", exact: true }).click();
      await expect(region.getByRole("tab", { name: "진단" })).toBeVisible();
      const overflow = await region.evaluate((el) => el.scrollWidth - el.clientWidth);
      expect(overflow).toBeLessThanOrEqual(1);
      const rect = await region.boundingBox();
      expect((rect?.x ?? -1) >= 0 && (rect?.width ?? 999) <= 390).toBe(true);
      await shot(page, "ls6-narrow.png");
    });
  });

  test("the owner approves a managed install proposal and the server installs it", async ({
    browser,
  }) => {
    test.setTimeout(150_000);
    const artifact = Buffer.from('#!/bin/sh\necho "rust-analyzer 1.0.0"\n');
    const { server, sessionId, approvalId } = await proposeRustInstall(
      artifact,
      (path) => `#!/bin/sh
while [ $# -gt 0 ]; do
  [ "$1" = "--output" ] && out="$2"
  shift
done
/bin/cp '${path}' "$out"
`,
    );
    try {
      const allowed = await fetch(`${server.url}/api/settings`, {
        method: "PATCH",
        headers: { authorization: `Bearer ${server.token}`, "content-type": "application/json" },
        body: JSON.stringify({ lsp: { enabled: true, directDownload: true } }),
      });
      expect(allowed.status).toBeLessThan(300);
      const { ctx, page } = await openFile(browser, server, sessionId, "src/main.rs");
      const region = await openCodeIntel(page);
      const card = region.getByRole("group", { name: "rust-analyzer 설치 안내" });
      const approved = page.waitForResponse((res) => res.url().endsWith("/api/lsp/install/action"));
      await card.getByRole("button", { name: "설치 승인" }).click();
      const response = await approved;
      expect(response.request().postDataJSON()).toMatchObject({
        action: "lsp.install.approve",
        approvalId,
        origin: "owner",
      });
      expect(response.status(), await response.text()).toBe(200);
      const installed = join(server.home, "tools", "lsp", "rust-analyzer", "2026-03-01");
      await expect
        .poll(() => existsSync(join(installed, "rust-analyzer")), { timeout: 30_000 })
        .toBe(true);
      await expect(card.getByTestId("lsp-install-proposal")).toHaveCount(0, { timeout: 15_000 });
      await shot(page, "ls6-install-approved.png");
      await ctx.close();
    } finally {
      await server.stop();
    }
  });

  test("the owner reviews a managed install proposal in the browser and rejects it without installing", async ({
    browser,
  }) => {
    test.setTimeout(150_000);
    const artifact = Buffer.alloc(128, "a");
    const { server, sessionId, approvalId } = await proposeRustInstall(artifact);
    try {
      const { ctx, page } = await openFile(browser, server, sessionId, "src/main.rs");
      const installCalls: string[] = [];
      page.on("request", (req) => {
        if (req.url().includes("/api/lsp/install")) installCalls.push(req.postData() ?? "");
      });
      const region = await openCodeIntel(page);
      const card = region.getByRole("group", { name: "rust-analyzer 설치 안내" });
      await expect(card).toBeVisible({ timeout: 15_000 });
      await expect(card.getByText("설치 승인 대기")).toBeVisible();
      const proposal = card.getByTestId("lsp-install-proposal");
      await expect(proposal).toContainText("2026-03-01");
      await expect(proposal).toContainText(createHash("sha256").update(artifact).digest("hex"));
      await expect(proposal.getByRole("button", { name: "설치 승인" })).toBeEnabled();
      await shot(page, "ls6-install-pending-approval.png");

      await proposal.getByRole("button", { name: "거절" }).click();
      await expect(card.getByText("설치를 취소함")).toBeVisible({ timeout: 15_000 });
      expect(installCalls.map((body) => JSON.parse(body))).toEqual([
        expect.objectContaining({ action: "lsp.install.cancel", approvalId }),
      ]);
      await page.reload({ waitUntil: "domcontentloaded" });
      await page.keyboard.press("Alt+2");
      await page.getByRole("tab", { name: "폴더", exact: true }).first().click();
      await selectFile(page, "src/main.rs");
      const reopened = await openCodeIntel(page);
      const cancelledCard = reopened.getByRole("group", { name: "rust-analyzer 설치 안내" });
      await expect(cancelledCard.getByText("설치를 취소함")).toBeVisible({ timeout: 15_000 });
      await expect(cancelledCard.getByRole("status")).toHaveCount(0);
      await shot(page, "ls6-install-cancelled.png");
      await cancelledCard.getByRole("button", { name: "다시 확인" }).click();
      await expect(cancelledCard.getByText("설치를 취소함")).toHaveCount(0, { timeout: 15_000 });
      await expect(cancelledCard.getByText("설치 승인 대기")).toHaveCount(0);
      await expect(cancelledCard.getByRole("button", { name: "다시 확인" })).toBeEnabled();

      const tools = join(server.home, "tools", "lsp", "rust-analyzer");
      expect(existsSync(tools)).toBe(false);
      expect(installCalls).toHaveLength(1);
      await ctx.close();
    } finally {
      await server.stop();
    }
  });

  test("remote ssh-attach viewer gets a read-only notice and no code analysis actions", async ({
    browser,
  }) => {
    test.setTimeout(120_000);
    const attachPort = await freeLoopbackPort();
    const attachUrl = `http://127.0.0.1:${attachPort}`;
    const server = await startE2eServer({
      useAfStub: true,
      env: (base, env) => {
        const hostModeFile = join(base, "host-mode");
        writeFileSync(hostModeFile, "normal\n", "utf8");
        return {
          ...env,
          AFDESK_HEADLESS_HOST: "1",
          AFDESK_HOST_MODE_FILE: hostModeFile,
          AFDESK_SSH_ATTACH_PORT: String(attachPort),
        };
      },
    });
    try {
      const sessionId = await setupProject(server, {
        "Cargo.toml": CARGO_TOML,
        "src/main.rs": MAIN_RS,
        "src/util.rs": UTIL_RS,
      });
      await enableLsp(server);
      const cookie = await attachCookie(server, attachUrl);
      const ctx = await browser.newContext({ viewport: { width: 1280, height: 860 } });
      await ctx.addCookies([{ ...cookie, url: attachUrl }]);
      const page = await ctx.newPage();
      const lspResponses: { url: string; status: number }[] = [];
      page.on("response", (res) => {
        if (res.url().includes("/api/lsp/")) {
          lspResponses.push({ url: res.url(), status: res.status() });
        }
      });
      await page.goto(`${attachUrl}/sessions/${encodeURIComponent(sessionId)}`, {
        waitUntil: "domcontentloaded",
      });
      await page.keyboard.press("Alt+2");
      const filesTab = page.getByRole("tab", { name: "폴더", exact: true }).first();
      await expect(filesTab).toBeVisible({ timeout: 15_000 });
      await filesTab.click();
      await stopFollowing(page);
      await selectFile(page, "src/main.rs");
      const toggle = page.getByRole("button", { name: "코드 분석", exact: true });
      await expect(toggle).toBeVisible({ timeout: 15_000 });
      await toggle.focus();
      await page.keyboard.press("Enter");
      const region = page.getByRole("region", { name: "코드 분석" });
      await expect(region.getByText(/원격 연결에서는 코드 분석을 쓸 수 없습니다/)).toBeVisible({
        timeout: 15_000,
      });
      await expect(region.getByRole("button", { name: "진단 실행" })).toHaveCount(0);
      await expect(region.getByRole("button", { name: "다시 확인" })).toHaveCount(0);
      expect(lspResponses.length).toBeGreaterThan(0);
      expect(lspResponses.every((r) => r.url.endsWith("/api/lsp/status") && r.status === 404)).toBe(
        true,
      );
      await expect(
        page.getByText("pub fn helper").or(page.getByText("mod util;")).first(),
      ).toBeVisible();
      await shot(page, "ls6-remote-attach.png");
      await ctx.close();
    } finally {
      await server.stop();
    }
  });
});
