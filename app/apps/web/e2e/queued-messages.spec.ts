import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

const provider = String.raw`
import { appendFileSync, existsSync } from "node:fs";
import { createInterface } from "node:readline";
import { setTimeout as sleep } from "node:timers/promises";
import { dirname, join } from "node:path";
const args = process.argv.slice(2);
const out = (value) => console.log(JSON.stringify(value));
if (args.includes("--version")) { console.log("claude 2.1.300"); process.exit(0); }
if (args[0] === "auth") {
  out({loggedIn:true, authMethod:"oauth", email:"queue@example.test"});
  process.exit(0);
}
const argTags = [...args.join(" ").matchAll(/AFX-([A-Z0-9]+)/g)];
let input;
const readInput = () =>
  (input ??= createInterface({input: process.stdin, crlfDelay: Infinity})[Symbol.asyncIterator]());
const firstLine = argTags.length > 0 ? "" : ((await readInput().next()).value ?? "");
const tags = argTags.length > 0 ? argTags : [...firstLine.matchAll(/AFX-([A-Z0-9]+)/g)];
const tag = tags.at(-1)?.[1] ?? "NONE";
const dir = dirname(process.argv[1]);
const mark = (msg) => appendFileSync(join(dir, "hits"), msg + "\n");
mark(tag);
if (tag === "APPROVE") {
  const id = "request-" + process.pid;
  out({type:"control_request", request_id:id, request:{
    subtype:"can_use_tool", tool_name:"Bash", input:{command:"echo queue-test"}
  }});
  for await (const line of readInput()) {
    const msg = JSON.parse(line);
    if (msg.type !== "control_response" || msg.response?.request_id !== id) continue;
    mark("decision:" + msg.response?.response?.behavior);
    break;
  }
}
if (tag.endsWith("HOLD")) {
  const gate = join(dir, "release-" + tag);
  const anyGate = join(dir, "release");
  for (let i = 0; i < 600 && !existsSync(gate) && !existsSync(anyGate); i++) await sleep(50);
  if (!existsSync(gate) && !existsSync(anyGate)) process.exit(1);
}
const text = "reply " + tag;
out({type:"assistant", message:{id:"m-" + process.pid, role:"assistant",
  model:"claude-fable-5-2", content:[{type:"text",text}]}});
out({type:"result", subtype:"success", session_id:"probe-" + process.pid, result:text});
process.exit(0);
`;

const composer = (page: Page) => page.getByLabel("Message", { exact: true });
const tray = (page: Page) => page.getByRole("region", { name: "Queued messages" });
const allow = (page: Page) => page.getByTestId("approval-allow-once-btn");
const stopButton = (page: Page) => page.locator("[data-composer-stop]");

async function send(page: Page, text: string) {
  const field = composer(page);
  await expect(field).toBeEditable();
  await field.fill(text);
  await expect(page.locator("[data-composer-submit]")).toBeEnabled();
  const posted = page.waitForResponse(
    (r) => r.request().method() === "POST" && r.url().endsWith("/messages"),
  );
  await field.press("Enter");
  const response = await posted;
  expect(response.ok()).toBeTruthy();
  const body: unknown = await response.json();
  expect(body).toEqual(expect.objectContaining({ sessionId: expect.stringMatching(/\S/) }));
  return body as { sessionId: string; status?: string };
}

