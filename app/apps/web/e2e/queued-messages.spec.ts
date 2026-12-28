import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { expectFitsEverywhere } from "./support/layout-fit";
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
const streamInput = args.some((a, i) => a === "--input-format" && args[i + 1] === "stream-json");
let stdinText = "";
if (argTags.length === 0) {
  if (streamInput) {
    stdinText = (await readInput().next()).value ?? "";
  } else {
    for await (const line of readInput()) stdinText += line + "\n";
  }
}
const tags = argTags.length > 0 ? argTags : [...stdinText.matchAll(/AFX-([A-Z0-9]+)/g)];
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

type Api = Awaited<ReturnType<typeof sessionFixture>>["api"];

function phonePairing(api: Api, url: string) {
  return async (deviceName: string) => {
    const pair = await api<{ code: string; environmentId: string }>("/network/mobile-pair", {
      allowLoopback: true,
    });
    const exchanged = await fetch(`${url}/api/auth/pair/exchange`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ code: pair.code, env: pair.environmentId, deviceName }),
    });
    expect(exchanged.status).toBe(200);
    const device = (await exchanged.json()) as {
      sessionId: string;
      sessionToken: string;
      boundHost: string;
    };
    const call = async (path: string, body?: unknown) => {
      const response = await fetch(`http://${device.boundHost}/api${path}`, {
        method: body ? "POST" : "GET",
        headers: {
          authorization: `Bearer ${device.sessionToken}`,
          ...(body ? { "content-type": "application/json" } : {}),
        },
        body: body ? JSON.stringify(body) : undefined,
      });
      expect(response.ok, `phone ${path} (${response.status})`).toBe(true);
      return response.json();
    };
    return { id: device.sessionId, call };
  };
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
      const toggle = tray(page).getByTestId("queued-waiting-toggle");
      await expect(toggle).toContainText("2");
      await toggle.click();
      const rows = tray(page).getByTestId("queued-message");
      await expect(rows).toHaveCount(3);
      await expect(rows.nth(0)).toContainText("Then run the tests AFX-TESTS");
      await expect(rows.nth(1)).toContainText("Then update the docs AFX-DOCS");
      await expect(rows.nth(2)).toContainText("Then open a PR AFX-PR");
      await expect(
        tray(page).getByRole("button", { name: /^(Send now|지금 보내기)$/ }),
      ).toHaveCount(3);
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
      await rows
        .nth(0)
        .getByRole("button", { name: /^(Edit|수정)$/ })
        .click();
      const box = tray(page).getByRole("textbox", { name: /Edit queued message|대기 메시지 수정/ });
      await box.fill("Then run the whole test suite AFX-SUITE");
      await tray(page)
        .getByRole("button", { name: /^(Save|저장)$/ })
        .click();
      await expect(rows.nth(0)).toContainText("Then run the whole test suite AFX-SUITE");
      await rows.nth(1).getByTestId("queued-cancel-btn").click();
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

    await tray(page).getByTestId("queued-waiting-toggle").click();
    const rows = tray(page).getByTestId("queued-message");
    await expect(rows).toHaveCount(2);
    await expect(page.getByTestId("queued-send-now-warning")).toHaveCount(1);
    await rows
      .nth(1)
      .getByRole("button", { name: /^(Send now|지금 보내기)$/ })
      .click();
    await expect(page.getByText(/^(Sent now|지금 보냈어요)$/)).toBeVisible();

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
    await tray(page).getByTestId("queued-waiting-toggle").click();
    const rows = tray(page).getByTestId("queued-message");
    await expect(rows).toHaveCount(3);
    await expect(rows.getByRole("button", { name: /^(Send now|지금 보내기)$/ })).toHaveCount(3);
    for (const [lang, width] of [
      ["ko", 1440],
      ["en", 390],
    ] as const) {
      if (!process.env.AF_EVIDENCE_DIR) break;
      await api("/settings", { appearance: { language: lang } }, "PATCH");
      await page.setViewportSize({ width, height: 900 });
      await page.reload();
      await tray(page).getByTestId("queued-waiting-toggle").click();
      await expect(page.getByTestId("queued-message")).toHaveCount(3);
      await page.screenshot({
        path: join(process.env.AF_EVIDENCE_DIR, `left-messages-${lang}-${width}.png`),
      });
    }

    await rows.nth(0).getByTestId("queued-cancel-btn").click();
    await expect(rows).toHaveCount(2);
    await page.reload();
    await tray(page).getByTestId("queued-waiting-toggle").click();
    await expect(rows).toHaveCount(2);
    await expect(rows.nth(0)).toContainText("AFX-KEPT");
    await expect(rows.nth(1)).toContainText("AFX-CHOSEN");
    expect(hits()).toEqual(["LEFTHOLD"]);

    await rows
      .nth(1)
      .getByRole("button", { name: /^(Send now|지금 보내기)$/ })
      .click();
    await expect.poll(hits, { timeout: 30_000 }).toEqual(["LEFTHOLD", "CHOSEN"]);
    await expect(page.getByText("reply CHOSEN", { exact: true }).first()).toBeVisible({
      timeout: 30_000,
    });
    await page.reload();
    await expect(rows).toHaveCount(1);
    await expect(rows.nth(0)).toContainText("AFX-KEPT");
    await expect(rows.nth(0).getByTestId("queued-status")).toHaveText(/^(Waiting|대기 중)$/);
    expect(hits()).toEqual(["LEFTHOLD", "CHOSEN"]);

    await rows
      .nth(0)
      .getByRole("button", { name: /^(Send now|지금 보내기)$/ })
      .click();
    await expect.poll(hits, { timeout: 30_000 }).toEqual(["LEFTHOLD", "CHOSEN", "KEPT"]);
    await expect(tray(page)).toHaveCount(0, { timeout: 30_000 });
    await expect(page.getByText("reply KEPT", { exact: true }).first()).toBeVisible({
      timeout: 30_000,
    });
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

