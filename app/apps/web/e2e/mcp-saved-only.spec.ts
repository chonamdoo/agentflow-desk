import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("saved MCP servers say they aren't connected to chats or bots", async ({ page }, info) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const api = async (method: string, path: string, data: unknown) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
      expect(res.ok(), `${method} ${path}: ${await res.text()}`).toBe(true);
      return res.json();
    };
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const saved = ["claude", "codex", "agy"];
    for (const provider of saved) {
      const spec = { type: "stdio", command: "node" };
      await api("PUT", "/agent-config/mcp", { provider, scope: "user", name: provider, spec });
    }
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/agents?tab=mcp&project=${project.id}`);
    await page.getByTestId("agents-mcp-subtab-manual").click();
    await expect(page.locator("[data-mcp]")).toHaveCount(saved.length);
    const note = page.getByTestId("mcp-saved-only");
    await expect(note).toContainText("대화와 봇에는 자동으로 연결되지 않아요");
    await expect(note).toContainText("마켓플레이스에서 설치한 서버는 따로 관리해요");
    await page.screenshot({ path: info.outputPath("wide.png"), animations: "disabled" });
    await page.setViewportSize({ width: 390, height: 844 });
    await note.scrollIntoViewIfNeeded();
    await expect(note).toBeInViewport();
    await page.screenshot({ path: info.outputPath("narrow.png"), animations: "disabled" });
    await page.reload();
    await page.getByTestId("agents-mcp-subtab-manual").click();
    await expect(page.locator("[data-mcp]")).toHaveCount(saved.length);
    await page.getByTestId("agents-mcp-subtab-marketplace").click();
    await expect(note).toHaveCount(0);
  } finally {
    await server.stop();
  }
});