async function sessionFixture(page: Page) {
  let dir = "";
  const server = await startE2eServer({
    pinPath: true,
    env(base, env) {
      dir = join(base, "queued-messages");
      mkdirSync(dir);
      const script = join(dir, "provider.mjs");
      const cli = join(dir, "claude");
      writeFileSync(script, provider);
      const command = [process.execPath, script]
        .map((p) => `'${p.replaceAll("'", "'\\''")}'`)
        .join(" ");
      writeFileSync(cli, `#!/bin/sh\nexec ${command} "$@"\n`, { mode: 0o755 });
      return {
        ...withClaudeDiscovery(base, env),
        AFDESK_TEST_PROVIDER_BIN: cli,
        PATH: `${dir}:${env.PATH}`,
      };
    },
  });
  const hits = () =>
    existsSync(join(dir, "hits"))
      ? readFileSync(join(dir, "hits"), "utf8").trim().split("\n").filter(Boolean)
      : [];
  const release = (tag?: string) =>
    writeFileSync(join(dir, tag ? `release-${tag}` : "release"), "ok");
  async function api<T>(path: string, data?: unknown, method = data ? "POST" : "GET"): Promise<T> {
    const response = await page.request.fetch(`${server.url}/api${path}`, {
      method,
      data,
      headers: { authorization: `Bearer ${server.token}` },
    });
    expect(response.ok(), `${method} ${path} (${response.status()})`).toBeTruthy();
    return response.json();
  }
  const model = { provider: "claude", model: discoveredModel };
  const setup = async () => {
    await api(
      "/settings",
      {
        appearance: { language: "en" },
        providers: {
          allowlist: [{ ...model, account: "default" }],
          pm: model,
          orchestrator: model,
        },
      },
      "PATCH",
    );
    await page.goto(server.launchUrl);
    await expect(page.getByTestId("setup-checklist")).toBeVisible();
    await expect(page.getByTestId("setup-checklist").getByText("Checking…")).toHaveCount(0);
    await api("/setup/complete", {});
    const created = await api<{ project: { id: string } }>("/projects", {
      source: { type: "local", path: server.repo },
    });
    return created.project.id;
  };
  const close = async () => {
    release();
    await server.stop();
  };
  return {
    setup,
    api,
    model,
    url: server.url,
    token: server.token,
    hits,
    release,
    close,
  };
}

async function trayInRoleChat(
  page: Page,
  fixture: Awaited<ReturnType<typeof sessionFixture>>,
  path: string,
  prefix: string,
) {
  const heldTag = `${prefix}HOLD`;
  const firstTag = `${prefix}FIRST`;
  const editedTag = `${prefix}EDITED`;
  const dropTag = `${prefix}DROP`;
  await page.goto(`${fixture.url}${path}`);
  await expect(composer(page)).toBeEditable();
  await expect(stopButton(page)).toHaveCount(0);

  const { sessionId } = await send(page, `${prefix}: hold on AFX-${heldTag}`);
  expect(sessionId).toEqual(expect.stringMatching(/\S/));
  await expect.poll(() => fixture.hits().includes(heldTag), { timeout: 15_000 }).toBe(true);
  await expect(stopButton(page)).toBeVisible();

  const firstQueued = await send(page, `${prefix}: first queued AFX-${firstTag}`);
  expect(firstQueued.sessionId).toBe(sessionId);
  expect(firstQueued.status).toBe("queued");
  const dropQueued = await send(page, `${prefix}: drop queued AFX-${dropTag}`);
  expect(dropQueued.sessionId).toBe(sessionId);
  expect(dropQueued.status).toBe("queued");

  const rows = tray(page).getByTestId("queued-message");
  await expect(rows).toHaveCount(2);
  await expect(rows.nth(0)).toContainText("Next");
  await expect(rows.nth(0)).toContainText(`AFX-${firstTag}`);
  await expect(rows.nth(1)).toContainText("2nd");
  await expect(rows.nth(1)).toContainText(`AFX-${dropTag}`);
  const queuedBefore = await fixture.api<{ messages: { id: string; input: { text: string } }[] }>(
    `/sessions/${sessionId}/queue`,
  );
  expect(queuedBefore.messages.map((m) => m.input.text)).toEqual([
    `${prefix}: first queued AFX-${firstTag}`,
    `${prefix}: drop queued AFX-${dropTag}`,
  ]);

  await rows.nth(0).getByRole("button", { name: "Edit" }).click();
  await tray(page)
    .getByRole("textbox", { name: "Edit queued message" })
    .fill(`${prefix}: edited queued AFX-${editedTag}`);
  await tray(page).getByRole("button", { name: "Save" }).click();
  await expect(rows.nth(0)).toContainText(`AFX-${editedTag}`);

  await rows.nth(1).getByRole("button", { name: "Delete" }).click();
  await expect(rows).toHaveCount(1);
  await expect(tray(page)).not.toContainText(`AFX-${dropTag}`);
  expect(fixture.hits()).not.toContain(firstTag);
  expect(fixture.hits()).not.toContain(editedTag);
  expect(fixture.hits()).not.toContain(dropTag);

  fixture.release(heldTag);
  await expect.poll(() => fixture.hits().includes(editedTag), { timeout: 30_000 }).toBe(true);
  await expect(tray(page)).toHaveCount(0, { timeout: 30_000 });
  await expect(stopButton(page)).toHaveCount(0, { timeout: 30_000 });
  await expect(page.getByText(`reply ${editedTag}`, { exact: true }).first()).toBeVisible({
    timeout: 30_000,
  });
  await expect(page.getByText(`reply ${dropTag}`, { exact: true })).toHaveCount(0);
  expect(fixture.hits()).not.toContain(dropTag);
  const queuedAfter = await fixture.api<{ messages: { id: string }[] }>(
    `/sessions/${sessionId}/queue`,
  );
  expect(queuedAfter.messages).toEqual([]);
}

