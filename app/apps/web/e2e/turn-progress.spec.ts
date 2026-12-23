import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

const quietCli = (release: string) => `#!/bin/sh
case " $* " in
  *" --version "*) echo "claude 2.1.300"; exit 0 ;;
  *" auth "*) echo '{"loggedIn":true,"authMethod":"oauth","email":"quiet@example.test"}'; exit 0 ;;
esac
n=0
while [ ! -f '${release}' ] && [ $n -lt 1200 ]; do sleep 0.05; n=$((n + 1)); done
echo '{"type":"result","subtype":"success","session_id":"quiet","result":"quiet done"}'
`;

test("a turn that prints nothing for more than 20 seconds is not shown as stuck", async ({
  page,
}) => {
  test.setTimeout(90_000);
  let release = "";
  const server = await startE2eServer({
    pinPath: true,
    env(base, env) {
      const dir = join(base, "quiet");
      mkdirSync(dir);
      release = join(dir, "release");
      const cli = join(dir, "claude");
      writeFileSync(cli, quietCli(release), { mode: 0o755 });
      return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: cli };
    },
  });
  try {
    const api = async (method: string, path: string, data?: unknown) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        data,
        headers: { authorization: `Bearer ${server.token}` },
      });
      expect(response.ok(), `${method} ${path}: ${await response.text()}`).toBe(true);
      return response.json();
    };
    const model = { provider: "claude", model: discoveredModel };
    await api("PATCH", "/settings", {
      providers: {
        allowlist: [{ ...model, account: "default" }],
        pm: model,
        orchestrator: model,
      },
    });
    await api("POST", "/setup/complete", {});
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const started = await api("POST", "/sessions", {
      projectId: project.id,
      ...model,
      role: "worker",
      autonomy: "supervised",
      workKey: `e2e:quiet-${Date.now()}`,
      purpose: "Work quietly",
      input: { text: "Think for a while" },
    });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/sessions/${started.sessionId}`);
    const card = page.locator('[data-testid^="working-turn-"]');
    await expect(card).toBeVisible({ timeout: 15_000 });
    await expect(card.locator(".el")).toHaveText(/^2[6-9]초$/, { timeout: 40_000 });
    await expect(card).not.toHaveAttribute("data-late", /.*/);
    await expect(card).not.toContainText("아무 소식이 없습니다");
    if (process.env.AF_EVIDENCE_DIR) {
      await page.screenshot({ path: join(process.env.AF_EVIDENCE_DIR, "quiet-turn-26s.png") });
    }
    writeFileSync(release, "ok");
    await expect(card).toHaveCount(0, { timeout: 30_000 });
    await expect(page.getByText("quiet done", { exact: true }).first()).toBeVisible();
  } finally {
    if (release) writeFileSync(release, "ok");
    await server.stop();
  }
});
