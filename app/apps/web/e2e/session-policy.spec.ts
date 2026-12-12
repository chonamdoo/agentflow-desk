import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("blocked project model stays visible and the server rejects a policy change without losing the draft", async ({
  page,
}, testInfo) => {
  const log = testInfo.outputPath("models.txt");
  writeFileSync(log, "");
  const server = await startE2eServer({
    env: (base, env) => {
      const bin = join(base, "session-probe");
      writeFileSync(
        bin,
        `#!/bin/sh
while [ "$#" -gt 0 ] && [ "$1" != exec ]; do shift; done
if [ "$#" -gt 0 ]; then
  while [ "$#" -gt 0 ] && [ "$1" != -m ]; do shift; done
  printf '%s\\n' "$2" >> '${log.replaceAll("'", "'\\''")}'
  printf '%s\\n' '{"type":"thread.started","thread_id":"qa-policy"}' '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"model-confirmed"}}' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
fi
`,
        { mode: 0o755 },
      );
      return { ...env, AFDESK_TEST_PROVIDER_BIN: bin };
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
    const blocked = "gpt-6.3-astra",
      allowed = "gpt-6.2-sol";
    await api("PATCH", `/projects/${project.id}`, {
      defaultProvider: "codex",
      defaultModel: blocked,
    });
    const allow = (model: string) =>
      api("PATCH", "/settings", {
        providers: { allowlist: [{ provider: "codex", model, account: "default" }] },
      });
    await allow(allowed);
    const starts: string[] = [];
    page.on("request", (req) => {
      if (req.method() === "POST" && req.url() === `${server.url}/api/sessions`)
        starts.push(req.postDataJSON().model);
    });
    await page.goto(`${server.url}/projects/${project.id}/new`);
    const draft = page.getByTestId("new-session");
    const input = draft.locator("textarea").first();
    const notice = draft.getByTestId("draft-policy");
    const model = draft.locator('[data-preflight="model"]');
    await expect(model).toContainText(blocked);
    const suggestion = notice.getByRole("button", { name: `${allowed} · default` });
    await expect(suggestion).toBeVisible();
    await input.fill("keep this draft");
    await input.press("Enter");
    await expect(input).toHaveValue("keep this draft");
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
    await allow(blocked);
    const refusal = page.waitForResponse(
      (res) => res.request().method() === "POST" && res.url() === `${server.url}/api/sessions`,
    );
    await input.press("Enter");
    const response = await refusal;
    expect(response.status()).toBe(409);
    expect((await response.json()).error.code).toBe("model_not_allowed");
    await expect(file).toBeVisible();
    await expect(input).toHaveValue("keep this draft");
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
    expect(readFileSync(log, "utf8")).toBe(`${allowed}\n`);
  } finally {
    await server.stop();
  }
});
