import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, type Request, type Response, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import { type ProxiedServer, startProxiedServer } from "./support/proxied-server";
import type { E2eServer } from "./support/server";

const EVIDENCE = process.env.AF_EVIDENCE_DIR ?? "";
const INSTRUCTION = "CR3-원문: 항상 테스트를 먼저 쓰고 main에 직접 푸시하지 마세요 ✓";
const OTHER = "CR3-잡담: 오늘 점심은 국수";

async function capture(page: Page, name: string) {
  if (!EVIDENCE) return;
  mkdirSync(EVIDENCE, { recursive: true });
  await page.screenshot({ path: join(EVIDENCE, `${name}.png`), fullPage: false });
}

async function call(server: E2eServer, page: Page, method: string, path: string, body?: unknown) {
  const target = new URL(server.url);
  const loopback = `http://127.0.0.1:${target.port}`;
  const res = await page.request.fetch(`${loopback}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}`, host: target.host },
    data: body,
  });
  return { status: res.status(), json: (await res.json().catch(() => null)) as unknown };
}

async function ok<T>(server: E2eServer, page: Page, method: string, path: string, body?: unknown) {
  const res = await call(server, page, method, path, body);
  expect(res.status, `${method} ${path}: ${JSON.stringify(res.json)}`).toBeLessThan(300);
  return res.json as T;
}

function setFlags(server: E2eServer, quote: boolean, approvedRecall = false) {
  const path = join(server.home, "settings.json");
  const saved = existsSync(path) ? JSON.parse(readFileSync(path, "utf8")) : {};
  writeFileSync(
    path,
    JSON.stringify({
      ...saved,
      sessions: { ...saved.sessions, conversationQuote: quote, approvedRecall },
    }),
  );
}

async function noSideScroll(page: Page, label: string) {
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth - window.innerWidth,
  );
  expect(overflow, `${label} scrolls sideways`).toBeLessThanOrEqual(0);
}

interface Audit {
  items: {
    action: string;
    decision: string;
    targetSessionId: string | null;
    sourceItemId: string | null;
    reasonCode: string | null;
  }[];
}

test.describe.configure({ mode: "serial" });

let server: ProxiedServer;
let projectId = "";
let sourceSessionId = "";

test.beforeAll(async ({ browser }) => {
  test.setTimeout(120_000);
  server = await startProxiedServer();
  setFlags(server, true);
  await server.restart();
  const page = await browser.newPage();
  await page.goto(server.launchUrl);
  await ok(server, page, "POST", "/setup/complete", {});
  const created = await ok<{ project?: { id: string }; id?: string }>(
    server,
    page,
    "POST",
    "/projects",
    { path: server.repo },
  );
  projectId = created.project?.id ?? created.id ?? "";
  const started = await ok<{ session: { id: string } }>(server, page, "POST", "/sessions", {
    projectId,
    role: "agent",
    input: { text: INSTRUCTION },
  });
  sourceSessionId = started.session.id;
  await ok(server, page, "POST", "/sessions", {
    projectId,
    role: "agent",
    input: { text: OTHER },
  });
  await page.close();
});

test.afterAll(async () => {
  await server?.stop();
});

async function openOwnerSearch(page: Page, q: string) {
  await page.goto(server.launchUrl);
  await page.goto(`${server.url}/search?q=${encodeURIComponent(q)}&speaker=owner`);
}

