import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

const cli = (release: string) => `#!/bin/sh
case " $* " in
  *" --version "*) echo "claude 2.1.300"; exit 0 ;;
  *" auth "*) echo '{"loggedIn":true,"authMethod":"oauth","email":"auto@example.test"}'; exit 0 ;;
esac
n=0
while [ ! -f '${release}' ] && [ $n -lt 1200 ]; do sleep 0.05; n=$((n + 1)); done
echo '{"type":"result","subtype":"success","session_id":"auto","result":"done"}'
`;

test("an open automations page follows what another window creates, changes and runs", async ({
  page,
}) => {
  test.setTimeout(90_000);
  let release = "";
  const server = await startE2eServer({
    pinPath: true,
    env(base, env) {
      const dir = join(base, "auto");
      mkdirSync(dir);
      release = join(dir, "release");
      const bin = join(dir, "claude");
      writeFileSync(bin, cli(release), { mode: 0o755 });
      return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
  try {
    const otherWindow = async (method: string, path: string, data?: unknown) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        data,
        headers: { authorization: `Bearer ${server.token}` },
      });
      expect(response.ok(), `${method} ${path}: ${await response.text()}`).toBe(true);
      return response.json();
    };
    const model = { provider: "claude", model: discoveredModel };
    await otherWindow("PATCH", "/settings", {
      appearance: { language: "en" },
      providers: { allowlist: [{ ...model, account: "default" }], pm: model, orchestrator: model },
    });
    await otherWindow("POST", "/setup/complete", {});
    const { project } = await otherWindow("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${project.id}/automations`);
    await expect(page.getByText("0 of 0 on")).toBeVisible();

    const { id } = await otherWindow("POST", "/automations", {
      name: "Nightly sweep",
      trigger: { type: "manual" },
      enabled: true,
      action: { type: "start_session", ...model, prompt: "Sweep" },
      target: { type: "project", projectId: project.id },
    });
    const list = page.getByTestId("automations-list");
    await expect(list.getByText("Nightly sweep")).toBeVisible();

    await otherWindow("PATCH", `/automations/${id}`, { name: "Weekly sweep" });
    await expect(list.getByText("Weekly sweep")).toBeVisible();

    await list.getByText("Weekly sweep").click();
    const editor = page.getByTestId("automation-editor");
    const name = editor.getByLabel("Name");
    const description = editor.getByLabel("Description");
    await expect(name).toHaveValue("Weekly sweep");
    await otherWindow("PATCH", `/automations/${id}`, { description: "From the phone" });
    await expect(description).toHaveValue("From the phone");
    await name.fill("My unsaved name");
    await editor.locator(".cm-content").click();
    await page.keyboard.press("ControlOrMeta+a");
    await page.keyboard.type("My unsaved prompt");
    const reread = page.waitForResponse(`${server.url}/api/automations/${id}?format=list`);
    await otherWindow("PATCH", `/automations/${id}`, { description: "Changed again" });
    expect((await (await reread).json()).automation.description).toBe("Changed again");
    await expect(name).toHaveValue("My unsaved name");
    await expect(editor.locator(".cm-content")).toHaveText("My unsaved prompt");
    const save = page.getByRole("button", { name: "Save", exact: true });
    await page.getByRole("button", { name: "Revert", exact: true }).click();
    await expect(name).toHaveValue("Weekly sweep");
    await expect(description).toHaveValue("Changed again");
    await expect(save).toBeDisabled();
    await otherWindow("PATCH", `/automations/${id}`, { description: "After revert" });
    await expect(description).toHaveValue("After revert");
    await expect(save).toBeDisabled();
    await name.fill("  Spaced name  ");
    await editor.locator(".cm-content").click();
    await page.keyboard.press("ControlOrMeta+a");
    await page.keyboard.type("My unsaved prompt");
    await save.click();
    await expect(name).toHaveValue("Spaced name");
    await expect(save).toBeDisabled();
    await otherWindow("PATCH", `/automations/${id}`, { name: "Weekly sweep", enabled: true });
    await expect(name).toHaveValue("Weekly sweep");
    await expect(editor.locator(".cm-content")).toHaveText("My unsaved prompt");
    await page.goto(`${server.url}/projects/${project.id}/automations`);

    await page.getByRole("tab", { name: "Runs", exact: true }).click();
    const runs = page.getByTestId("run-row");
    await expect(page.getByText("No runs yet")).toBeVisible();
    await otherWindow("POST", `/automations/${id}/run`, { projectId: project.id });
    await expect(runs).toHaveCount(1);
    await expect(runs).not.toHaveAttribute("data-status", "completed");
    writeFileSync(release, "ok");
    await expect(runs).toHaveAttribute("data-status", "completed", { timeout: 20_000 });
  } finally {
    if (release) writeFileSync(release, "ok");
    await server.stop();
  }
});
