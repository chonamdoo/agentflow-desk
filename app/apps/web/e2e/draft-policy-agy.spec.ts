import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import { expectFitsEverywhere } from "./support/layout-fit";
import { startE2eServer } from "./support/server";

function writeAgyProbe(base: string) {
  const script = join(base, "agy-probe.mjs");
  writeFileSync(
    script,
    `
import { createInterface } from "node:readline";
const out = (value) => console.log(JSON.stringify(value));
for await (const line of createInterface({ input: process.stdin })) {
  const { method, id } = JSON.parse(line);
  const rpc = { jsonrpc: "2.0", id };
  const reply = (result) => out({ ...rpc, result });
  if (method === "initialize") reply({ protocolVersion: 1 });
  else if (method === "session/new")
    reply({ sessionId: "agy-e2e-session", modes: { availableModes: [{ id: "default" }, { id: "plan" }] }, configOptions: [] });
  else if (method === "session/set_mode") reply({ modeId: "default" });
  else if (method === "session/prompt") {
    out({
      jsonrpc: "2.0",
      method: "session/update",
      params: {
        sessionId: "agy-e2e-session",
        update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "agy-agent-confirmed" } },
      },
    });
    reply({ stopReason: "end_turn" });
  } else if (method === "session/close") {
    reply({});
    break;
  } else if (id !== undefined) reply({});
}
`,
  );
  const bin = join(base, "agy-probe");
  const cmd = [process.execPath, script]
    .map((arg) => `'${arg.replaceAll("'", "'\\''")}'`)
    .join(" ");
  writeFileSync(bin, `#!/bin/sh\nexec ${cmd} "$@"\n`, { mode: 0o755 });
  return bin;
}