test("messages from a disconnected phone stay held until the owner sends or cancels them", async ({
  page,
}) => {
  test.setTimeout(150_000);
  const { setup, api, model, url, hits, release, close } = await sessionFixture(page);
  try {
    const project = await setup();
    const started = await api<{ sessionId: string }>("/sessions", {
      projectId: project,
      ...model,
      role: "worker",
      autonomy: "supervised",
      input: { text: "AFX-BUSYHOLD" },
    });
    const sessionId = started.sessionId;
    await expect.poll(hits, { timeout: 30_000 }).toEqual(["BUSYHOLD"]);

    const pairPhone = phonePairing(api, url);

    const sender = await pairPhone("Hall Phone");
    const viewer = await pairPhone("Desk Phone");
    for (const text of ["From the phone AFX-PHONE", "Also from the phone AFX-PHONEDROP"]) {
      await sender.call(`/sessions/${sessionId}/messages`, {
        input: { text },
        whenBusy: "queue",
      });
    }
    await api(`/sessions/${sessionId}/messages`, {
      input: { text: "Typed by the owner AFX-OWNER" },
      whenBusy: "queue",
    });

    await page.goto(`${url}/sessions/${sessionId}`);
    await expect(tray(page).getByTestId("queued-waiting-toggle")).toContainText("2");
    await api(`/network/devices/${sender.id}`, undefined, "DELETE");

    const rows = tray(page).getByTestId("queued-message");
    await expect(rows).toHaveCount(3);
    await expect(tray(page).locator('[data-held="true"]')).toHaveCount(2);
    await expect(rows.nth(0).getByTestId("queued-status")).toHaveText(
      "Held message from Hall Phone.",
    );
    await expect(rows.nth(0).getByTestId("queued-after-turn-btn")).toHaveCount(0);
    await expect(rows.nth(2).getByTestId("queued-status")).toHaveText(
      "Waits behind a held message",
    );

    type Listed = { messages: { state?: string; deviceName?: string | null }[] };
    const owned = await api<Listed>(`/sessions/${sessionId}/queue`);
    expect(owned.messages.map((m) => [m.state, m.deviceName])).toEqual([
      ["held", "Hall Phone"],
      ["held", "Hall Phone"],
      [undefined, undefined],
    ]);
    const seenByPhone = (await viewer.call(`/sessions/${sessionId}/queue`)) as Listed;
    expect(seenByPhone.messages[0]?.state).toBe("held");
    expect(seenByPhone.messages[0]).not.toHaveProperty("deviceName");

    release("BUSYHOLD");
    await expect
      .poll(async () => {
        const detail = await api<{ session: { status: string } }>(`/sessions/${sessionId}`);
        return detail.session.status;
      })
      .toBe("idle");
    expect(hits()).toEqual(["BUSYHOLD"]);
    await expect(rows).toHaveCount(3);
    await expectFitsEverywhere(page, "held-queue", async () => tray(page));

    const toggle = tray(page).getByTestId("queued-waiting-toggle");
    if ((await toggle.getAttribute("aria-expanded")) !== "true") await toggle.click();
    await rows.nth(1).getByTestId("queued-cancel-btn").click();
    await expect(rows).toHaveCount(2);
    await expectComposerValue(composer(page), "");
    await rows.nth(0).getByTestId("queued-send-now-btn").click();
    await expect.poll(hits, { timeout: 30_000 }).toEqual(["BUSYHOLD", "PHONE", "OWNER"]);
    await expect(page.getByTestId("queued-messages")).toHaveCount(0);
  } finally {
    await close();
  }
});

test("the owner deletes a held phone message from an archived PM conversation", async ({
  page,
}) => {
  test.setTimeout(150_000);
  const { setup, api, model, url, hits, close } = await sessionFixture(page);
  try {
    const project = await setup();
    const { sessionId } = await api<{ sessionId: string }>("/sessions", {
      projectId: project,
      ...model,
      role: "pm",
      input: { text: "AFX-PMHOLD" },
    });
    await expect.poll(hits, { timeout: 30_000 }).toEqual(["PMHOLD"]);
    const sender = await phonePairing(api, url)("Hall Phone");
    await sender.call(`/sessions/${sessionId}/messages`, {
      input: { text: "Left on the phone AFX-PHONE" },
      whenBusy: "queue",
    });
    await api(`/sessions/${sessionId}/archive`, { force: true });
    await api(`/network/devices/${sender.id}`, undefined, "DELETE");

    await page.goto(`${url}/sessions/${sessionId}`);
    const rows = tray(page).getByTestId("queued-message");
    await expect(rows).toHaveCount(1);
    await expect(rows.getByTestId("queued-status")).toHaveText("Held message from Hall Phone.");
    await expect(rows.getByTestId("queued-send-now-btn")).toHaveCount(0);
    await expect(composer(page)).toHaveCount(0);
    await expectFitsEverywhere(page, "archived-pm-held", async () => tray(page));
    await rows.getByTestId("queued-cancel-btn").click();
    await expect(page.getByTestId("queued-messages")).toHaveCount(0);
    const left = await api<{ messages: unknown[] }>(`/sessions/${sessionId}/queue`);
    expect(left.messages).toEqual([]);
    const detail = await api<{ session: { archivedAt: string | null } }>(`/sessions/${sessionId}`);
    expect(detail.session.archivedAt).not.toBeNull();
    expect(hits()).toEqual(["PMHOLD"]);
  } finally {
    await close();
  }
});
