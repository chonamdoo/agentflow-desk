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
    echo '{"type":"assistant","message":{"id":"m1","role":"assistant","content":[{"type":"text","text":"정원에서 신청한 사람 수를 빼요."}]}}'
    echo '{"type":"result","subtype":"success","is_error":false,"result":"정원에서 신청한 사람 수를 빼요."}' ;;
esac
`;

test("a message the server answers from another chat opens that chat and marks the old one", async ({
  page,
}) => {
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
    const start = async (purpose: string, workKey: string) =>
      (
        await api("POST", "/sessions", {
          projectId: project.id,
          role: "agent",
          provider: "claude",
          purpose,
          workKey,
        })
      ).session.id as string;
    const before = await start("남은 자리", "task:before");
    const after = await start("이어진 자리", "task:after");
    await page.route(`**/api/sessions/${before}/messages`, async (route) => {
      if (route.request().method() !== "POST") return route.fallback();
      const response = await route.fetch({
        url: route.request().url().replace(before, after),
      });
      return route.fulfill({ response });
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/sessions/${before}`);
    const main = page.getByRole("main");
    const box = main.getByRole("combobox", { name: "메시지" });
    await box.fill("남은 자리는 어떻게 계산해?");
    await main.getByRole("button", { name: "전송", exact: true }).click();

    await expect(page).toHaveURL(`${server.url}/sessions/${after}`);
    await expect(main.getByText("남은 자리는 어떻게 계산해?").first()).toBeVisible();
    await expect(main.getByText("정원에서 신청한 사람 수를 빼요.", { exact: true })).toBeVisible();
    await expect(page.getByText("새 대화에서 이어졌어요")).toHaveCount(0);

    await page.goBack();
    await expect(page).toHaveURL(`${server.url}/sessions/${before}`);
    await expect(page.getByText("새 대화에서 이어졌어요")).toBeVisible();
    await box.fill("여기서 쓰던 글");
    await page.getByRole("button", { name: "새 대화 열기" }).click();
    await expect(page).toHaveURL(`${server.url}/sessions/${after}`);
    await expect(box).toHaveValue("");
    await page.goBack();
    await expect(box).toHaveValue("여기서 쓰던 글");
  } finally {
    await server.stop();
  }
});
