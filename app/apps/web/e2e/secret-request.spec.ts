import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { type Browser, expect, type Page, test } from "@playwright/test";
import { withClaudeDiscovery } from "./support/claude-discovery";
import { proxyPageTraffic } from "./support/proxied-server";
import {
  api,
  measureMatrix,
  openProject,
  startWorkAssistServer,
  stopWorkAssistServer,
  WIDE,
  type WorkAssistServer,
} from "./support/work-assist";

const VALUES = ["owner-plain-7741", "phone-plain-8852"] as const;
const TITLE = "스토어 배포 키를 넣어 주세요";
const FIELDS = [
  { name: "key", label: "스토어 API 키", placeholder: "발급받은 키" },
  { name: "mail", label: "결과를 받을 이메일", secret: false, optional: true },
];

type SecretRow = { requestId: string; status: string };

let server: WorkAssistServer;
let calls: string;

test.beforeAll(async () => {
  test.setTimeout(120_000);
  server = await startWorkAssistServer({}, (base, env) => {
    calls = join(base, "secret-calls");
    mkdirSync(calls);
    const path = join(base, "af-bin", "secret-asker");
    writeFileSync(
      path,
      `#!${process.execPath}
(async () => {
  const { readFileSync, writeFileSync } = await import("node:fs");
  const out = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
  const args = process.argv.slice(2);
  const servers = args.flatMap((arg, at) =>
    arg === "--mcp-config" ? [JSON.parse(readFileSync(args[at + 1], "utf8")).mcpServers] : []);
  const secret = servers.map((entry) => entry.afdesk_secret).find(Boolean);
  if (secret) {
    const input = ${JSON.stringify({
      label: TITLE,
      reason: "5% 배포를 실행하려면 스토어 계정의 API 키가 필요해요.",
      url: "https://store.example.com/settings/api-keys",
      fields: FIELDS,
      timeoutMs: 300_000,
    })};
    out({ type: "assistant", message: { id: "m1", role: "assistant", content: [
      { type: "tool_use", id: "ask-1", name: "mcp__afdesk_secret__request_secret", input }] } });
    const response = await fetch(secret.url, {
      method: "POST",
      headers: { ...secret.headers, "Content-Type": "application/json" },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/call",
        params: { name: "request_secret", arguments: input } }),
    });
    writeFileSync(${JSON.stringify(calls)} + "/" + process.pid + ".json", await response.text());
    out({ type: "user", message: { role: "user", content: [
      { type: "tool_result", tool_use_id: "ask-1", content: "ok" }] } });
  }
  out({ type: "result", subtype: "success", session_id: "secret-" + process.pid, result: "SECRET_TURN_DONE" });
})().catch((error) => { console.error(error); process.exitCode = 1; });
`,
      { mode: 0o755 },
    );
    return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: path };
  });
});

test.afterAll(async () => {
  await stopWorkAssistServer(server);
});

async function askForSecret(page: Page, projectId: string) {
  const { sessionId } = await api(page, server, "POST", "/sessions", {
    projectId,
    provider: "claude",
    input: { text: "5%에게 먼저 배포해 줘." },
  });
  const path = `/sessions/${sessionId}/secret-requests`;
  let row: SecretRow | undefined;
  await expect
    .poll(async () => {
      row = (await api(page, server, "GET", path)).secretRequests[0];
      return row?.status;
    })
    .toBe("pending");
  return { sessionId: sessionId as string, path, answer: `${path}/${row?.requestId}/answer` };
}