test("new session allows writable agy agent drafts while keeping read-only policy denials enforced", async ({
  page,
}) => {
  const server = await startE2eServer({
    env: (base, env) => {
      const next: NodeJS.ProcessEnv = { ...env, AFDESK_TEST_PROVIDER_BIN: writeAgyProbe(base) };
      delete next.AFDESK_AGY_PM_SANDBOX;
      return next;
    },
  });
  try {
    const apiRaw = (method: string, path: string, data?: unknown) =>
      page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
    const api = async (method: string, path: string, data?: unknown) => {
      const res = await apiRaw(method, path, data);
      expect(res.ok(), `${method} ${path} ${res.status()}`).toBe(true);
      return res.json();
    };

    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    await api("PATCH", `/projects/${project.id}`, {
      defaultProvider: "agy",
      autonomy: "auto",
    });

    const policyChecks: Array<{
      projectId?: string;
      provider?: string;
      role?: string;
      autonomy?: string;
      planMode?: boolean;
      surface?: string;
    }> = [];
    const sessionCreates: Array<{
      projectId?: string;
      provider?: string;
      role?: string;
      autonomy?: string;
    }> = [];
    page.on("request", (req) => {
      if (req.method() === "POST" && req.url() === `${server.url}/api/policy/evaluate`) {
        policyChecks.push(req.postDataJSON());
      }
      if (req.method() === "POST" && req.url() === `${server.url}/api/sessions`) {
        sessionCreates.push(req.postDataJSON());
      }
    });

    await page.goto(`${server.url}/projects/${project.id}/new`);
    const draft = page.getByTestId("new-session");
    const notice = draft.getByTestId("draft-policy");
    const input = draft.locator("[data-composer-editor]").first();

    await expect(draft).toBeVisible();
    await expect
      .poll(() =>
        policyChecks.some(
          (check) =>
            check.projectId === project.id &&
            check.provider === "agy" &&
            check.role === "agent" &&
            check.autonomy === "auto" &&
            check.surface === "session",
        ),
      )
      .toBe(true);
    await expect(notice).toBeHidden();

    await input.fill("launch writable agy task");
    await input.press("Enter");
    await expect(page).toHaveURL(/\/sessions\//);
    await expect(page.getByText("agy-agent-confirmed", { exact: true }).first()).toBeVisible();

    expect(sessionCreates).toHaveLength(1);
    expect(sessionCreates[0]).toMatchObject({
      projectId: project.id,
      provider: "agy",
      role: "agent",
      autonomy: "auto",
    });

    const created = (await api("GET", new URL(page.url()).pathname)).session;
    expect(created).toMatchObject({
      projectId: project.id,
      provider: "agy",
      role: "agent",
      autonomy: "auto",
    });

    await api("PATCH", `/projects/${project.id}`, {
      defaultProvider: "agy",
      autonomy: "read_only",
    });
    const startsBeforeReadOnly = sessionCreates.length;
    await page.goto(`${server.url}/projects/${project.id}/new`);
    const roDraft = page.getByTestId("new-session");
    const roNotice = roDraft.getByTestId("draft-policy");
    const roInput = roDraft.locator("[data-composer-editor]").first();

    await expect(roNotice).toBeVisible();
    await expect
      .poll(() =>
        policyChecks.some(
          (check) =>
            check.projectId === project.id &&
            check.provider === "agy" &&
            check.role === "agent" &&
            check.autonomy === "read_only",
        ),
      )
      .toBe(true);

    await roInput.fill("blocked read-only agy task");
    await roInput.press("Enter");
    await expectComposerValue(roInput, "blocked read-only agy task");
    expect(sessionCreates).toHaveLength(startsBeforeReadOnly);

    const pmDecisionRes = await apiRaw("POST", "/policy/evaluate", {
      projectId: project.id,
      provider: "agy",
      surface: "session",
      role: "pm",
    });
    expect(pmDecisionRes.status()).toBe(200);
    expect(await pmDecisionRes.json()).toMatchObject({
      allowed: false,
      code: "capability_unavailable",
    });

    const roCreateRes = await apiRaw("POST", "/sessions", {
      projectId: project.id,
      provider: "agy",
      role: "agent",
      autonomy: "read_only",
      input: { text: "direct read-only start" },
    });
    expect(roCreateRes.status()).toBe(503);
    expect(await roCreateRes.json()).toMatchObject({
      error: { code: "capability_unavailable" },
    });
  } finally {
    await server.stop();
  }
});

test("orchestrator and PM pickers lock a provider that cannot enforce read-only", async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await startE2eServer({
    env: (base, env) => {
      const next: NodeJS.ProcessEnv = { ...env, AFDESK_TEST_PROVIDER_BIN: writeAgyProbe(base) };
      delete next.AFDESK_AGY_PM_SANDBOX;
      return next;
    },
  });
  try {
    const apiRaw = (method: string, path: string, data?: unknown) =>
      page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
    const api = async (method: string, path: string, data?: unknown) => {
      const res = await apiRaw(method, path, data);
      expect(res.ok(), `${method} ${path} ${res.status()}`).toBe(true);
      return res.json();
    };
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "en" } });
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const snapshot = await api("GET", "/snapshot");
    const locked = (
      snapshot.runner.providers as Array<{
        id: string;
        displayName: string;
        capabilities: { readOnly?: boolean };
      }>
    ).filter((provider) => provider.capabilities.readOnly !== true);
    expect(locked.length).toBeGreaterThan(0);

    for (const provider of locked) {
      const refused = await apiRaw("PATCH", "/settings", {
        providers: { pm: { provider: provider.id, model: null, effort: null } },
      });
      expect(refused.ok()).toBe(false);
      expect(await refused.json()).toMatchObject({ error: { code: "capability_unavailable" } });
    }

    const popover = page.getByTestId("model-picker");
    const expectLocked = async (trigger: import("@playwright/test").Locator, name: string) => {
      await expectFitsEverywhere(page, name, async () => {
        if (await popover.isVisible()) await page.keyboard.press("Escape");
        await expect(popover).toHaveCount(0);
        await trigger.click();
        for (const provider of locked) {
          const reason = popover.getByTestId("model-picker-blocked");
          await expect(reason).toContainText(`${provider.displayName}: can't enforce read-only`);
          await expect(
            popover.locator(`[data-picker-tab="${provider.id}"]`).first(),
          ).toHaveAttribute("aria-disabled", "true");
        }
        return popover;
      });
      await page.keyboard.press("Escape");
      await expect(popover).toHaveCount(0);
    };

    await page.goto(`${server.url}/settings/providers`);
    const roles = page.getByTestId("settings-default-roles");
    await expectLocked(
      roles.getByRole("button", { name: /^Provider and model/ }).first(),
      "role-settings",
    );

    await page.goto(`${server.url}/projects/${project.id}`);
    await expectLocked(
      page.locator(".message-role-options").getByRole("button", { name: /^Provider and model/ }),
      "pm-chat",
    );
  } finally {
    await server.stop();
  }
});
