import { spawn } from "node:child_process";
import { once } from "node:events";
import { resolve } from "node:path";
import { createInterface } from "node:readline";
import { expect, type Request, test } from "@playwright/test";
import { setDocumentHidden } from "./support/tab-visibility";

test.use({ trace: "off", screenshot: "off" });
test("personal management uses a local owner and rechecks authorizations", async ({ page }) => {
  test.setTimeout(240000);
  const repo = resolve(import.meta.dirname, "../../../..");
  const child = spawn(
    "cargo",
    [
      "run",
      "--locked",
      "--quiet",
      "--manifest-path",
      "server-rs/Cargo.toml",
      "-p",
      "af-desk-server",
      "--features",
      "test-support",
      "--example",
      "personal_journey",
    ],
    { cwd: repo, stdio: ["pipe", "pipe", "inherit"] },
  );
  const exit = once(child, "exit");
  try {
    let onPaused: (() => void) | undefined;
    const waitPaused = () =>
      new Promise<void>((resolvePaused) => {
        onPaused = resolvePaused;
      });
    const lines = createInterface({ input: child.stdout });
    const readyPromise = new Promise<{ url: string; token: string }>((resolveReady) => {
      lines.on("line", (line) => {
        if (line.startsWith("PERSONAL_READY ")) {
          resolveReady(JSON.parse(line.slice(15)));
        } else if (line.trim() === "PERSONAL_PAUSED") {
          const cb = onPaused;
          onPaused = undefined;
          cb?.();
        }
      });
    });
    const server = await readyPromise;
    const { url, token } = server;
    const headers = { authorization: `Bearer ${token}` };
    const post = (path: string, data: unknown) =>
      page.request.post(`${url}/api/${path}`, { headers, data });
    expect((await post("setup/complete", {})).ok()).toBe(true);
    const readState = async () => {
      const response = await page.request.get(`${url}/api/snapshot`, { headers });
      expect(response.status()).toBe(200);
      const { capabilities } = await response.json();
      expect(capabilities.schema).toBe(1);
      return {
        read: capabilities.items["personal_assist.connector_read"]?.state,
        style: capabilities.items["personal_assist.reply_style"]?.state,
      };
    };
    const initial = await readState();
    expect(initial.read).toBe("unavailable");
    const closed = { read: "unavailable", style: initial.style };
    const opened = { read: "available", style: initial.style };
    let readsOpen = false;
    const openReads: string[] = [];
    const closedReads: string[] = [];
    const guardedRead = /^\/api\/bots\/[^/]+\/(messages|workflows\/[^/]+\/run)$/;
    page.on("request", (request) => {
      if (request.method() !== "POST") return;
      const { pathname } = new URL(request.url());
      if (guardedRead.test(pathname)) (readsOpen ? openReads : closedReads).push(pathname);
    });
    const bot = await post("bots", {
      slug: "personal-reader",
      displayName: "Personal reader",
      role: "editor",
    });
    expect(bot.status()).toBe(201);
    const botId = (await bot.json()).bot.botId;
    page.setDefaultTimeout(15000);
    await page.goto(`${url}/channels?token=${token}`, { waitUntil: "domcontentloaded" });
    const panel = page.getByTestId("personal-manager");
    const button = (name: string) => panel.getByRole("button", { name, exact: true });
    const consent = async (code: string, expectSuccess = true) => {
      await expect(panel.getByRole("checkbox")).not.toBeChecked();
      const client = panel.getByLabel("OAuth 클라이언트 ID");
      if (await client.isVisible()) await client.fill("test-client");
      await button("로그인 준비").click();
      const href = await panel
        .getByRole("link", { name: "Google에서 계정 선택 및 인증" })
        .getAttribute("href");
      if (!href) throw new Error("Missing authorization link");
      const login = new URL(href);
      const callback = new URL(login.searchParams.get("redirect_uri") ?? "");
      expect(callback.hostname).toBe("127.0.0.1");
      callback.searchParams.set("state", login.searchParams.get("state") ?? "");
      callback.searchParams.set("code", code);
      expect((await page.request.get(callback.href)).status()).toBe(200);
      if (expectSuccess) {
        await expect(button("봇 목록 불러오기")).toBeVisible();
      }
    };
    await page.getByTestId("channels-personal-toggle").click();
    await expect(panel).toBeVisible();
    await button("Gmail 연결").click();
    await expect(panel.getByRole("checkbox")).not.toBeChecked();
    const cancelClient = panel.getByLabel("OAuth 클라이언트 ID");
    if (await cancelClient.isVisible()) await cancelClient.fill("test-client");
    await button("로그인 준비").click();
    await expect(panel.getByRole("link", { name: "Google에서 계정 선택 및 인증" })).toBeVisible();
    const cancelReq = page.waitForResponse(
      (r) => r.url().endsWith("/oauth/cancel") && r.request().method() === "POST",
    );
    await button("취소").click();
    expect((await cancelReq).status()).toBe(200);

    await button("Gmail 연결").click();
    await consent("private-alpha");
    await panel.getByLabel("이 기기의 별칭").fill("업무");
    await button("별칭 저장").click();
    await expect(panel.getByText("업무", { exact: true })).toBeVisible();

    const isAccountsPoll = (request: Request) =>
      request.method() === "GET" &&
      new URL(request.url()).pathname === "/api/personal-connections/management";
    await page.waitForRequest(isAccountsPoll, { timeout: 7_000 });
    await setDocumentHidden(page, true);
    await expect(page.waitForRequest(isAccountsPoll, { timeout: 6_000 })).rejects.toThrow();
    const resumedResponse = page.waitForResponse(
      (response) => isAccountsPoll(response.request()) && response.status() === 200,
      { timeout: 3_000 },
    );
    await setDocumentHidden(page, false);
    const pollResp = await resumedResponse;
    await pollResp.json();
    await page.evaluate(
      () =>
        new Promise<void>((resolve) =>
          requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
        ),
    );
    await expect(panel.getByText("업무", { exact: true })).toBeVisible();
    await expect(panel.getByText("연결 상태가 바뀌었습니다. 다시 확인하세요.")).toHaveCount(0);

    await button("Gmail 연결").click();
    await consent("private-alpha", false);
    await expect(panel.getByRole("status")).toContainText("연결 또는 허용이 바뀌었습니다");
    const afterDup = await page.request.get(`${url}/api/personal-connections/management`, {
      headers,
    });
    expect((await afterDup.json()).connections).toHaveLength(1);

    await button("Gmail 연결").click();
    await consent("private-beta");
    await panel.getByLabel("이 기기의 별칭").fill("개인");
    await button("별칭 저장").click();
    await expect(panel.getByText("개인", { exact: true })).toBeVisible();

    await panel.getByRole("button", { name: /Gmail #1/ }).click();
    await button("봇 목록 불러오기").click();
    await panel.getByRole("combobox").selectOption(botId);
    await expect(button("메일 목록 허용")).toBeVisible();
    await expect(button("메일 목록 조회")).toHaveCount(0);
    expect(await readState()).toEqual(closed);
    await button("메일 목록 허용").focus();
    await page.keyboard.press("Enter");
    await expect(button("메일 목록 조회")).toBeVisible();
    expect(await readState()).toEqual(opened);
    expect(closedReads).toEqual([]);
    readsOpen = true;
    const search = panel.getByLabel("받은편지함 검색어");
    await panel.getByLabel("조회 날짜 · 서울").fill("2025-01-01");
    const ask = async (term: string, status: number) => {
      await search.fill(term);
      const request = page.waitForResponse(
        (r) => r.url().endsWith("/messages") && r.request().method() === "POST",
      );
      await button("메일 목록 조회").click();
      expect((await request).status()).toBe(status);
    };
    await ask("empty", 200);
    await expect(panel.getByText(/조건에 맞는 메일 0건/)).toBeVisible();
    await ask("paged", 200);
    await expect(
      panel.getByText("다음 페이지가 있습니다. 조건을 좁혀 주세요.", { exact: true }),
    ).toBeVisible();
    await ask("workflow", 200);
    await expect(panel.getByText("Selected", { exact: true })).toBeVisible();

    const mgmtBeforeRevoke = await (
      await page.request.get(`${url}/api/personal-connections/management`, { headers })
    ).json();
    const firstConn = mgmtBeforeRevoke.connections.find((c: { number?: number }) => c.number === 1);
    const firstGrant = firstConn.grants[0];
    expect(
      mgmtBeforeRevoke.connections.flatMap((c: { grants?: unknown[] }) => c.grants ?? []),
    ).toHaveLength(1);
    expect(openReads).toHaveLength(3);
    readsOpen = false;
    expect(
      (
        await page.request.put(`${url}/api/personal-connections/chat-permission`, {
          headers,
          data: {
            connectorId: firstConn.connectionId,
            operation: firstGrant.operation,
            botId: firstGrant.botId,
            conversationId: firstGrant.contextId,
            allow: false,
          },
        })
      ).status(),
    ).toBe(200);
    expect(await readState()).toEqual(closed);
    await button("새로고침").click();
    await expect(panel.getByLabel("조회 결과")).toHaveCount(0);
    await expect(panel.getByText("Selected", { exact: true })).toHaveCount(0);
    await expect(button("메일 목록 조회")).toHaveCount(0);

    await button("봇 목록 불러오기").click();
    await panel.getByRole("combobox").selectOption(botId);
    await expect(button("메일 목록 허용")).toBeVisible();
    await expect(button("메일 목록 조회")).toHaveCount(0);
    expect(await readState()).toEqual(closed);
    await button("메일 목록 허용").click();
    await expect(button("메일 목록 조회")).toBeVisible();
    await expect(panel.getByText("Selected", { exact: true })).toHaveCount(0);
    expect(await readState()).toEqual(opened);
    expect(closedReads).toEqual([]);
    readsOpen = true;
    await panel.getByLabel("조회 날짜 · 서울").fill("2025-01-01");

    const paused = waitPaused();
    await search.fill("pause workflow");
    await button("메일 목록 조회").click();
    await paused;
    await panel.getByRole("button", { name: /Gmail #2/ }).click();
    await panel.getByRole("button", { name: /Gmail #1/ }).click();
    child.stdin.write("resume\n");
    await expect(panel.getByLabel("조회 결과")).toHaveCount(0);

    await button("봇 목록 불러오기").click();
    await panel.getByRole("combobox").selectOption(botId);
    await panel.getByLabel("조회 날짜 · 서울").fill("2025-01-01");
    await page.setViewportSize({ width: 360, height: 740 });
    await expect(page.getByTestId("mobile-bottom-nav")).toBeVisible();
    expect(await panel.evaluate((el) => el.scrollWidth <= el.clientWidth + 1)).toBe(true);
    await ask("expired", 409);
    await expect(panel.getByText(/제공자 재인증 필요/)).toBeVisible();
    await button("연결 해제 및 재인증").click();
    await button("해제 후 재인증").click();
    await consent("private-alpha");
    await expect(panel.getByText("업무", { exact: true })).toHaveCount(0);
    await expect(panel.getByText("이 계정에 허용한 작업이 없습니다.")).toBeVisible();
    await button("연결 해제 및 재인증").click();
    await button("로컬 연결 해제").click();
    await expect(panel.getByText(/로컬 연결을 해제했습니다/)).toBeVisible();
    await panel.getByRole("button", { name: /Gmail #2/ }).click();
    await button("연결 해제 및 재인증").click();
    await button("로컬 연결 해제").click();
    await expect(panel.getByText(/로컬 연결을 해제했습니다/)).toBeVisible();
    const pageData = await page.request.get(`${url}/api/personal-connections/management`, {
      headers,
    });
    expect(pageData.headers()["cache-control"]).toBe("no-store");
    expect((await pageData.json()).connections).toEqual([]);
  } finally {
    child.stdin.end();
    await exit;
  }
});