async function openPhone(browser: Browser, page: Page, scope: string) {
  const pair = await api(page, server, "POST", "/network/mobile-pair", {
    scope,
    allowLoopback: true,
  });
  const exchanged = await page.request.post(`${server.url}/api/auth/pair/exchange`, {
    data: { code: pair.code, deviceName: scope, scope, env: pair.environmentId },
  });
  const { sessionToken } = await exchanged.json();
  const context = await browser.newContext({
    viewport: { width: 320, height: 740 },
    extraHTTPHeaders: { authorization: `Bearer ${sessionToken}` },
  });
  const phone = await context.newPage();
  const origin = `http://127.0.0.1:${new URL(server.url).port}`;
  const { proxy } = await proxyPageTraffic(origin);
  const call = async (method: string, path: string, data?: object) => {
    const response = await fetch(`${origin}/api${path}`, {
      method,
      headers: { authorization: `Bearer ${sessionToken}`, "content-type": "application/json" },
      body: data && JSON.stringify(data),
    });
    return { status: response.status, body: await response.json() };
  };
  const close = async () => {
    await context.close();
    await proxy.close();
  };
  return { phone, url: proxy.url, call, close };
}

function secretFrames(page: Page) {
  const frames: { status: string; keys: string[] }[] = [];
  let raw = "";
  page.on("websocket", (socket) =>
    socket.on("framereceived", ({ payload }) => {
      const text = payload.toString();
      raw += text;
      if (!text.includes("session.secret_request.updated")) return;
      for (const event of JSON.parse(text).events ?? []) {
        if (event.type !== "session.secret_request.updated") continue;
        frames.push({ status: event.payload.status, keys: Object.keys(event.payload).sort() });
      }
    }),
  );
  return { frames, raw: () => raw };
}

async function expectNoPlaintext(page: Page) {
  const html = await page.content();
  for (const value of VALUES) expect(html).not.toContain(value);
}

const saved = (text: string) => ({ type: "save", values: { key: text } });