test("messages sent during a turn wait in the tray, can be edited or deleted, then deliver", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const { setup, api, model, url, token, hits, close } = await sessionFixture(page);
  try {
    const project = await setup();
    const started = await api<{ status: string; sessionId: string }>("/sessions", {
      projectId: project,
      ...model,
      role: "worker",
      autonomy: "supervised",
      workKey: `e2e:queued-messages-${Date.now()}`,
      purpose: "Queue behind an approval",
      input: { text: "AFX-APPROVE" },
    });
    expect(started.status).toBe("started");
    await page.goto(`${url}/sessions/${started.sessionId}`);
    await expect(allow(page)).toBeEnabled({ timeout: 30_000 });
    expect(hits()).toEqual(["APPROVE"]);

    const snapshot = await api<{
      runner?: { providers?: { id: string; capabilities?: { steer?: boolean } }[] };
    }>("/snapshot");
    const claudeProvider = snapshot.runner?.providers?.find((p) => p.id === model.provider);
    expect(claudeProvider?.capabilities?.steer).toBe(false);

    let firstId = "";
    await test.step("send three messages while the turn waits", async () => {
      for (const text of [
        "Then run the tests AFX-TESTS",
        "Then update the docs AFX-DOCS",
        "Then open a PR AFX-PR",
      ]) {
        const queued = await send(page, text);
        expect(queued.sessionId).toBe(started.sessionId);
        expect(queued.status).toBe("queued");
      }
      const rows = tray(page).getByTestId("queued-message");
      await expect(rows).toHaveCount(3);
      await expect(rows.nth(0)).toContainText("Next");
      await expect(rows.nth(0)).toContainText("Then run the tests AFX-TESTS");
      await expect(rows.nth(1)).toContainText("2nd");
      await expect(rows.nth(1)).toContainText("Then update the docs AFX-DOCS");
      await expect(rows.nth(2)).toContainText("3rd");
      await expect(rows.nth(2)).toContainText("Then open a PR AFX-PR");
      await expect(tray(page).getByRole("button", { name: "Send now" })).toHaveCount(3);
      const listed = await api<{ messages: { id: string }[] }>(
        `/sessions/${started.sessionId}/queue`,
      );
      expect(listed.messages).toHaveLength(3);
      firstId = listed.messages[0]?.id ?? "";
      expect(firstId).toMatch(/\S/);
      expect(hits()).toEqual(["APPROVE"]);
    });

    await test.step("edit the first and delete the second", async () => {
      const rows = tray(page).getByTestId("queued-message");
      await rows.nth(0).getByRole("button", { name: "Edit" }).click();
      const box = tray(page).getByRole("textbox", { name: "Edit queued message" });
      await box.fill("Then run the whole test suite AFX-SUITE");
      await tray(page).getByRole("button", { name: "Save" }).click();
      await expect(rows.nth(0)).toContainText("Then run the whole test suite AFX-SUITE");
      await rows.nth(1).getByRole("button", { name: "Delete" }).click();
      await expect(rows).toHaveCount(2);
      await expect(tray(page)).not.toContainText("Then update the docs AFX-DOCS");
      expect(hits()).toEqual(["APPROVE"]);
    });

    await test.step("approve: the queue delivers one message per turn into the transcript", async () => {
      await allow(page).click();
      await expect
        .poll(hits, { timeout: 30_000 })
        .toEqual(["APPROVE", "decision:allow", "SUITE", "PR"]);
      await expect(tray(page)).toHaveCount(0, { timeout: 30_000 });
      await expect(stopButton(page)).toHaveCount(0, { timeout: 30_000 });
      await expect(page.getByText("reply SUITE", { exact: true }).first()).toBeVisible({
        timeout: 30_000,
      });
      await expect(page.getByText("reply PR", { exact: true }).first()).toBeVisible({
        timeout: 30_000,
      });
      await expect(page.getByText("reply DOCS", { exact: true })).toHaveCount(0);
      const after = await api<{ messages: { id: string }[] }>(
        `/sessions/${started.sessionId}/queue`,
      );
      expect(after.messages).toEqual([]);
      const sentAlready = await page.request.fetch(
        `${url}/api/sessions/${started.sessionId}/queue/${firstId}/send-now`,
        { method: "POST", data: {}, headers: { authorization: `Bearer ${token}` } },
      );
      expect(sentAlready.status()).toBe(409);
      expect(await sentAlready.json()).toMatchObject({ error: { code: "already_sent" } });
    });
  } finally {
    await close();
  }
});