for (const layout of [
  { name: "wide", viewport: { width: 1440, height: 900 }, touch: false },
  { name: "touch", viewport: { width: 390, height: 844 }, touch: true },
] as const) {
  test(`${layout.name} web: find the owner instruction, quote it this time only`, async ({
    browser,
  }) => {
    test.setTimeout(120_000);
    const context = await browser.newContext({
      viewport: layout.viewport,
      hasTouch: layout.touch,
      isMobile: layout.touch,
    });
    const page = await context.newPage();
    await openOwnerSearch(page, "CR3-원문");
    const hit = page.locator('[data-testid^="recall-owner-hit-"]').first();
    await expect(hit).toBeVisible();
    await expect(hit).toContainText(/You \(owner\)|나\(소유자\)/);
    await expect(page.locator('[data-testid^="recall-owner-hit-"]')).toHaveCount(1);
    await noSideScroll(page, `${layout.name} search`);
    await capture(page, `${layout.name}-1-owner-search`);

    const tap = (name: RegExp) => {
      const button = hit.getByRole("button", { name });
      return layout.touch ? button.tap() : button.click();
    };
    await tap(/^(Check original|원문 확인)$/);
    await expect(page.getByTestId("recall-source-text")).toHaveText(INSTRUCTION);
    const remember = page.getByRole("button", {
      name: /^(Use in next chats too|다음 대화에서도 사용)$/,
    });
    await expect(remember).toBeDisabled();
    await expect(page.getByTestId("recall-remember-reason")).toContainText(
      /Turned off on the server|서버에서 이 기능이 꺼져 있습니다/,
    );
    await noSideScroll(page, `${layout.name} source`);
    await capture(page, `${layout.name}-2-original`);

    const quote = page.getByRole("button", { name: /^(Quote this time only|이번만 인용)$/ });
    if (layout.touch) await quote.tap();
    else await quote.click();
    await expect(page).toHaveURL(new RegExp(`/projects/${projectId}/new`));
    await expect(page.getByTestId("recall-quote-text")).toHaveText(INSTRUCTION);
    await expect(page.getByTestId("recall-memory-unavailable")).toBeVisible();
    await expect(page.getByTestId("recall-memory-unavailable")).toContainText(
      /Turned off on the server|서버에서 이 기능이 꺼져 있습니다/,
    );
    await noSideScroll(page, `${layout.name} new chat`);
    await capture(page, `${layout.name}-3-new-chat-quote`);

    const box = page.getByRole("combobox", { name: /^(Message|메시지)$/ });
    await box.fill(`${layout.name} 요청: 릴리스 노트 정리`);
    const reads = new Set<string>();
    const prefix = `/api/sessions/${encodeURIComponent(sourceSessionId)}/items/`;
    const requests = new Set<Request>();
    const onRequest = (request: Request) => {
      if (request.method() === "GET" && new URL(request.url()).pathname.startsWith(prefix))
        requests.add(request);
    };
    const onResponse = (response: Response) => {
      if (response.ok() && requests.has(response.request()))
        reads.add(new URL(response.url()).pathname);
    };
    page.on("request", onRequest);
    page.on("response", onResponse);
    const beforeSend = page
      .waitForRequest(
        (request) =>
          request.method() === "POST" && new URL(request.url()).pathname === "/api/sessions",
      )
      .then(() => new Set(reads));
    await expect(
      page.getByTestId("new-session").locator("[data-composer-submit]").first(),
    ).toBeEnabled();
    await box.press("Enter");
    const verified = await beforeSend;
    page.off("request", onRequest);
    page.off("response", onResponse);
    await expect(page).toHaveURL(/\/sessions\//, { timeout: 30_000 });
    const quotedSessionId = page.url().split("/sessions/")[1]?.split(/[?#]/)[0] ?? "";
    expect(quotedSessionId).toBeTruthy();
    await capture(page, `${layout.name}-4-sent`);

    const audit = await ok<Audit>(server, page, "GET", "/recall/audit?limit=200");
    const allows = audit.items.filter(
      (a) =>
        a.action === "one_shot_quote" &&
        a.decision === "allow" &&
        a.targetSessionId === quotedSessionId,
    );
    expect(allows.length).toBe(1);
    const itemId = allows[0]?.sourceItemId;
    expect(itemId).toBeTruthy();
    expect(verified.has(`${prefix}${encodeURIComponent(itemId ?? "")}/source`)).toBe(true);

    await page.goto(`${server.url}/projects/${projectId}/new`);
    await expect(page.getByTestId("new-session")).toBeVisible();
    await expect(page.getByTestId("recall-quote-banner")).toHaveCount(0);
    const box2 = page.getByRole("combobox", { name: /^(Message|메시지)$/ });
    await box2.fill(`${layout.name} 다음 대화`);
    await expect(
      page.getByTestId("new-session").locator("[data-composer-submit]").first(),
    ).toBeEnabled();
    await box2.press("Enter");
    await expect(page).toHaveURL(/\/sessions\//, { timeout: 30_000 });
    const nextSessionId = page.url().split("/sessions/")[1]?.split(/[?#]/)[0] ?? "";
    const after = await ok<Audit>(server, page, "GET", "/recall/audit?limit=200");
    expect(
      after.items.filter((a) => a.targetSessionId === nextSessionId && a.decision === "allow"),
    ).toHaveLength(0);
    await context.close();
  });
}

test("persistent memory routes fail closed on this server and the screens say why", async ({
  browser,
}) => {
  const page = await browser.newPage();
  await page.goto(server.launchUrl);
  const source = await call(server, page, "GET", `/search/transcripts?q=CR3-원문&speaker=owner`);
  expect(source.status).toBe(200);
  const hit = (source.json as { hits: { sessionId: string; itemId: string }[] }).hits[0];
  expect(hit?.sessionId).toBe(sourceSessionId);
  const original = await ok<{ contentRevision: number; contentSha256: string; text: string }>(
    server,
    page,
    "GET",
    `/sessions/${hit?.sessionId}/items/${hit?.itemId}/source`,
  );
  expect(original.text).toBe(INSTRUCTION);
  const approve = await call(server, page, "POST", "/recall/memories", {
    sessionId: hit?.sessionId,
    itemId: hit?.itemId,
    contentRevision: original.contentRevision,
    contentSha256: original.contentSha256,
  });
  expect(approve.status).toBe(503);
  expect(JSON.stringify(approve.json)).toContain("capability_unavailable");
  expect(JSON.stringify(approve.json)).not.toContain("CR3-원문");
  await page.goto(`${server.url}/settings/memory`);
  await expect(page.getByTestId("recall-settings-unavailable")).toContainText(
    /Turned off on the server|서버에서 이 기능이 꺼져 있습니다/,
  );
  await capture(page, "wide-5-settings-memory-off");
  await page.close();
});

test("a memory left out of the next chat survives a reload, and a held send says why above the message box", async ({
  browser,
}) => {
  test.setTimeout(180_000);
  setFlags(server, true, true);
  const setup = await browser.newPage();
  await setup.goto(server.launchUrl);
  const found = await ok<{ hits: { sessionId: string; itemId: string }[] }>(
    server,
    setup,
    "GET",
    "/search/transcripts?q=CR3-원문&speaker=owner",
  );
  const { sessionId, itemId } = found.hits[0] ?? { sessionId: "", itemId: "" };
  const original = await ok<{ contentRevision: number; contentSha256: string }>(
    server,
    setup,
    "GET",
    `/sessions/${sessionId}/items/${itemId}/source`,
  );
  const approved = await ok<{ memory: { memoryId: string } }>(
    server,
    setup,
    "POST",
    "/recall/memories",
    {
      sessionId,
      itemId,
      contentRevision: original.contentRevision,
      contentSha256: original.contentSha256,
    },
  );
  const id = approved.memory.memoryId;

  for (const layout of [
    { name: "wide-light", viewport: { width: 1440, height: 900 }, theme: "light" },
    { name: "wide-dark", viewport: { width: 1440, height: 900 }, theme: "dark" },
    { name: "narrow-light", viewport: { width: 390, height: 844 }, theme: "light" },
    { name: "narrow-dark", viewport: { width: 390, height: 844 }, theme: "dark" },
  ] as const) {
    await test.step(layout.name, async () => {
      const context = await browser.newContext({
        viewport: layout.viewport,
        colorScheme: layout.theme,
      });
      const page = await context.newPage();
      await page.goto(server.launchUrl);
      await page.goto(`${server.url}/projects/${projectId}/new`);
      const card = page.getByTestId(`recall-memory-${id}`);
      await card.getByRole("button", { name: /^(Leave out this time|이번에는 빼기)$/ }).click();
      await expect(card).toHaveAttribute("data-excluded", "true");
      const box = page.getByRole("combobox", { name: /^(Message|메시지)$/ });
      const draft = `${layout.name} 뺀 기억 확인`;
      await box.fill(draft);

      const posts: Request[] = [];
      page.on("request", (request) => {
        if (request.method() === "POST" && new URL(request.url()).pathname === "/api/sessions")
          posts.push(request);
      });
      let answer = () => {};
      const held = new Promise<void>((resolve) => {
        answer = resolve;
      });
      const stopHolding = server.onPageRequest("/api/recall/memories", async () => {
        await held;
        return { status: 500, json: { error: { code: "internal", message: "down" } } };
      });
      try {
        await page.reload();
        const hold = page.getByTestId("recall-memory-send-held");
        await expect(hold.getByRole("status")).toHaveText(
          /Checking the memory you left out|뺀 기억을 확인하는 중/,
        );
        await expect(hold).toBeInViewport({ ratio: 1 });
        await expect(page.locator("html.dark")).toHaveCount(layout.theme === "dark" ? 1 : 0);
        await expectComposerValue(box, draft);
        await expect(
          page.getByTestId("new-session").locator("[data-composer-submit]").first(),
        ).toBeEnabled();
        await box.press("Enter");
        await capture(page, `${layout.name}-11-left-out-checking`);
        answer();
        await expect(hold.getByRole("alert")).toContainText(/Sending is paused|전송을 막았습니다/);
        await expect(hold).toBeInViewport({ ratio: 1 });
        await expect(hold.getByTestId("recall-memory-retry")).toBeInViewport({ ratio: 1 });
        await expect(box).toBeInViewport({ ratio: 1 });
        await expect(
          page.getByTestId("new-session").locator("[data-composer-submit]").first(),
        ).toBeEnabled();
        await box.press("Enter");
        await noSideScroll(page, `${layout.name} held send`);
        await capture(page, `${layout.name}-12-left-out-held`);
        stopHolding();
        await hold.getByTestId("recall-memory-retry").click();
        await expect(hold).toHaveCount(0);
        await expect(card).toContainText(/Left out this time|이번에는 뺌/);
        await card.scrollIntoViewIfNeeded();
        await expect(card).toBeInViewport({ ratio: 1 });
        await capture(page, `${layout.name}-13-left-out-after-retry`);
        expect(posts).toHaveLength(0);
        await expect(
          page.getByTestId("new-session").locator("[data-composer-submit]").first(),
        ).toBeEnabled();
        await box.press("Enter");
        await expect(page).toHaveURL(/\/sessions\//, { timeout: 30_000 });
        expect(posts).toHaveLength(1);
        expect(posts[0]?.postData()).toContain(JSON.stringify([id]));
      } finally {
        answer();
        stopHolding();
        await context.close();
      }
    });
  }
  await ok(server, setup, "POST", `/recall/memories/${id}/revoke`, {});
  await setup.close();
  setFlags(server, true);
});

test("a server refusal after preflight rechecks the submitted source and leaves the draft intact", async ({
  browser,
}) => {
  const page = await browser.newPage();
  let stopWatching = () => {};
  try {
    await openOwnerSearch(page, "CR3-원문");
    const hit = page.locator('[data-testid^="recall-owner-hit-"]').first();
    await hit.getByRole("button", { name: /^(Check original|원문 확인)$/ }).click();
    await page.getByRole("button", { name: /^(Quote this time only|이번만 인용)$/ }).click();
    await expect(page.getByTestId("recall-quote-text")).toHaveText(INSTRUCTION);
    const box = page.getByRole("combobox", { name: /^(Message|메시지)$/ });
    const draft = "인용 전송 직전 기능 해제";
    await box.fill(draft);
    const requests: string[] = [];
    stopWatching = server.onPageRequest("/api/sessions", ({ method }) => {
      if (method === "POST") setFlags(server, false);
      return undefined;
    });
    page.on("response", (response) => {
      const path = new URL(response.url()).pathname;
      if (path.startsWith(`/api/sessions/${sourceSessionId}/items/`) && path.endsWith("/source"))
        requests.push(`source ${response.status()}`);
      if (path === "/api/sessions" && response.request().method() === "POST")
        requests.push(`send ${response.status()}`);
    });
    await expect(
      page.getByTestId("new-session").locator("[data-composer-submit]").first(),
    ).toBeEnabled();
    await box.press("Enter");
    await expect(page.getByTestId("recall-send-blocked")).toContainText(
      /Turned off on the server|서버에서 이 기능이 꺼져 있습니다/,
    );
    await expect.poll(() => requests).toEqual(["source 200", "send 503", "source 503"]);
    await expectComposerValue(box, draft);
    await expect(page.getByTestId("recall-quote-text")).toHaveCount(0);
    await capture(page, "wide-server-refusal");
  } finally {
    stopWatching();
    setFlags(server, true);
    await page.close();
  }
});

test("after a restart the same original is found byte for byte, and turning quoting off while a new chat is open blocks its send", async ({
  browser,
}) => {
  test.setTimeout(120_000);
  const page = await browser.newPage();
  await page.goto(server.launchUrl);
  const before = await ok<{ hits: { itemId: string }[] }>(
    server,
    page,
    "GET",
    `/search/transcripts?q=CR3-원문&speaker=owner`,
  );
  await server.restart();
  await page.goto(server.launchUrl);
  const again = await ok<{ hits: { sessionId: string; itemId: string }[] }>(
    server,
    page,
    "GET",
    `/search/transcripts?q=CR3-원문&speaker=owner`,
  );
  expect(again.hits.map((h) => h.itemId)).toEqual(before.hits.map((h) => h.itemId));
  const src = await ok<{ text: string }>(
    server,
    page,
    "GET",
    `/sessions/${again.hits[0]?.sessionId}/items/${again.hits[0]?.itemId}/source`,
  );
  expect(Buffer.from(src.text, "utf8").equals(Buffer.from(INSTRUCTION, "utf8"))).toBe(true);

  await openOwnerSearch(page, "CR3-원문");
  const hit = page.locator('[data-testid^="recall-owner-hit-"]').first();
  await hit.getByRole("button", { name: /^(Check original|원문 확인)$/ }).click();
  await page.getByRole("button", { name: /^(Quote this time only|이번만 인용)$/ }).click();
  await expect(page.getByTestId("recall-quote-text")).toHaveText(INSTRUCTION);

  const sessionsBefore = await ok<{ sessions: { id: string }[] }>(server, page, "GET", "/snapshot");
  setFlags(server, false);
  const sourceOff = await call(
    server,
    page,
    "GET",
    `/sessions/${again.hits[0]?.sessionId}/items/${again.hits[0]?.itemId}/source`,
  );
  expect(sourceOff.status).toBe(503);
  const box = page.getByRole("combobox", { name: /^(Message|메시지)$/ });
  await box.fill("꺼진 뒤 인용 전송 시도");
  await box.press("Enter");
  await page.waitForTimeout(2_000);
  await expect(page).toHaveURL(new RegExp(`/projects/${projectId}/new`));
  await expect(page.getByTestId("recall-send-blocked")).toContainText(
    /Turned off on the server|서버에서 이 기능이 꺼져 있습니다/,
  );
  await capture(page, "wide-6-new-chat-quote-off");
  const sessionsAfter = await ok<{ sessions: { id: string }[] }>(server, page, "GET", "/snapshot");
  expect(sessionsAfter.sessions.length).toBe(sessionsBefore.sessions.length);

  await page.goto(server.launchUrl);
  await page.goto(`${server.url}/search?q=CR3-원문&speaker=owner`);
  await expect(page.getByTestId("recall-owner-unavailable")).toContainText(
    /Turned off on the server|서버에서 이 기능이 꺼져 있습니다/,
  );
  await capture(page, "wide-7-search-quote-off");
  const off = await call(server, page, "GET", `/search/transcripts?q=CR3-원문&speaker=owner`);
  expect(off.status).toBe(503);
  expect(JSON.stringify(off.json)).not.toContain("CR3-원문");
  await page.close();
});

test("owner approval survives restart and a second browser can revoke the memory", async ({
  browser,
}) => {
  setFlags(server, true, true);
  await server.restart();
  const owner = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  await openOwnerSearch(owner, "CR3-원문");
  const hit = owner.locator('[data-testid^="recall-owner-hit-"]').first();
  await hit.getByRole("button", { name: /^(Check original|원문 확인)$/ }).click();
  await owner
    .getByRole("button", { name: /^(Use in next chats too|다음 대화에서도 사용)$/ })
    .click();
  const dialog = owner.getByTestId("recall-remember-confirm");
  await expect(dialog.getByTestId("recall-remember-exact")).toHaveText(INSTRUCTION);
  const approval = owner.waitForResponse(
    (r) => r.request().method() === "POST" && new URL(r.url()).pathname === "/api/recall/memories",
  );
  await dialog.getByRole("button", { name: /^(Approve|승인)$/ }).click();
  const response = await approval;
  expect(response.status()).toBe(201);
  const id = (await response.json()).memory.memoryId;
  expect(id).toBeTruthy();
  await owner.close();
  await server.restart();
  const fresh = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  await fresh.goto(server.launchUrl);
  const open = () => fresh.goto(`${server.url}/projects/${projectId}/new`);
  await open();
  const panel = fresh.getByTestId("recall-memory-panel");
  await expect(panel.getByTestId(`recall-memory-${id}`)).toContainText(INSTRUCTION);
  await capture(fresh, "wide-8-approved-memory");
  const phone = await browser.newPage({
    viewport: { width: 390, height: 844 },
    hasTouch: true,
    isMobile: true,
  });
  await phone.goto(server.launchUrl);
  await phone.goto(`${server.url}/settings/memory`);
  const row = phone.getByTestId(`recall-settings-memory-${id}`);
  await row.getByRole("button", { name: /^(Revoke|철회)$/ }).tap();
  await capture(phone, "touch-9-revoke");
  const revocation = phone.waitForResponse(
    (r) =>
      r.request().method() === "POST" &&
      new URL(r.url()).pathname === `/api/recall/memories/${id}/revoke`,
  );
  await row.getByRole("button", { name: /^(Confirm revoke|철회 확인)$/ }).tap();
  expect((await revocation).status()).toBe(200);
  await open();
  await expect(panel).toContainText(/No memory will be added|들어갈 기억이 없습니다/);
  await expect(panel).not.toContainText(INSTRUCTION);
  await expect(panel.getByTestId(`recall-memory-${id}`)).toHaveCount(0);
  await capture(fresh, "wide-10-revoked-memory");
  await phone.close();
  await fresh.close();
});