test("an AI's secret request is answered by the owner, and by a phone only once allowed", async ({
  page,
  browser,
}, testInfo) => {
  test.setTimeout(240_000);
  const evidenceDir = process.env.AF_EVIDENCE_DIR?.trim() || testInfo.outputDir;
  mkdirSync(evidenceDir, { recursive: true });
  const socket = secretFrames(page);
  const projectId = await openProject(page, server);
  const card = page.getByTestId("secret-request-card");
  const result = page.getByTestId("secret-request-result");

  const first = await askForSecret(page, projectId);
  await measureMatrix(
    page,
    server,
    "secret-pending",
    async () => {
      await page.goto(`${server.url}/sessions/${first.sessionId}`);
      await expect(card.getByRole("heading", { name: TITLE })).toBeVisible();
      return card;
    },
    evidenceDir,
  );
  await page.setViewportSize(WIDE);
  const key = card.getByLabel("스토어 API 키", { exact: true });
  await expect(key).toHaveAttribute("type", "password");
  await expect(card.getByRole("button", { name: "보안 저장" })).toBeDisabled();
  await key.fill(VALUES[0]);
  const response = page.waitForResponse((res) => res.url().endsWith("/answer"));
  await card.getByRole("button", { name: "보안 저장" }).click();
  const answered = await response;
  await expectNoPlaintext(page);
  expect(answered.status()).toBe(200);
  expect(answered.request().postDataJSON()).toEqual({ answer: saved(VALUES[0]) });
  expect(await answered.json()).toEqual({ status: "saved", answeredAt: expect.any(String) });
  await expect(result).toHaveText("보안 저장됨 · 원문 비공개");
  await expect
    .poll(() => socket.frames.at(-1))
    .toEqual({ status: "saved", keys: ["requestId", "sessionId", "status", "updatedAt"] });
  await measureMatrix(
    page,
    server,
    "secret-saved",
    async () => {
      await page.goto(`${server.url}/sessions/${first.sessionId}`);
      await expect(result).toBeVisible();
      return result;
    },
    evidenceDir,
  );
  const again = await page.request.post(`${server.url}/api${first.answer}`, {
    headers: { authorization: `Bearer ${server.token}` },
    data: { answer: saved("other") },
  });
  expect([again.status(), (await again.json()).error.code]).toEqual([409, "already_answered"]);

  await page.setViewportSize(WIDE);
  const second = await askForSecret(page, projectId);
  const standard = await openPhone(browser, page, "mobile:standard");
  const readonly = await openPhone(browser, page, "mobile:readonly");
  const refusals = async (device: typeof standard) => {
    const replies = [
      await device.call("GET", second.path),
      await device.call("POST", second.answer, { answer: saved("blocked") }),
    ];
    return replies.map(({ status, body }) => [status, body.error.code]);
  };
  expect(await refusals(standard)).toEqual(Array(2).fill([403, "owner_required"]));
  expect(await refusals(readonly)).toEqual(Array(2).fill([403, "forbidden"]));

  const { phone } = standard;
  const phoneSession = `${standard.url}/sessions/${second.sessionId}`;
  await phone.goto(phoneSession);
  const locked = phone.getByTestId("secret-request-locked");
  await expect(locked).toContainText("소유자만 넣을 수 있어요");
  await readonly.phone.goto(`${readonly.url}/sessions/${second.sessionId}`);
  await expect(readonly.phone.getByTestId("secret-request-locked")).toContainText(
    "보기만 할 수 있어요",
  );
  await phone.screenshot({ path: join(evidenceDir, "secret-locked-owner-320.png") });
  await readonly.phone.screenshot({ path: join(evidenceDir, "secret-locked-readonly-320.png") });

  await phone.goto(`${standard.url}/settings/network`);
  await expect(phone.getByTestId("mobile-secret-requests-toggle")).toBeDisabled();
  await phone.goto(phoneSession);
  await expect(locked).toBeVisible();

  const toggle = page.getByTestId("mobile-secret-requests-toggle");
  await measureMatrix(
    page,
    server,
    "secret-setting",
    async () => {
      await page.goto(`${server.url}/settings/network`);
      await expect(toggle).toBeEnabled();
      await expect(toggle).not.toBeChecked();
      return toggle.locator("xpath=ancestor::*[.//text()[contains(., '모바일에서')]][1]");
    },
    evidenceDir,
  );
  await toggle.click();
  await expect(toggle).toBeChecked();
  await expect
    .poll(async () => (await api(page, server, "GET", "/settings")).mobile.allowSecretRequests)
    .toBe(true);

  const phoneCard = phone.getByTestId("secret-request-card");
  await expect(phoneCard).toBeVisible();
  await phoneCard.getByLabel("스토어 API 키", { exact: true }).fill(VALUES[1]);
  await page.goto(`${server.url}/sessions/${second.sessionId}`);
  await expect(card).toBeVisible();
  const fromPhone = phone.waitForResponse((res) => res.url().endsWith("/answer"));
  await phoneCard.getByRole("button", { name: "보안 저장" }).click();
  const phoneAnswer = await fromPhone;
  await expectNoPlaintext(phone);
  expect(phoneAnswer.status()).toBe(200);
  await expect(phone.getByTestId("secret-request-result")).toHaveAttribute("data-status", "saved");
  await expect(result).toHaveAttribute("data-status", "saved");
  expect(await refusals(readonly)).toEqual(Array(2).fill([403, "forbidden"]));

  const third = await askForSecret(page, projectId);
  await page.goto(`${server.url}/sessions/${third.sessionId}`);
  await card.getByRole("button", { name: "거절" }).click();
  await expect(result).toHaveText("거절됨");

  await expect.poll(() => readdirSync(calls).length).toBe(3);
  const results = readdirSync(calls).map((name) => readFileSync(join(calls, name), "utf8"));
  const lists = await Promise.all(
    [first, second, third].map(({ path }) => api(page, server, "GET", path)),
  );
  const vault = join(server.home, "secret-requests.enc.json");
  expect(existsSync(vault)).toBe(true);
  const everything = [
    ...results,
    JSON.stringify(lists),
    socket.raw(),
    readFileSync(vault, "utf8"),
    await page.content(),
    await page.evaluate(() => JSON.stringify([{ ...localStorage }, { ...sessionStorage }])),
    await phone.evaluate(() => JSON.stringify([{ ...localStorage }, { ...sessionStorage }])),
  ].join("\n");
  for (const value of VALUES) expect(everything).not.toContain(value);
  expect(results.filter((text) => /secret-ref:[0-9a-f]{32}/.test(text))).toHaveLength(2);
  await Promise.all([standard.close(), readonly.close()]);
});
