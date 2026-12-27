import { chmodSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import { type Browser, expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const LINE = "집 계정 한도 도달 → 회사 계정으로 이어서 실행";
const BLOCKED = "결제가 멈춰 쓸 수 없어요";
const EXCLUDED = "자동 전환에서 제외됨 · 남은 계정으로 이어서 진행돼요";
const SIZES = [
  { width: 1280, height: 900 },
  { width: 320, height: 720 },
];
const ACCOUNTS = [
  { id: "acc-work", label: "집 계정" },
  { id: "acc-spare", label: "회사 계정" },
];

function writeCli(dir: string, name: string, body: string) {
  const path = join(dir, name);
  writeFileSync(path, `#!/bin/sh\n${body}\n`);
  chmodSync(path, 0o755);
}

function fakeClis(base: string, env: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const bin = join(base, "rotate-cli");
  mkdirSync(bin, { recursive: true });
  writeCli(
    bin,
    "claude",
    `if [ "\${1:-}" = "--version" ]; then echo '2.1.0'; exit 0; fi
if [ "\${1:-}" = "auth" ]; then echo '{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty"}'; exit 0; fi
account=$(basename "\${CLAUDE_CONFIG_DIR:-default}")
while IFS= read -r line || [ -n "$line" ]; do
  case "$line" in *'"type":"user"'*) break ;; esac
done
echo "$account" >> '${join(base, "turns.log")}'
if [ "$account" = "acc-work" ]; then
  echo '{"type":"result","is_error":true,"result":"You have hit your limit · resets 2099-01-01T00:00:00Z"}'
  exit 0
fi
echo '{"type":"result","subtype":"success","session_id":"web-rotate","result":"이어서 끝냈어요"}'`,
  );
  writeCli(bin, "codex", "exit 1");
  writeCli(bin, "agy", "exit 1");
  writeCli(bin, "security", "exit 44");
  return {
    ...env,
    PATH: [bin, env.PATH].join(delimiter),
    AFDESK_MULTI_ACCOUNT_LOGIN_AVAILABLE: "1",
  };
}

function seedProbes(server: E2eServer, stopped: readonly string[] = []) {
  const probes = ACCOUNTS.map(({ id }) => [
    id,
    {
      authState: "ready",
      lastCheckedAt: "2026-12-28T00:00:00Z",
      verificationState: "verified",
      isolationStatus: "isolated_verified",
      authGeneration: 1,
      ...(stopped.includes(id) ? { failureClass: "billing_inactive" } : {}),
    },
  ]);
  writeFileSync(
    join(server.home, "provider-account-probes.json"),
    JSON.stringify(Object.fromEntries(probes)),
    { mode: 0o600 },
  );
}

function ownerApi(server: E2eServer) {
  return async (method: string, path: string, body?: object) => {
    const res = await fetch(`${server.url}/api${path}`, {
      method,
      headers: { authorization: `Bearer ${server.token}`, "content-type": "application/json" },
      ...(body ? { body: JSON.stringify(body) } : {}),
    });
    const text = await res.text();
    expect(res.ok, `${method} ${path}: ${res.status} ${text}`).toBe(true);
    return JSON.parse(text);
  };
}

async function capture(page: Page, testId: string, name: string) {
  for (const size of SIZES) {
    await page.setViewportSize(size);
    for (const colorScheme of ["light", "dark"] as const) {
      await page.emulateMedia({ colorScheme });
      const target = page.getByTestId(testId);
      await target.scrollIntoViewIfNeeded();
      const overflow = await target.evaluate((node) => {
        const box = node.getBoundingClientRect();
        const root = document.documentElement;
        return {
          page: root.scrollWidth - root.clientWidth,
          target: node.scrollWidth - node.clientWidth,
          inside: box.left >= 0 && box.right <= window.innerWidth,
        };
      });
      expect([name, size.width, colorScheme, overflow]).toEqual([
        name,
        size.width,
        colorScheme,
        { page: 0, target: 0, inside: true },
      ]);
      await page.screenshot({
        path: test.info().outputPath(`${name}-${size.width}-${colorScheme}.png`),
      });
    }
  }
  await page.setViewportSize({ width: 1280, height: 900 });
}

async function openPhone(browser: Browser, server: E2eServer, scope: string) {
  const { code, environmentId } = await ownerApi(server)("POST", "/network/mobile-pair", {
    scope,
    allowLoopback: true,
  });
  const exchange = await fetch(`${server.url}/api/auth/pair/exchange`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ code, deviceName: scope, scope, env: environmentId }),
  });
  expect(exchange.status).toBe(200);
  const { sessionToken, boundHost } = await exchange.json();
  const headers = { authorization: `Bearer ${sessionToken}` };
  const context = await browser.newContext({
    extraHTTPHeaders: headers,
    viewport: { width: 320, height: 720 },
  });
  const page = await context.newPage();
  const changes: string[] = [];
  page.on("request", (request) => {
    if (request.method() === "PATCH") changes.push(request.url());
  });
  await page.goto(`http://${boundHost}/settings/providers`);
  return { context, page, changes, headers, url: `http://${boundHost}` };
}

