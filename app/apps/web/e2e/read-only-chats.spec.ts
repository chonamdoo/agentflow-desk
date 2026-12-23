import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const SCRIPTED_CLI = `#!/bin/sh
case "$1" in
  --version) echo '2.1.353 (Claude Code)'; exit 0 ;;
  auth) echo '{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","apiKeySource":"none","subscriptionType":"max","email":"owner@example.invalid","orgId":"org-e2e"}'; exit 0 ;;
esac
case " $* " in
  *" -p "*)
    while IFS= read -r line; do :; done
    echo '{"type":"assistant","message":{"id":"m1","role":"assistant","content":[{"type":"text","text":"확인했어요."}]}}'
    echo '{"type":"result","subtype":"success","is_error":false,"result":"확인했어요."}' ;;
esac
`;

test("side and review chats cannot pick a higher permission, other chats can", async ({
  page,
}, info) => {
  test.setTimeout(90_000);
  page.setDefaultTimeout(15_000);
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => {
      const bin = join(base, "scripted-cli");
      mkdirSync(bin);
      writeFileSync(join(bin, "claude"), SCRIPTED_CLI, { mode: 0o755 });
      return { ...env, AFDESK_ISOLATED_BIN_DIR: bin };
    },
  });
  try {
    const api = async (method: string, path: string, data?: unknown) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(res.ok(), `${method} ${path}: ${await res.text()}`).toBe(true);
      return res.json();
    };
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const { session } = await api("POST", "/sessions", {
      projectId: project.id,
      role: "agent",
      provider: "claude",
      purpose: "권한 확인",
      workKey: "task:permission",
      input: { text: "살펴봐 줘" },
    });
    await expect
      .poll(async () => (await api("GET", `/sessions/${session.id}`)).session.status)
      .toBe("idle");
    const side = await api("POST", `/sessions/${session.id}/side-chat`, {});

    await page.goto(server.launchUrl);
    const menu = page.getByTestId("permissions-menu");
    const item = (name: string) => menu.getByRole("menuitem", { name: new RegExp(`^${name}`) });
    const open = async (id: string) => {
      await page.goto(`${server.url}/sessions/${id}`);
      if ((page.viewportSize()?.width ?? 0) < 768) {
        await page.getByRole("button", { name: "입력 도구" }).click();
        await page.getByRole("menuitemcheckbox", { name: "더보기" }).click();
      }
      await page.getByRole("button", { name: "권한", exact: true }).click();
      await expect(menu).toBeVisible();
    };

    for (const [width, height, theme] of [
      [1440, 900, "light"],
      [390, 844, "dark"],
    ] as const) {
      await api("PATCH", "/settings", { appearance: { theme } });
      await page.setViewportSize({ width, height });
      await open(side.sessionId);
      await expect(menu).toContainText("읽기 전용 대화라 권한을 올릴 수 없어요.");
      for (const level of ["승인 후 실행", "자동", "전체 허용"]) {
        await expect(item(level)).toHaveAttribute("aria-disabled", "true");
      }
      await page.screenshot({ path: info.outputPath(`read-only-${width}-${theme}.png`) });
      await page.keyboard.press("Escape");
    }

    await page.setViewportSize({ width: 1440, height: 900 });
    await open(session.id);
    await expect(menu).not.toContainText("읽기 전용 대화라");
    await item("전체 허용").click();
    await expect
      .poll(async () => (await api("GET", `/sessions/${session.id}`)).session.autonomy)
      .toBe("full");
  } finally {
    await server.stop();
  }
});