test("the orchestrator and PM chats show the tray too", async ({ page }) => {
  test.setTimeout(90_000);
  const fixture = await sessionFixture(page);
  try {
    const project = await fixture.setup();
    await trayInRoleChat(page, fixture, `/projects/${project}/pm`, "PM");
    await trayInRoleChat(page, fixture, "/home", "ORCH");
  } finally {
    await fixture.close();
  }
});

test("send now stops the current answer and sends the chosen message first", async ({ page }) => {
  test.setTimeout(90_000);
  const { setup, api, model, url, hits, close } = await sessionFixture(page);
  try {
    const project = await setup();
    const started = await api<{ status: string; sessionId: string }>("/sessions", {
      projectId: project,
      ...model,
      role: "worker",
      autonomy: "supervised",
      workKey: `e2e:queued-send-now-${Date.now()}`,
      purpose: "Send a waiting message now",
      input: { text: "AFX-NOWHOLD" },
    });
    expect(started.status).toBe("started");
    await page.goto(`${url}/sessions/${started.sessionId}`);
    await expect.poll(hits, { timeout: 15_000 }).toEqual(["NOWHOLD"]);
    await expect(stopButton(page)).toBeVisible();
    for (const text of ["Later AFX-LATER", "Urgent AFX-URGENT"]) {
      expect((await send(page, text)).status).toBe("queued");
    }

    const rows = tray(page).getByTestId("queued-message");
    await expect(rows).toHaveCount(2);
    await rows.nth(1).getByRole("button", { name: "Send now" }).click();
    await expect(page.getByText("Sent now", { exact: true })).toBeVisible();

    await expect.poll(hits, { timeout: 30_000 }).toEqual(["NOWHOLD", "URGENT", "LATER"]);
    await expect(tray(page)).toHaveCount(0, { timeout: 30_000 });
    await expect(stopButton(page)).toHaveCount(0, { timeout: 30_000 });
    for (const text of ["reply URGENT", "reply LATER"]) {
      await expect(page.getByText(text, { exact: true }).first()).toBeVisible({ timeout: 30_000 });
    }
    await expect(page.getByText("reply NOWHOLD", { exact: true })).toHaveCount(0);
  } finally {
    await close();
  }
});

