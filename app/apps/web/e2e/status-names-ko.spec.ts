import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const ANSWERING = `#!${process.execPath}
const args = process.argv.slice(2);
const emit = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
if (args[0] === "--version") {
  process.stdout.write("2.1.353 (Claude Code)\\n");
} else if (args[0] === "auth") {
  emit({ loggedIn: true, authMethod: "claude.ai", apiProvider: "firstParty", apiKeySource: "none", subscriptionType: "max" });
} else if (args.includes("-p")) {
  emit({ type: "system", subtype: "init", session_id: "held" });
  setInterval(() => {}, 1000);
}
`;

test("a chat says how it is going in Korean while it works and after it is stopped", async ({
  page,
}, info) => {
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => {
      const bin = join(base, "held-cli");
      mkdirSync(bin);
      writeFileSync(join(bin, "claude"), ANSWERING, { mode: 0o755 });
      return { ...env, AFDESK_ISOLATED_BIN_DIR: bin };
    },
  });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const api = async (method: string, path: string, data?: unknown) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
      expect(res.ok(), `${method} ${path}: ${await res.text()}`).toBe(true);
      return res.json();
    };
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const { sessionId } = await api("POST", "/sessions", {
      projectId: project.id,
      role: "agent",
      provider: "claude",
      purpose: "소개 글 쓰기",
      workKey: "task:status-names",
    });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/sessions/${sessionId}`);
    const chat = page.getByRole("main");
    const message = page.getByRole("combobox", { name: "메시지" });
    await message.fill("소개 글을 써 줘");
    await message.press("Enter");
    const stop = page.getByRole("button", { name: "답변 멈추기" });
    await expect(stop).toBeVisible();
    await expect(chat.getByText("작업 중", { exact: true }).first()).toBeVisible();

    await page.goto(`${server.url}/projects/${project.id}`);
    await page.getByRole("tab", { name: "작업 · PR" }).click();
    const now = page.getByTestId("now-next");
    await expect(now.getByTestId("now-card")).toContainText("작업 중");
    await expect(now).toContainText("1개 진행 중");
    await now.screenshot({ path: info.outputPath("now.png"), animations: "disabled" });

    await page.goto(`${server.url}/sessions/${sessionId}`);
    await stop.click();
    await expect(stop).toHaveCount(0);
    await expect(chat.getByText("중단됨", { exact: true })).toBeVisible();
    await expect(chat.getByText("쉬는 중", { exact: true })).toBeVisible();
    await expect(chat.getByText(/Interrupted|Idle/)).toHaveCount(0);
    await page.screenshot({ path: info.outputPath("stopped.png"), animations: "disabled" });
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(chat.getByText("중단됨", { exact: true })).toBeVisible();
    await page.screenshot({ path: info.outputPath("stopped-narrow.png"), animations: "disabled" });
  } finally {
    await server.stop();
  }
});