test("the owner turns on switching, phones only read it, and the open conversation shows the switch", async ({
  page,
  browser,
}) => {
  test.setTimeout(120_000);
  let turnsLog = "";
  const server = await startE2eServer({
    builtin: true,
    env: (base, env) => {
      turnsLog = join(base, "turns.log");
      return fakeClis(base, env);
    },
  });
  try {
    const api = ownerApi(server);
    const saved = async () =>
      (await api("GET", "/settings")).providers.accountFailover?.claude ?? null;
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko", theme: "system" } });
    for (const { id, label } of ACCOUNTS) {
      mkdirSync(join(server.home, "profiles", id), { recursive: true });
      await api("POST", "/provider-accounts", {
        id,
        providerKind: "claude",
        label,
        displayAlias: label,
        authMode: "subscription_cli",
        profileIsolation: "isolated_dir",
        profileDir: `profiles/${id}`,
      });
    }
    seedProbes(server);

    await page.goto(server.launchUrl);
    await page.waitForURL((url) => !url.searchParams.has("token"));
    await page.goto(`${server.url}/settings/providers`);
    const toggle = page.getByTestId("owner-auto-rotate-toggle-claude");
    await expect(toggle).toBeEnabled();
    await expect(toggle).not.toBeChecked();
    await toggle.click();
    await expect(toggle).toBeChecked();
    const early = page.getByTestId("proactive-switch-claude");
    await early.getByRole("button", { name: "잔여 15%" }).click();
    await expect(early.getByRole("button", { name: "잔여 15%" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect(await saved()).toMatchObject({ ownerAutoRotate: true, proactiveSwitchRemainingPct: 15 });
    await page.reload();
    await expect(toggle).toBeChecked();
    await expect(early.getByRole("button", { name: "잔여 15%" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await capture(page, "owner-auto-rotate-claude", "owner-on");

    for (const [scope, refusal] of [
      ["mobile:standard", "owner_required"],
      ["mobile:readonly", "forbidden"],
    ] as const) {
      const phone = await openPhone(browser, server, scope);
      const card = phone.page.getByTestId("owner-auto-rotate-claude");
      await expect(card).toContainText("나머지는 컴퓨터에서 바꿀 수 있어요.");
      await expect(card).toContainText("휴대폰에서 시작한 일은 자동으로 전환하지 않아요.");
      const locked = phone.page.getByTestId("owner-auto-rotate-toggle-claude");
      await expect(locked).toBeChecked();
      await expect(locked).toBeDisabled();
      await expect(card.getByRole("button", { name: "잔여 15%" })).toBeDisabled();
      if (scope === "mobile:standard") {
        await capture(phone.page, "owner-auto-rotate-claude", "phone-locked");
      }
      expect(phone.changes).toEqual([]);
      const refused = await fetch(`${phone.url}/api/settings`, {
        method: "PATCH",
        headers: { ...phone.headers, "content-type": "application/json" },
        body: JSON.stringify({
          providers: { accountFailover: { claude: { ownerAutoRotate: false } } },
        }),
      });
      expect([refused.status, (await refused.json()).error.code]).toEqual([403, refusal]);
      const read = await fetch(`${phone.url}/api/settings`, { headers: phone.headers });
      expect((await read.json()).providers.accountFailover.claude).toEqual(await saved());
      await phone.context.close();
    }
    expect(await saved()).toMatchObject({ ownerAutoRotate: true, proactiveSwitchRemainingPct: 15 });

    const { project } = await api("POST", "/projects", {
      name: "rotate",
      source: { type: "local", path: server.repo },
    });
    const start = () =>
      api("POST", "/sessions", {
        projectId: project.id,
        role: "agent",
        provider: "claude",
        accountId: "acc-work",
        purpose: "rotate",
      });
    const { sessionId } = await start();
    await page.goto(`${server.url}/sessions/${sessionId}`);
    await expect(page.getByRole("combobox", { name: "메시지" })).toBeVisible();
    await api("POST", `/sessions/${sessionId}/messages`, { text: "끝까지 해 줘" });
    const line = page.getByTestId("failover-timeline-line");
    await expect(line).toHaveText(LINE, { timeout: 30_000 });
    await expect(page.getByText("이어서 끝냈어요")).toBeVisible({ timeout: 30_000 });
    await expect(line).toHaveText(LINE);
    await expect(page.locator("[data-sonner-toast]")).toHaveCount(0);
    expect(readFileSync(turnsLog, "utf8").trim().split("\n")).toEqual(["acc-work", "acc-spare"]);
    const lineIsLast = await line.evaluate((node) => {
      const messages = [...document.querySelectorAll('[data-testid="transcript-scroll"] *')].filter(
        (other) => ["끝까지 해 줘", "이어서 끝냈어요"].includes(other.textContent?.trim() ?? ""),
      );
      return (
        messages.length > 0 &&
        messages.every(
          (message) =>
            message.compareDocumentPosition(node) & Node.DOCUMENT_POSITION_FOLLOWING &&
            message.getBoundingClientRect().bottom <= node.getBoundingClientRect().top,
        )
      );
    });
    expect(lineIsLast).toBe(true);
    await capture(page, "failover-timeline-line", "timeline");

    seedProbes(server, ["acc-work"]);
    await page.goto(`${server.url}/settings/providers`);
    const row = page.getByTestId("provider-account-row-acc-work");
    const danger = page.getByTestId("no-usable-account-claude");
    await expect(row).toContainText("결제 중단");
    await expect(row).toContainText(EXCLUDED);
    await expect(danger).toHaveCount(0);
    await capture(page, "provider-account-row-acc-work", "billing-excluded");
    await toggle.click();
    await expect(toggle).not.toBeChecked();
    await expect(row).toContainText(BLOCKED);
    expect(await saved()).toMatchObject({ ownerAutoRotate: false });
    await toggle.click();
    await expect(toggle).toBeChecked();
    seedProbes(
      server,
      ACCOUNTS.map(({ id }) => id),
    );
    await page.reload();
    await expect(danger).toBeVisible();
    await expect(row).toContainText(BLOCKED);
    await capture(page, "no-usable-account-claude", "billing-danger");
  } finally {
    await server.stop();
  }
});
