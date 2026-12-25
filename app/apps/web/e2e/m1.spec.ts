import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const CHANGED_FILE = "e2e-note.txt";
const CHANGED_TEXT = "hello from e2e";
const ANSWER = "Updated e2e-note.txt.";

const SCRIPTED_CLI = `#!/bin/sh
case "$1" in
  --version) echo '2.1.353 (Claude Code)'; exit 0 ;;
  auth) echo '{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","apiKeySource":"none","subscriptionType":"max","email":"owner@example.invalid","orgId":"org-e2e"}'; exit 0 ;;
esac
case " $* " in
  *" -p "*)
    while IFS= read -r line; do :; done
    printf '%s\\n' '${CHANGED_TEXT}' > '${CHANGED_FILE}'
    printf '%s\\n' '{"type":"assistant","message":{"id":"m0","role":"assistant","content":[{"type":"tool_use","id":"tu-1","name":"Write","input":{"file_path":"${CHANGED_FILE}","content":"${CHANGED_TEXT}\\n"}}]}}'
    printf '%s\\n' '{"type":"user","tool_use_result":{"type":"create","filePath":"${CHANGED_FILE}","structuredPatch":[{"oldStart":0,"oldLines":0,"newStart":1,"newLines":1,"lines":["+${CHANGED_TEXT}"]}]},"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu-1","content":"File created successfully"}]}}'
    echo '{"type":"assistant","message":{"id":"m1","role":"assistant","content":[{"type":"text","text":"${ANSWER}"}]}}'
    echo '{"type":"result","subtype":"success","is_error":false,"result":"${ANSWER}"}' ;;
esac
`;

async function startWithSession(page: Page) {
  const server: E2eServer = await startE2eServer({
    pinPath: true,
    env: (base, env) => {
      const bin = join(base, "scripted-cli");
      mkdirSync(bin);
      writeFileSync(join(bin, "claude"), SCRIPTED_CLI, { mode: 0o755 });
      writeFileSync(join(base, "af-state", "cost.json"), JSON.stringify({ usd: 0 }));
      return {
        ...env,
        AFDESK_ISOLATED_BIN_DIR: bin,
        AF_STUB_HOST_ID: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
      };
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
    await api("PATCH", "/settings", { appearance: { language: "en" } });
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const { session } = await api("POST", "/sessions", {
      projectId: project.id,
      provider: "claude",
      role: "agent",
      input: { text: `Write ${CHANGED_FILE}` },
    });
    await expect
      .poll(async () => (await api("GET", `/sessions/${session.id}`)).turns[0]?.status)
      .toBe("completed");
    const { sessions } = (await api("GET", "/snapshot")) as {
      sessions: { id: string; cwd?: string }[];
    };
    const cwd = sessions.find((s) => s.id === session.id)?.cwd ?? "";
    expect(cwd).not.toBe("");
    await page.goto(server.launchUrl);
    return { server, sessionId: session.id as string, cwd };
  } catch (error) {
    await server.stop();
    throw error;
  }
}

test("running a task with a scripted CLI changes a file and shows it in Diff", async ({ page }) => {
  test.setTimeout(90_000);
  page.setDefaultTimeout(15_000);
  await page.setViewportSize({ width: 1440, height: 900 });
  const { server, sessionId, cwd } = await startWithSession(page);
  try {
    const filePath = join(cwd, CHANGED_FILE);
    expect(existsSync(filePath)).toBe(true);
    expect(readFileSync(filePath, "utf8")).toContain(CHANGED_TEXT);

    await page.goto(`${server.url}/sessions/${sessionId}`);
    await expect(page.getByText(ANSWER, { exact: true }).last()).toBeVisible();
    await page.keyboard.press("Alt+1");
    const diff = page.getByTestId("diff-panel");
    await expect(diff).toBeVisible();
    await expect(async () => {
      await diff.getByRole("button", { name: "Diff 새로고침" }).click();
      await expect(diff.locator(`[data-file="${CHANGED_FILE}"]`)).toBeVisible({ timeout: 2_000 });
    }).toPass({ timeout: 30_000 });
    await expect(diff.locator(`[data-file="${CHANGED_FILE}"]`)).toContainText(CHANGED_TEXT);
    await expect(diff.getByText("Commit 안 된 변경 1개")).toBeVisible();
  } finally {
    await server.stop();
  }
});
