import { writeFileSync } from "node:fs";
import { expect, test } from "@playwright/test";
import { withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

test("a provider's models are loaded again from settings, and a failure is told", async ({
  page,
}, info) => {
  let base = "";
  let environment: NodeJS.ProcessEnv = {};
  const server = await startE2eServer({
    env: (dir, env) => {
      base = dir;
      environment = env;
      return withClaudeDiscovery(dir, env, "Fable 5.2");
    },
  });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: { appearance: { language: "ko" } },
    });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/settings/providers`);
    const refresh = page.getByRole("button", { name: /^Claude.* 모델 다시 불러오기$/ });
    const listed = page.getByTestId("model-visibility-claude");
    await refresh.click();
    await expect(page.getByText(/모델 목록을 다시 불러왔어요\.$/)).toBeVisible();
    await expect(listed.getByText("Fable 5.2", { exact: true })).toBeVisible();

    withClaudeDiscovery(base, environment, "Fable 5.2 새 이름");
    await refresh.click();
    await expect(listed.getByText("Fable 5.2 새 이름", { exact: true })).toBeVisible();
    await refresh.scrollIntoViewIfNeeded();
    await page.screenshot({ path: info.outputPath("models.png") });

    writeFileSync(
      withClaudeDiscovery(base, environment).AFDESK_TEST_DISCOVERY_BIN_CLAUDE as string,
      "#!/bin/sh\nexit 3\n",
      { mode: 0o755 },
    );
    await refresh.click();
    await expect(page.getByText(/모델 목록을 다시 불러오지 못했어요$/)).toBeVisible();
    await expect(
      page.getByText("불러온 모델이 없어요. 다시 불러오기를 눌러 보세요."),
    ).toBeVisible();
    await page.setViewportSize({ width: 390, height: 844 });
    await refresh.scrollIntoViewIfNeeded();
    await page.screenshot({ path: info.outputPath("models-narrow.png") });
  } finally {
    await server.stop();
  }
});
