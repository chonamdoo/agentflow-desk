import { chmodSync, existsSync, mkdirSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { delimiter, join } from "node:path";
import { expect, type Page, type Route, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const OAUTH_STATE = "e2e-remote-state-1";
const DEVICE_CODE = "QWER-67890";
const WIDTHS = [320, 430, 768, 1440];

function writeCli(dir: string, name: string, body: string) {
  const path = join(dir, name);
  writeFileSync(path, `#!/bin/sh\n${body}\n`);
  chmodSync(path, 0o755);
}

async function expectDialogFits(page: Page, state: string) {
  const evidenceDir = process.env.AF_EVIDENCE_DIR;
  for (const width of WIDTHS) {
    await page.setViewportSize({ width, height: 900 });
    const measured = await page.getByTestId("login-command-dialog").evaluate(async (dialog) => {
      await Promise.all(dialog.getAnimations().map((animation) => animation.finished));
      const box = dialog.getBoundingClientRect();
      const buttons = [
        ...dialog.querySelectorAll<HTMLElement>('[data-testid="login-session-actions"] button'),
      ];
      const rects = buttons.map((button) => button.getBoundingClientRect());
      const gaps = rects.flatMap((a, i) =>
        rects
          .slice(i + 1)
          .map((b) =>
            Math.max(b.left - a.right, a.left - b.right, b.top - a.bottom, a.top - b.bottom),
          ),
      );
      return {
        pageOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
        dialogOverflow: dialog.scrollWidth - dialog.clientWidth,
        inside: box.left >= 0 && box.right <= window.innerWidth,
        minGap: Math.min(...gaps, 99),
        minSide: Math.min(...rects.flatMap((r) => [r.left - box.left, box.right - r.right])),
        clipped: buttons.filter((button) => button.scrollWidth > button.clientWidth).length,
        count: buttons.length,
        primary: buttons.filter((button) => button.dataset.variant === "default").length,
      };
    });
    expect(measured, `${state} ${width}`).toMatchObject({
      pageOverflow: 0,
      dialogOverflow: 0,
      inside: true,
      clipped: 0,
    });
    expect(measured.minGap, `${state} ${width} gap`).toBeGreaterThanOrEqual(8);
    expect(measured.minSide, `${state} ${width} side`).toBeGreaterThanOrEqual(8);
    expect(measured.count).toBeLessThanOrEqual(3);
    expect(measured.primary).toBeLessThanOrEqual(1);
    if (evidenceDir) {
      mkdirSync(evidenceDir, { recursive: true });
      await page.screenshot({ path: join(evidenceDir, `remote-login-${state}-${width}.png`) });
      console.log(`${state} ${width} ${JSON.stringify(measured)}`);
    }
  }
}

test("remote owner signs in from the browser with a device code and a pasted address", async ({
  page,
  context,
}) => {
  const callbacks: string[] = [];
  let loginDone = "";
  const listener = createServer((request, response) => {
    const url = request.url ?? "";
    callbacks.push(url);
    if (url.startsWith("/success")) {
      writeFileSync(loginDone, "");
      response.end("ok");
      return;
    }
    const { port } = listener.address() as AddressInfo;
    response.writeHead(302, { location: `http://localhost:${port}/success` }).end();
  });
  await new Promise<void>((ready) => listener.listen(0, "127.0.0.1", ready));
  const { port } = listener.address() as AddressInfo;
  let server: Awaited<ReturnType<typeof startE2eServer>> | undefined;
  const redirect = encodeURIComponent(`http://127.0.0.1:${port}/auth/callback`);
  const authorizeUrl = `https://claude.ai/oauth/authorize?client_id=e2e&state=${OAUTH_STATE}&redirect_uri=${redirect}`;
  const callbackUrl = `http://127.0.0.1:${port}/auth/callback?code=e2e-code&state=${OAUTH_STATE}`;

  const opened: string[] = [];
  const recordOpened = (route: Route) => {
    opened.push(route.request().url());
    return route.abort();
  };
  try {
    server = await startE2eServer({
      builtin: true,
      env: (base, env) => {
        const bin = join(base, "login-cli");
        mkdirSync(bin, { recursive: true });
        loginDone = join(base, "login-done");
        writeCli(
          bin,
          "codex",
          `case "$*" in
  *--device-auth*)
    echo 'Open https://auth.openai.com/codex/device'
    echo 'Enter this one-time code'
    echo '   ${DEVICE_CODE}'
    sleep 30 ;;
esac`,
        );
        writeCli(
          bin,
          "claude",
          `case "$*" in
  *"auth login"*)
    echo '${authorizeUrl}'
    while [ ! -f '${loginDone}' ]; do sleep 0.1; done
    touch "$CLAUDE_CONFIG_DIR/e2e-signed-in" ;;
  *"auth status"*)
    if [ -f "$CLAUDE_CONFIG_DIR/e2e-signed-in" ]; then
      echo '{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","apiKeySource":"none","email":"e2e@example.com","orgId":"org-e2e"}'
    else
      echo '{"loggedIn":false,"authMethod":"none"}'
      exit 1
    fi ;;
  *--version*) echo '2.1.0 (Claude Code)' ;;
esac`,
        );
        return {
          ...env,
          PATH: [bin, env.PATH].join(delimiter),
          AFDESK_HOST_KIND: "cloud_vm",
          AFDESK_MULTI_ACCOUNT_LOGIN_AVAILABLE: "1",
        };
      },
    });
    await context.route("https://claude.ai/**", recordOpened);
    await context.route("https://auth.openai.com/**", recordOpened);
    const { url: serverUrl, token } = server;
    const headers = { authorization: `Bearer ${token}` };
    const post = async (path: string, data: object, method = "POST") => {
      const res = await page.request.fetch(`${serverUrl}/api${path}`, { method, headers, data });
      expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
      return res.json();
    };
    await post("/setup/complete", {});
    await post("/settings", { appearance: { language: "ko", theme: "light" } }, "PATCH");
    const addAccount = async (providerKind: string) => {
      const created = (await post("/provider-accounts", {
        providerKind,
        displayAlias: "구독",
        label: "구독",
        authMode: "subscription_cli",
        profileIsolation: "isolated_dir",
      })) as { account: { id: string } };
      return created.account.id;
    };
    const deviceAccount = await addAccount("codex");
    const browserAccount = await addAccount("claude");

    await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: serverUrl });
    await page.goto(server.launchUrl);
    await page.waitForURL((url) => !url.searchParams.has("token"));
    await page.goto(`${serverUrl}/settings/providers`);

    const dialog = page.getByTestId("login-command-dialog");
    await page.getByTestId(`provider-account-login-btn-${deviceAccount}`).click();
    await expect(page.getByTestId("login-terms-notice")).toBeVisible();
    await expectDialogFits(page, "terms");
    await dialog.getByRole("button", { name: "확인하고 로그인" }).click();

    await expect(page.getByTestId("login-session-device-code")).toHaveText(DEVICE_CODE);
    await expect(page.getByTestId("login-session-remaining")).toContainText("남음");
    await expect(page.getByTestId("login-session-device-link")).toHaveAttribute(
      "href",
      "https://auth.openai.com/codex/device",
    );
    await expectDialogFits(page, "device-code");
    await dialog.getByRole("button", { name: "코드 복사하고 열기" }).click();
    await expect.poll(() => opened).toEqual(["https://auth.openai.com/codex/device"]);
    await page.bringToFront();
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(DEVICE_CODE);
    await dialog.getByRole("button", { name: "취소" }).click();
    await expect(dialog).toBeHidden();
    await expect(page.getByText("로그인을 취소했어요")).toBeVisible();
    await page.getByTestId(`provider-account-login-btn-${deviceAccount}`).click();
    await expect(dialog).toContainText("로그인됐는지 확인하지 못했어요");
    await expectDialogFits(page, "recheck");
    await dialog.getByRole("button", { name: "닫기" }).first().click();

    await page.getByTestId(`provider-account-login-btn-${browserAccount}`).click();
    await expect(dialog.getByRole("button", { name: "브라우저에서 로그인" })).toBeVisible();
    await expect(dialog.getByRole("button", { name: "주소 보내기" })).toHaveCount(0);
    await expectDialogFits(page, "authorize-closed");
    await dialog.getByRole("button", { name: "브라우저에서 로그인" }).click();
    await expect.poll(() => opened.at(-1)).toBe(authorizeUrl);
    await page.bringToFront();
    await expect(dialog.getByRole("button", { name: "브라우저 다시 열기" })).toBeVisible();

    const input = page.getByTestId("login-session-callback-input");
    await input.fill(callbackUrl.replace(OAUTH_STATE, "other-state"));
    await dialog.getByRole("button", { name: "주소 보내기" }).click();
    await expect(page.getByTestId("login-session-relay-message")).toContainText(
      "이 로그인의 주소가 아니에요",
    );
    await expect(input).toHaveValue("");
    expect(callbacks).toEqual([]);
    await expectDialogFits(page, "authorize-open");

    await input.fill(callbackUrl);
    await dialog.getByRole("button", { name: "주소 보내기" }).click();
    await expect(dialog).toContainText("연결됐어요");
    expect(callbacks[0]).toBe(new URL(callbackUrl).pathname + new URL(callbackUrl).search);
    expect(existsSync(loginDone)).toBe(true);
    await expectDialogFits(page, "connected");
    const stored = await page.evaluate(() =>
      JSON.stringify({ ...localStorage, ...sessionStorage }),
    );
    expect(stored).not.toContain("e2e-code");
    expect(stored).not.toContain(DEVICE_CODE);
    expect(page.url()).not.toContain("e2e-code");
    await dialog.getByRole("button", { name: "닫기" }).first().click();
    await expect(page.getByTestId(`provider-account-row-${browserAccount}`)).toContainText(
      "연결됨",
    );
  } finally {
    await server?.stop();
    listener.closeAllConnections();
    await new Promise((done) => listener.close(done));
  }
});
