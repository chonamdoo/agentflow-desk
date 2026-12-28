import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { COMPOSER_EDITOR_SELECTOR, expectComposerValue } from "./support/composer";
import { startE2eServer } from "./support/server";

test("blocked discovered default stays visible and a policy change preserves the draft", async ({
  page,
}, testInfo) => {
  const blocked = "gpt-6.3-astra";
  const allowed = "gpt-6.2-sol";
  const profile = "qa-codex-choice";
  const log = testInfo.outputPath("models.txt");
  writeFileSync(log, "");
  const server = await startE2eServer({
    env: (base, env) => {
      const bin = join(base, "session-probe");
      writeFileSync(
        bin,
        `#!/bin/sh
if [ "$1" = app-server ]; then
  while IFS= read -r line; do
    case "$line" in
      *'"method":"initialize"'*) echo '{"id":1,"result":{}}' ;;
      *'"method":"account/read"'*) echo '{"id":42,"result":{"account":{"type":"chatgpt","planType":"plus"}}}' ;;
      *'"method":"model/list"'*) echo '{"id":2,"result":{"data":[{"model":"${blocked}","isDefault":true},{"model":"${allowed}"}]}}'; exit 0 ;;
      *) echo '{"id":3,"result":{}}' ;;
    esac
  done
  exit 0
fi
while [ "$#" -gt 0 ] && [ "$1" != exec ]; do shift; done
if [ "$#" -gt 0 ]; then
  while [ "$#" -gt 0 ] && [ "$1" != -m ]; do shift; done
  printf '%s:%s\\n' "$2" "\${CODEX_HOME##*/}" >> '${log.replaceAll("'", "'\\''")}'
  printf '%s\\n' '{"type":"thread.started","thread_id":"qa-policy"}' '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"model-confirmed"}}' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
fi
`,
        { mode: 0o755 },
      );
      return {
        ...env,
        AFDESK_TEST_PROVIDER_BIN: bin,
        AFDESK_TEST_DISCOVERY_BIN_CODEX: bin,
        AFDESK_TEST_DISCOVERY_BIN_CLAUDE: join(base, "unavailable"),
        AFDESK_TEST_DISCOVERY_BIN_AGY: join(base, "unavailable"),
      };
    },
  });
  try {
    const api = async (method: string, path: string, data: unknown) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(res.ok(), `${method} ${path} ${res.status()}`).toBe(true);
      return res.json();
    };
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    expect(project.defaultProvider ?? null).toBeNull();
    expect(project.defaultModel ?? null).toBeNull();
    await api("POST", "/provider-accounts", {
      id: profile,
      label: profile,
      providerKind: "codex",
      authMode: "subscription_cli",
      profileIsolation: "isolated_dir",
      profileDir: `profiles/${profile}`,
      enabled: true,
    });
    const allow = (model: string, account = profile) =>
      api("PATCH", "/settings", {
        providers: { allowlist: [{ provider: "codex", model, account }] },
      });
    await allow(allowed);
    const starts: string[] = [];
    const checks: { model: string; role?: string; projectId: string }[] = [];
    page.on("request", (req) => {
      if (req.method() === "POST" && req.url() === `${server.url}/api/policy/evaluate`)
        checks.push(req.postDataJSON());
      if (req.method() === "POST" && req.url() === `${server.url}/api/sessions`)
        starts.push(req.postDataJSON().model);
    });
    await page.goto(`${server.url}/projects/${project.id}/new`);
    const draft = page.getByTestId("new-session");
    const input = draft.locator(COMPOSER_EDITOR_SELECTOR).first();
    const notice = draft.getByTestId("draft-policy");
    const model = draft.locator('[data-preflight="model"]');
    await expect(model).toContainText(blocked);
    const suggestion = notice.getByRole("button", { name: `${allowed} · ${profile}` });
    await expect(suggestion).toBeVisible();
    await input.fill("keep this draft");
    await input.press("Enter");
    await expectComposerValue(input, "keep this draft");
    await draft
      .locator('input[type="file"]')
      .first()
      .setInputFiles({ name: "note.txt", mimeType: "text/plain", buffer: Buffer.from("note") });
    const file = draft.getByText("note.txt", { exact: true }).first();
    await expect(file).toBeVisible();
    await draft.screenshot({ path: testInfo.outputPath("denied.png") });
    expect(starts).toEqual([]);
    await suggestion.click();
    await expect(model).toContainText(allowed);
    await expect(notice).toBeHidden();
    await allow(blocked, "default");
    const refusal = page.waitForResponse(
      (res) => res.request().method() === "POST" && res.url() === `${server.url}/api/sessions`,
    );
    await input.press("Enter");
    const response = await refusal;
    expect(response.status()).toBe(409);
    expect((await response.json()).error.code).toBe("model_not_allowed");
    await expect(file).toBeVisible();
    await expectComposerValue(input, "keep this draft");
    await expect(model).toContainText(allowed);
    expect(readFileSync(log, "utf8")).toBe("");
    await expect(notice).toContainText(allowed);
    await allow(allowed);
    await notice.getByRole("button", { name: "다시 확인" }).click();
    await expect(notice).toBeHidden();
    await input.press("Enter");
    await expect(page).toHaveURL(/\/sessions\//);
    await expect(page.getByText("model-confirmed", { exact: true }).first()).toBeVisible();
    expect(starts).toEqual([allowed, allowed]);
    const session = (await api("GET", new URL(page.url()).pathname, undefined)).session;
    expect(session).toMatchObject({
      provider: "codex",
      model: allowed,
      accountId: profile,
      role: "agent",
      projectId: project.id,
    });
    const checked = checks.filter(
      (check) => check.projectId === project.id && check.model === allowed,
    );
    expect(checked.length).toBeGreaterThan(0);
    for (const check of checked) expect(check.role ?? session.role).toBe(session.role);
    expect(readFileSync(log, "utf8")).toBe(`${allowed}:${profile}\n`);
  } finally {
    await server.stop();
  }
});
