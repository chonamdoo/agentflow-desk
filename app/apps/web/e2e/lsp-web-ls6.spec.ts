import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import {
  createServer as createHttpServer,
  request as httpRequest,
  type IncomingHttpHeaders,
} from "node:http";
import { type AddressInfo, createServer, connect as netConnect, type Socket } from "node:net";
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

type LegacyMode = "no_capabilities" | "no_lsp_manager" | "not_built" | "current";

interface LegacyProxy {
  url: string;
  lspHits: string[];
  rewrittenSnapshots: () => number;
  stop: () => Promise<void>;
}

function legacySnapshot(raw: string, mode: LegacyMode): string {
  const snap = JSON.parse(raw) as {
    capabilities?: { items?: Record<string, unknown> };
  };
  if (mode === "no_capabilities") delete snap.capabilities;
  if (mode === "no_lsp_manager" && snap.capabilities?.items) {
    delete snap.capabilities.items["lsp.manager"];
    delete snap.capabilities.items["lsp.bridge"];
  }
  if (mode === "not_built" && snap.capabilities?.items) {
    snap.capabilities.items["lsp.manager"] = { state: "unavailable", reason: "not_built" };
  }
  return JSON.stringify(snap);
}

async function startLegacyProxy(target: string, mode: LegacyMode): Promise<LegacyProxy> {
  const upstream = new URL(target);
  const lspHits: string[] = [];
  const sockets = new Set<Socket>();
  let rewritten = 0;
  let proxyHost = "";
  const forwardHeaders = (raw: IncomingHttpHeaders): IncomingHttpHeaders => {
    const next: IncomingHttpHeaders = { ...raw, host: upstream.host };
    if (typeof next.origin === "string" && proxyHost) {
      next.origin = next.origin.replaceAll(proxyHost, upstream.host);
    }
    if (typeof next.referer === "string" && proxyHost) {
      next.referer = next.referer.replaceAll(proxyHost, upstream.host);
    }
    return next;
  };
  const backHeaders = (raw: IncomingHttpHeaders): IncomingHttpHeaders => {
    const next: IncomingHttpHeaders = { ...raw };
    if (typeof next.location === "string" && proxyHost) {
      next.location = next.location.replaceAll(upstream.host, proxyHost);
    }
    return next;
  };
  const server = createHttpServer((clientReq, clientRes) => {
    const reqUrl = clientReq.url ?? "/";
    const pathname = new URL(reqUrl, upstream.origin).pathname;
    if (pathname.startsWith("/api/lsp")) {
      lspHits.push(`${clientReq.method ?? "GET"} ${pathname}`);
      if (mode !== "current") {
        clientReq.resume();
        clientRes.writeHead(404, { "content-type": "application/json" });
        clientRes.end(JSON.stringify({ error: { code: "not_found", message: "not found" } }));
        return;
      }
    }
    const rewrite =
      mode !== "current" && clientReq.method === "GET" && pathname === "/api/snapshot";
    const headers = forwardHeaders(clientReq.headers);
    if (rewrite) {
      headers["accept-encoding"] = "identity";
      delete headers["if-none-match"];
      delete headers["if-modified-since"];
      delete headers.range;
    }
    const upReq = httpRequest(
      {
        hostname: upstream.hostname,
        port: Number(upstream.port),
        method: clientReq.method,
        path: reqUrl,
        headers,
      },
      (upRes) => {
        const status = upRes.statusCode ?? 502;
        if (!rewrite || status !== 200) {
          clientRes.writeHead(status, backHeaders(upRes.headers));
          upRes.pipe(clientRes);
          return;
        }
        const chunks: Buffer[] = [];
        upRes.on("data", (chunk: Buffer) => chunks.push(chunk));
        upRes.on("end", () => {
          let rewrittenBody: string;
          try {
            rewrittenBody = legacySnapshot(Buffer.concat(chunks).toString("utf8"), mode);
          } catch {
            clientRes.writeHead(502, { "content-type": "application/json" });
            clientRes.end(
              JSON.stringify({ error: { code: "bad_gateway", message: "bad snapshot" } }),
            );
            return;
          }
          const body = Buffer.from(rewrittenBody, "utf8");
          rewritten += 1;
          const out = backHeaders(upRes.headers);
          delete out["transfer-encoding"];
          delete out["content-encoding"];
          delete out.etag;
          out["content-length"] = String(body.length);
          clientRes.writeHead(status, out);
          clientRes.end(body);
        });
      },
    );
    upReq.on("error", () => {
      if (!clientRes.headersSent) clientRes.writeHead(502);
      clientRes.end();
    });
    clientReq.pipe(upReq);
  });
  server.on("connection", (socket) => {
    sockets.add(socket);
    socket.on("close", () => sockets.delete(socket));
  });
  server.on("upgrade", (req, clientSocket, head) => {
    const upgradePath = new URL(req.url ?? "/", "http://127.0.0.1").pathname;
    if (upgradePath.startsWith("/api/lsp")) {
      lspHits.push(`UPGRADE ${upgradePath}`);
      if (mode !== "current") {
        clientSocket.write("HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n");
        clientSocket.destroy();
        return;
      }
    }
    const upSocket = netConnect(Number(upstream.port), upstream.hostname, () => {
      let raw = `${req.method} ${req.url} HTTP/${req.httpVersion}\r\n`;
      for (const [key, value] of Object.entries(forwardHeaders(req.headers))) {
        if (value === undefined) continue;
        for (const item of Array.isArray(value) ? value : [value]) raw += `${key}: ${item}\r\n`;
      }
      upSocket.write(`${raw}\r\n`);
      if (head.length > 0) upSocket.write(head);
      upSocket.pipe(clientSocket);
      clientSocket.pipe(upSocket);
    });
    sockets.add(upSocket);
    upSocket.on("close", () => sockets.delete(upSocket));
    upSocket.on("error", () => clientSocket.destroy());
    clientSocket.on("error", () => upSocket.destroy());
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", () => resolve()));
  proxyHost = `127.0.0.1:${(server.address() as AddressInfo).port}`;
  return {
    url: `http://${proxyHost}`,
    lspHits,
    rewrittenSnapshots: () => rewritten,
    stop: () =>
      new Promise<void>((resolve) => {
        for (const sock of sockets) sock.destroy();
        sockets.clear();
        server.closeAllConnections();
        server.close(() => resolve());
      }),
  };
}

async function withLegacyProxy(
  browser: Browser,
  mode: LegacyMode,
  body: (ctx: { page: Page; proxy: LegacyProxy; browserLspCalls: string[] }) => Promise<void>,
) {
  test.setTimeout(120_000);
  const server = await startE2eServer({ useAfStub: true });
  let proxy: LegacyProxy | null = null;
  const held: { ctx?: BrowserContext } = {};
  try {
    proxy = await startLegacyProxy(server.url, mode);
    const activeProxy = proxy;
    const sessionId = await setupProject(server, {
      "Cargo.toml": CARGO_TOML,
      "src/main.rs": MAIN_RS,
      "src/util.rs": UTIL_RS,
    });
    await enableLsp(server);
    const browserLspCalls: string[] = [];
    const opened = await openFile(
      browser,
      server,
      sessionId,
      "src/main.rs",
      activeProxy.url,
      (p) => {
        p.on("request", (req) => {
          if (new URL(req.url()).pathname.startsWith("/api/lsp")) browserLspCalls.push(req.url());
        });
        p.on("websocket", (ws) => {
          if (new URL(ws.url()).pathname.startsWith("/api/lsp")) browserLspCalls.push(ws.url());
        });
      },
      (c) => {
        held.ctx = c;
      },
    );
    await body({ page: opened.page, proxy: activeProxy, browserLspCalls });
  } finally {
    await held.ctx?.close();
    await proxy?.stop();
    await server.stop();
  }
}

const UNSUPPORTED_NOTICE =
  "이 Desk 서버 버전은 코드 분석을 지원하지 않습니다. 서버를 업데이트하면 쓸 수 있습니다.";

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
  const server = await startE2eServer({ useAfStub: true });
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

  test("real rust-analyzer: go to definition across files from a Korean line", async ({
    browser,
  }) => {
    await withRustSession(browser, async ({ page, queries }) => {
      await page.getByRole("button", { name: "코드 분석", exact: true }).click();
      await page.getByRole("tab", { name: "이동" }).click();
      await page.getByLabel("행", { exact: true }).fill("5");
      await page.getByLabel("열", { exact: true }).fill("11");
      const go = page.getByRole("button", { name: "정의로 이동" });
      const target = page.getByRole("button", { name: /^src\/util\.rs:1행/ });
      await retryUntilVisible(target, async () => {
        await go.click();
        await expect(go).toBeEnabled({ timeout: 30_000 });
      });
      expect(JSON.parse(queries.find((q) => q.includes('"definition"')) ?? "{}")).toMatchObject({
        operation: "definition",
        path: "src/main.rs",
        line: 4,
        character: 10,
      });
      await target.focus();
      await page.keyboard.press("Enter");
      await expect(page.getByText("src/util.rs 1행으로 이동했습니다.")).toBeVisible();
      await expect(page.getByText("pub fn helper").first()).toBeVisible();
      await expect(target).toBeVisible();
      await shot(page, "ls6-definition.png");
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

  test("missing, incompatible and then installed language server through the install card", async ({
    browser,
  }) => {
    test.setTimeout(180_000);
    let toolDir = "";
    const server = await startE2eServer({
      useAfStub: true,
      pinPath: true,
      env: (base, env) => {
        toolDir = join(base, "lsp-tools");
        mkdirSync(toolDir, { recursive: true });
        const rest = (env.PATH ?? "")
          .split(delimiter)
          .filter((dir) => dir && !existsSync(join(dir, "rust-analyzer")));
        for (const tool of ["cargo", "rustc"]) {
          const found = findOnPath(tool);
          if (found) symlinkSync(found, join(toolDir, tool));
        }
        return { ...env, PATH: [toolDir, ...rest].join(delimiter) };
      },
    });
    try {
      const sessionId = await setupProject(server, {
        "Cargo.toml": CARGO_TOML,
        "src/main.rs": MAIN_RS,
        "src/util.rs": UTIL_RS,
      });
      expect(await lspCapability(server)).toBe("unavailable");
      const { ctx, page } = await openFile(browser, server, sessionId, "src/main.rs");
      const lspCalls: string[] = [];
      const installCalls: string[] = [];
      page.on("request", (req) => {
        if (req.url().includes("/api/lsp/")) lspCalls.push(req.url());
        if (req.url().includes("/api/lsp/install")) installCalls.push(req.url());
      });
      const toggle = page.getByRole("button", { name: "코드 분석", exact: true });
      await toggle.click();
      await expect(page.getByText(/코드 분석이 꺼져 있습니다/)).toBeVisible();
      expect(lspCalls).toEqual([]);
      await shot(page, "ls6-disabled.png");

      await enableLsp(server);
      await page.reload({ waitUntil: "domcontentloaded" });
      await page.keyboard.press("Alt+2");
      await page.getByRole("tab", { name: "폴더", exact: true }).first().click();
      await selectFile(page, "src/main.rs");
      await page.getByRole("button", { name: "코드 분석", exact: true }).click();
      const card = page.getByRole("group", { name: "rust-analyzer 설치 안내" });
      await expect(card).toBeVisible({ timeout: 15_000 });
      await expect(card.getByText("설치되지 않음")).toBeVisible();
      await expect(
        card.getByText(/rustup component add rust-analyzer|rust-analyzer/).first(),
      ).toBeVisible();
      await shot(page, "ls6-missing.png");

      const proxy = join(toolDir, "rust-analyzer");
      writeFileSync(
        proxy,
        "#!/bin/sh\necho \"error: Unknown binary 'rust-analyzer' in official toolchain 'stable-x86_64-unknown-linux-gnu'.\" >&2\nexit 1\n",
      );
      chmodSync(proxy, 0o755);
      await card.getByRole("button", { name: "다시 확인" }).click();
      await expect(card.getByText("호환되지 않는 버전")).toBeVisible({ timeout: 15_000 });
      await shot(page, "ls6-incompatible.png");

      await card.getByRole("button", { name: "설치 없이 계속" }).click();
      await expect(page.getByText(/코드 분석 없이 계속합니다/)).toBeVisible();
      await expect(
        page.getByText("pub fn helper").or(page.getByText("mod util;")).first(),
      ).toBeVisible();
      await page.getByRole("button", { name: "설치 안내 다시 보기" }).click();
      await expect(card).toBeVisible();

      expect(RA, "needs a real rust-analyzer: rustup component add rust-analyzer").not.toBeNull();
      rmSync(proxy);
      symlinkSync(RA ?? "", proxy);
      await card.getByRole("button", { name: "다시 확인" }).click();
      await expect(page.getByRole("button", { name: "진단 실행" })).toBeVisible({
        timeout: 15_000,
      });
      await expect(card).toHaveCount(0);
      await shot(page, "ls6-installed.png");
      expect(installCalls).toEqual([]);
      await ctx.close();
    } finally {
      await server.stop();
    }
  });

  test("managed install proposal waits for desktop approval and the browser never approves or installs", async ({
    browser,
  }) => {
    test.setTimeout(150_000);
    const server = await startE2eServer({
      useAfStub: true,
      pinPath: true,
      env: (base, env) => {
        const toolDir = join(base, "lsp-tools");
        mkdirSync(toolDir, { recursive: true });
        const rest = (env.PATH ?? "")
          .split(delimiter)
          .filter((dir) => dir && !existsSync(join(dir, "rust-analyzer")));
        return { ...env, PATH: [toolDir, ...rest].join(delimiter) };
      },
    });
    try {
      const sessionId = await setupProject(server, {
        "Cargo.toml": CARGO_TOML,
        "src/main.rs": MAIN_RS,
        "src/util.rs": UTIL_RS,
      });
      await enableLsp(server);
      const owner = {
        authorization: `Bearer ${server.token}`,
        "content-type": "application/json",
      };
      const previewRes = await fetch(`${server.url}/api/lsp/install/preview`, {
        method: "POST",
        headers: owner,
        body: JSON.stringify({
          language: "rust",
          version: "2026-03-01",
          source: {
            officialProvider: "rust-lang/rust-analyzer",
            httpsUrl:
              "https://github.com/rust-lang/rust-analyzer/releases/download/2026-03-01/rust-analyzer",
            sha256: "a".repeat(64),
            sizeBytes: 128,
          },
        }),
      });
      const preview = (await previewRes.json()) as { proposal?: { approvalId?: string } };
      expect(previewRes.status, JSON.stringify(preview)).toBe(200);
      const approvalId = preview.proposal?.approvalId ?? "";
      expect(approvalId).not.toBe("");

      const { ctx, page } = await openFile(browser, server, sessionId, "src/main.rs");
      const installCalls: string[] = [];
      page.on("request", (req) => {
        if (req.url().includes("/api/lsp/install")) installCalls.push(req.url());
      });
      const region = await openCodeIntel(page);
      const card = region.getByRole("group", { name: "rust-analyzer 설치 안내" });
      await expect(card).toBeVisible({ timeout: 15_000 });
      await expect(card.getByText("데스크톱 앱 승인 대기")).toBeVisible();
      await expect(card.getByRole("status")).toContainText("브라우저에서는 승인할 수 없습니다");
      await expect(card.getByRole("button", { name: /승인/ })).toHaveCount(0);
      await shot(page, "ls6-install-pending-approval.png");

      const cancelRes = await fetch(`${server.url}/api/lsp/install/cancel`, {
        method: "POST",
        headers: owner,
        body: JSON.stringify({ approvalId }),
      });
      expect(cancelRes.status).toBe(200);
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
      await expect(cancelledCard.getByText("데스크톱 앱 승인 대기")).toHaveCount(0);
      await expect(cancelledCard.getByRole("button", { name: "다시 확인" })).toBeEnabled();

      const tools = join(server.home, "tools", "lsp", "rust-analyzer");
      expect(existsSync(tools)).toBe(false);
      expect(installCalls).toEqual([]);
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

test.describe("LS6 web code analysis against a legacy Desk server through a real loopback proxy", () => {
  const legacyModes: { mode: LegacyMode; label: string }[] = [
    { mode: "no_capabilities", label: "snapshot without capabilities and no /api/lsp routes" },
    { mode: "no_lsp_manager", label: "capabilities without lsp.manager and no /api/lsp routes" },
    { mode: "not_built", label: "lsp.manager reported as not_built and no /api/lsp routes" },
  ];

  for (const { mode, label } of legacyModes) {
    test(`legacy server: ${label} shows the update notice and makes zero /api/lsp calls`, async ({
      browser,
    }) => {
      await withLegacyProxy(browser, mode, async ({ page, proxy, browserLspCalls }) => {
        const region = await openCodeIntel(page);
        await expect(region.getByText(UNSUPPORTED_NOTICE)).toBeVisible({ timeout: 15_000 });
        await expect(region.getByRole("button", { name: "진단 실행" })).toHaveCount(0);
        await expect(region.getByRole("button", { name: "다시 확인" })).toHaveCount(0);
        await expect(region.getByRole("group", { name: "rust-analyzer 설치 안내" })).toHaveCount(0);
        await expect(
          page.getByText("pub fn helper").or(page.getByText("mod util;")).first(),
        ).toBeVisible();
        await page.waitForTimeout(1_500);
        await expect(region.getByText(UNSUPPORTED_NOTICE)).toBeVisible();
        await expect(region.getByRole("button", { name: "진단 실행" })).toHaveCount(0);
        await expect(region.getByRole("button", { name: "다시 확인" })).toHaveCount(0);
        await expect(region.getByRole("group", { name: "rust-analyzer 설치 안내" })).toHaveCount(0);
        expect(proxy.rewrittenSnapshots()).toBeGreaterThan(0);
        expect(browserLspCalls).toEqual([]);
        expect(proxy.lspHits).toEqual([]);
        await shot(page, `ls6-legacy-${mode}.png`);
      });
    });
  }

  test("control: the same proxy without the legacy rewrite calls /api/lsp and hides the update notice", async ({
    browser,
  }) => {
    await withLegacyProxy(browser, "current", async ({ page, proxy, browserLspCalls }) => {
      const region = await openCodeIntel(page);
      await expect.poll(() => proxy.lspHits.length, { timeout: 15_000 }).toBeGreaterThan(0);
      expect(proxy.lspHits).toContain("GET /api/lsp/status");
      expect(browserLspCalls.length).toBeGreaterThan(0);
      expect(proxy.rewrittenSnapshots()).toBe(0);
      await expect(
        region
          .getByRole("button", { name: "진단 실행" })
          .or(region.getByRole("group", { name: "rust-analyzer 설치 안내" }))
          .first(),
      ).toBeVisible({ timeout: 15_000 });
      await expect(region.getByText(UNSUPPORTED_NOTICE)).toHaveCount(0);
      await shot(page, "ls6-legacy-control.png");
    });
  });
});