test("messages left by archiving are sent or deleted one at a time after unarchiving", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const { setup, api, model, url, hits, close } = await sessionFixture(page);
  try {
    const project = await setup();
    const started = await api<{ status: string; sessionId: string }>("/sessions", {
      projectId: project,
      ...model,
      role: "worker",
      autonomy: "supervised",
      workKey: `e2e:queued-left-${Date.now()}`,
      purpose: "Send a message left by archiving",
      input: { text: "AFX-LEFTHOLD" },
    });
    expect(started.status).toBe("started");
    const session = `/sessions/${started.sessionId}`;
    await page.goto(`${url}${session}`);
    await expect.poll(hits, { timeout: 15_000 }).toEqual(["LEFTHOLD"]);
    for (const text of ["Drop AFX-DROPPED", "Keep AFX-KEPT", "Send AFX-CHOSEN"]) {
      expect((await send(page, text)).status).toBe("queued");
    }

    await api(`${session}/archive`, {});
    await api(`${session}/unarchive`, {});
    await page.reload();
    await expect(stopButton(page)).toHaveCount(0, { timeout: 30_000 });
    const rows = tray(page).getByTestId("queued-message");
    await expect(rows).toHaveCount(3);
    await expect(rows.getByRole("button", { name: "Send now" })).toHaveCount(3);
    for (const [lang, width] of [
      ["ko", 1440],
      ["en", 390],
    ] as const) {
      if (!process.env.AF_EVIDENCE_DIR) break;
      await api("/settings", { appearance: { language: lang } }, "PATCH");
      await page.setViewportSize({ width, height: 900 });
      await page.reload();
      await expect(page.getByTestId("queued-message")).toHaveCount(3);
      await page.screenshot({
        path: join(process.env.AF_EVIDENCE_DIR, `left-messages-${lang}-${width}.png`),
      });
    }

    await rows.nth(0).getByRole("button", { name: "Delete" }).click();
    await expect(rows).toHaveCount(2);
    await page.reload();
    await expect(rows).toHaveCount(2);
    await expect(rows.nth(0)).toContainText("AFX-KEPT");
    await expect(rows.nth(1)).toContainText("AFX-CHOSEN");
    expect(hits()).toEqual(["LEFTHOLD"]);

    await rows.nth(1).getByRole("button", { name: "Send now" }).click();
    await expect.poll(hits, { timeout: 30_000 }).toEqual(["LEFTHOLD", "CHOSEN", "KEPT"]);
    await expect(tray(page)).toHaveCount(0, { timeout: 30_000 });
    for (const text of ["reply CHOSEN", "reply KEPT"]) {
      await expect(page.getByText(text, { exact: true }).first()).toBeVisible({ timeout: 30_000 });
    }
    await page.reload();
    await expect(page.getByText("reply CHOSEN", { exact: true }).first()).toBeVisible();
    await expect(tray(page)).toHaveCount(0);
  } finally {
    await close();
  }
});

test("steering interrupts a held turn and delivers the steered message", async ({ page }) => {
  test.setTimeout(90_000);
  const { setup, api, model, url, hits, close } = await sessionFixture(page);
  try {
    const project = await setup();
    const started = await api<{ status: string; sessionId: string }>("/sessions", {
      projectId: project,
      ...model,
      role: "worker",
      autonomy: "supervised",
      workKey: `e2e:queued-steer-${Date.now()}`,
      purpose: "Steer a held turn",
      input: { text: "AFX-STEERHOLD" },
    });
    expect(started.status).toBe("started");
    await page.goto(`${url}/sessions/${started.sessionId}`);
    await expect.poll(hits, { timeout: 15_000 }).toEqual(["STEERHOLD"]);
    await expect(stopButton(page)).toBeVisible();

    const steered = await api<{ sessionId?: unknown; turnId?: unknown; status?: unknown }>(
      `/sessions/${started.sessionId}/messages`,
      {
        text: "Steer now AFX-STEERED",
        whenBusy: "steer",
      },
    );
    expect(steered.sessionId).toBe(started.sessionId);
    expect(steered.turnId).toEqual(expect.stringMatching(/\S/));
    expect(["running", "steered"]).toContain(steered.status);

    await expect.poll(hits, { timeout: 30_000 }).toEqual(["STEERHOLD", "STEERED"]);
    await expect(tray(page)).toHaveCount(0, { timeout: 30_000 });
    await expect(stopButton(page)).toHaveCount(0, { timeout: 30_000 });
    await expect(page.getByText("reply STEERED", { exact: true }).first()).toBeVisible({
      timeout: 30_000,
    });
    const sessionSnapshot = await api<{ turns: { status: string }[] }>(
      `/sessions/${started.sessionId}/snapshot`,
    );
    expect(sessionSnapshot.turns.map((t) => t.status)).toEqual(["interrupted", "completed"]);
    const queueAfter = await api<{ messages: { id: string }[] }>(
      `/sessions/${started.sessionId}/queue`,
    );
    expect(queueAfter.messages).toEqual([]);
  } finally {
    await close();
  }
});
