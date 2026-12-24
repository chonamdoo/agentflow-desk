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
    echo '{"type":"assistant","message":{"id":"m1","role":"assistant","content":[{"type":"text","text":"ok"}]}}'
    echo '{"type":"result","subtype":"success","is_error":false,"result":"ok"}' ;;
esac
`;

test("opening / again opens the conversation that was open last", async ({ page }) => {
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
    const start = async (name: string): Promise<string> => {
      const { session } = await api("POST", "/sessions", {
        projectId: project.id,
        role: "agent",
        provider: "claude",
        purpose: name,
        workKey: `task:${name}`,
        input: { text: name },
      });
      await expect
        .poll(async () => (await api("GET", `/sessions/${session.id}`)).session.status)
        .toBe("idle");
      return session.id;
    };
    const older = await start("older");
    const newer = await start("newer");
    const composer = page.getByLabel("메시지", { exact: true }).first();

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/sessions/${older}`);
    await expect(composer).toBeVisible();
    await page.goto(`${server.url}/`);
    await expect(page).toHaveURL(`${server.url}/sessions/${older}`);
    await expect(composer).toBeVisible();

    await api("POST", `/sessions/${older}/archive`, {});
    await page.goto(`${server.url}/`);
    await expect(page).toHaveURL(`${server.url}/sessions/${newer}`);
  } finally {
    await server.stop();
  }
});
