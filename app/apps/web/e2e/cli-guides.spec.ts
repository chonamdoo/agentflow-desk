import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { LOST_CONNECTION, startProxiedServer } from "./support/proxied-server";
import { E2E_CLAUDE_MD } from "./support/server";

test("the tools' global instructions go from different to same, and the original stays", async ({
  page,
}) => {
  let userHome = "";
  const server = await startProxiedServer({
    env: (base, env) => {
      userHome = join(base, "user-home");
      return env;
    },
  });
  try {
    const api = async (method: string, path: string, data: object) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
    };
    const claude = join(userHome, ".claude", "CLAUDE.md");
    const codex = join(userHome, ".codex", "AGENTS.md");
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko" } });

    await api("POST", "/projects", { path: server.repo });
    await page.goto(`${server.url}/agents?tab=memory&project=global`);
    const guides = page.getByTestId("cli-guides");
    await expect(page.getByTestId("cli-guide-claude")).toContainText("다름");
    await expect(page.getByTestId("cli-guide-codex")).toContainText("파일 없음");
    await expect(page.getByTestId("cli-guide-agy")).toContainText("확인 못 함");
    await expect(page.getByTestId("cli-guide-grok")).toContainText("Grok Build");

    await guides.getByRole("button", { name: "지침 맞추기" }).click();
    const dialog = page.getByTestId("cli-guides-dialog");
    await expect(dialog).toContainText("도구 2개의 전역 지침 파일을 통째로 바꿔요.");
    const lost = E2E_CLAUDE_MD.split("\n").find((line) => line.trim()) ?? "";
    await expect(dialog).toContainText(`-${lost}`);
    await dialog.getByRole("button", { name: "취소" }).click();
    expect(readFileSync(claude, "utf8")).toBe(E2E_CLAUDE_MD);
    expect(existsSync(codex)).toBe(false);

    await guides.getByRole("button", { name: "지침 맞추기" }).click();
    await dialog.getByRole("button", { name: "바꾸기" }).click();
    await expect(page.getByTestId("cli-guides-idle")).toContainText("모두 같아요");
    await expect(page.getByTestId("cli-guide-claude")).toContainText("같음");
    await expect(page.getByTestId("cli-guide-codex")).toContainText("같음");
    expect(readFileSync(codex, "utf8")).toBe(readFileSync(claude, "utf8"));
    const kept = readdirSync(join(userHome, ".claude")).filter((name) => name.includes(".bak-"));
    expect(kept).toHaveLength(1);
    expect(readFileSync(join(userHome, ".claude", kept[0] ?? ""), "utf8")).toBe(E2E_CLAUDE_MD);
    await expect(page.getByTestId("agent-config-sync-cli-outcomes")).toContainText(kept[0] ?? "");

    writeFileSync(claude, Buffer.from([0xc7, 0xd1, 0xb1, 0xdb, 0x0a]));
    await page.goto(`${server.url}/agents?tab=memory`);
    await expect(page.getByTestId("cli-guide-codex")).toContainText("같음");
    await expect(page.getByTestId("cli-guide-claude")).toContainText("확인 못 함");
    await guides.getByRole("button", { name: "지침 맞추기" }).click();
    await expect(dialog).toContainText("확인하지 못한 도구(");
    await dialog.getByRole("button", { name: "바꾸기" }).click();
    await expect(page.getByTestId("cli-guide-claude")).toContainText("같음");
    expect(readFileSync(claude, "utf8")).toBe(readFileSync(codex, "utf8"));
    await page.goto(`${server.url}/agents?tab=memory&project=global`);

    writeFileSync(claude, E2E_CLAUDE_MD);
    const restoreDiff = server.onPageRequest("/api/agent-config/diff", () => LOST_CONNECTION);
    await page.reload();
    await expect(guides).toContainText("도구의 지침을 확인하지 못했어요.", { timeout: 20_000 });
    await guides.getByRole("button", { name: "지침 맞추기" }).click();
    await expect(dialog).toContainText("바뀔 내용을 확인하지 못했어요.");
    await dialog.getByRole("button", { name: "취소" }).click();
    expect(readFileSync(claude, "utf8")).toBe(E2E_CLAUDE_MD);
    await guides.getByRole("button", { name: "지침 맞추기" }).click();
    await dialog.getByRole("button", { name: "바꾸기" }).click();
    await expect(page.getByTestId("agent-config-sync-cli-outcomes")).toContainText("맞췄어요");
    expect(readFileSync(claude, "utf8")).toBe(readFileSync(codex, "utf8"));
    restoreDiff();

    await api("PATCH", "/settings", { responseStyle: { preset: "none" } });
    await page.goto(`${server.url}/agents?tab=memory`);
    await guides.getByRole("button", { name: "넣은 지침 빼기" }).click();
    await dialog.getByRole("button", { name: "바꾸기" }).click();
    await expect(page.getByTestId("cli-guides-idle")).toContainText("넣을 지침이 없어요");
    expect(existsSync(codex)).toBe(false);
  } finally {
    await server.stop();
  }
});
