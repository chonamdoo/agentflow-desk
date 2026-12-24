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
const input = createInterface({input: process.stdin, crlfDelay: Infinity})[Symbol.asyncIterator]();
const { value = "" } = await Promise.race([input.next(), sleep(500, {})]);
const tags = [...(args.join(" ") + "\n" + value).matchAll(/AFX-([A-Z0-9]+)/g)];
const tag = tags.at(-1)?.[1] ?? "NONE";
const dir = dirname(process.argv[1]);
const mark = (msg) => appendFileSync(join(dir, "hits"), msg + "\n");
mark(tag);
if (tag === "APPROVE") {
  const id = "request-" + process.pid;
  out({type:"control_request", request_id:id, request:{
    subtype:"can_use_tool", tool_name:"Bash", input:{command:"echo queue-test"}
  }});
  for await (const line of input) {
    const msg = JSON.parse(line);
    if (msg.type !== "control_response" || msg.response?.request_id !== id) continue;
    mark("decision:" + msg.response?.response?.behavior);
    break;
  }
}
if (tag.endsWith("HOLD")) {
  const gate = join(dir, "release");
  for (let i = 0; i < 600 && !existsSync(gate); i++) await sleep(50);
  if (!existsSync(gate)) process.exit(1);
}
const text = "reply " + tag;
out({type:"assistant", message:{id:"m-" + process.pid, role:"assistant",
  model:"claude-fable-5-2", content:[{type:"text",text}]}});
out({type:"result", subtype:"success", session_id:"probe-" + process.pid, result:text});
process.exit(0);
`;

async function send(page: Page, tag: string) {
  const field = page.getByLabel("Message", { exact: true });
  await expect(field).toBeEditable();
  await field.fill(`AFX-${tag}`);
  await expect(page.locator("[data-composer-submit]")).toBeEnabled();
  const posted = page.waitForResponse(
    (r) => r.request().method() === "POST" && r.url().endsWith("/messages"),
  );
  await field.press("Enter");
  const response = await posted;
  expect(response.ok()).toBeTruthy();
  return (await response.json()) as { sessionId: string };
}

async function expectTranscript(page: Page, markers: string[], delivered: string[]) {
  await expect
    .poll(() =>
      page.evaluate(
        (labels) =>
          Array.from(document.querySelectorAll("body *"))
            .filter((el) => !el.children.length && !el.closest('[data-testid="queued-messages"]'))
            .map((el) => el.textContent?.trim())
            .filter((text) => text && labels.includes(text)),
        markers,
      ),
    )
    .toEqual(delivered);
}

async function sessionFixture(page: Page) {
  let dir = "";
  const server = await startE2eServer({
    pinPath: true,
    env(base, env) {
      dir = join(base, "queued-turns");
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
    existsSync(join(dir, "hits")) ? readFileSync(join(dir, "hits"), "utf8").trim().split("\n") : [];
  const release = () => writeFileSync(join(dir, "release"), "ok");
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
    repo: server.repo,
    hits,
    release,
    close,
  };
}

test("a real approval holds one editable queue until delivery", async ({ page }, info) => {
  test.setTimeout(90_000);
  const { setup, api, model, url, hits, close } = await sessionFixture(page);
  try {
    const projectId = await setup();
    const started = await api<{ sessionId: string; status: string }>("/sessions", {
      projectId,
      ...model,
      role: "worker",
      autonomy: "supervised",
      workKey: `e2e:queue-${Date.now()}`,
      purpose: "Verify queue delivery",
      input: { text: "AFX-APPROVE" },
    });
    expect(started.status).toBe("started");
    const path = `/sessions/${started.sessionId}`;
    type Row = { id: string; input: { text: string } };
    const queue = async () => (await api<{ messages: Row[] }>(`${path}/queue`)).messages;
    await page.goto(url + path);
    const allow = page.getByTestId("approval-allow-once-btn");
    await expect(allow).toBeEnabled({ timeout: 10_000 });
    const rows = page.getByTestId("queued-message");
    const markers = ["AFX-ONE", "AFX-TWO", "AFX-THREE", "AFX-EDITED"];
    const waiting = async () => {
      await expect(allow).toBeEnabled();
      await expectTranscript(page, markers, []);
    };
    for (const tag of ["ONE", "TWO", "THREE"]) {
      expect((await send(page, tag)).sessionId).toBe(started.sessionId);
    }
    await expect(rows).toHaveCount(3);
    for (const [index, position] of ["Next", "2nd", "3rd"].entries()) {
      await expect(rows.nth(index)).toContainText(position);
    }
    const before = await queue();
    expect(before.map((row) => row.input.text)).toEqual(["AFX-ONE", "AFX-TWO", "AFX-THREE"]);
    expect(new Set(before.map((row) => row.id)).size).toBe(3);
    expect(hits()).toEqual(["APPROVE"]);
    await waiting();
    await page.screenshot({ path: info.outputPath("held.png") });
    await page.reload();
    await expect(rows).toHaveCount(3);
    await waiting();
    await rows.nth(0).getByRole("button", { name: "Edit" }).click();
    await rows.nth(0).getByRole("textbox", { name: "Edit queued message" }).fill("AFX-EDITED");
    await rows.nth(0).getByRole("button", { name: "Save" }).click();
    await expect(rows.nth(0)).toContainText("AFX-EDITED");
    await waiting();
    await rows.nth(1).getByRole("button", { name: "Delete" }).click();
    await expect(rows).toHaveCount(2);
    await expect(rows.nth(1)).toContainText("AFX-THREE");
    expect((await queue()).map((row) => row.id)).toEqual([before[0]?.id, before[2]?.id]);
    expect(hits()).toEqual(["APPROVE"]);
    await waiting();
    await page.screenshot({ path: info.outputPath("edited.png") });
    await page.reload();
    await expect(rows).toHaveCount(2);
    await expect(rows.nth(0)).toContainText("AFX-EDITED");
    await expect(rows.nth(1)).toContainText("AFX-THREE");
    await waiting();
    await allow.click();
    await expect
      .poll(hits, { timeout: 15_000 })
      .toEqual(["APPROVE", "decision:allow", "EDITED", "THREE"]);
    await expect(rows).toHaveCount(0);
    await expect(page.getByText("reply EDITED", { exact: true }).first()).toBeVisible();
    await expect(page.getByText("reply THREE", { exact: true }).first()).toBeVisible();
    await expect(page.getByText("reply TWO", { exact: true })).toHaveCount(0);
    expect(await queue()).toEqual([]);
    await expectTranscript(page, markers, ["AFX-EDITED", "AFX-THREE"]);
    await page.screenshot({ path: info.outputPath("delivered.png") });
    await page.reload();
    await expect(page.getByText("reply THREE", { exact: true }).first()).toBeVisible();
    await expectTranscript(page, markers, ["AFX-EDITED", "AFX-THREE"]);
    await expect(rows).toHaveCount(0);
    expect(hits()).toEqual(["APPROVE", "decision:allow", "EDITED", "THREE"]);
  } finally {
    await close();
  }
});

test("reload keeps the interrupted input but not the queued input that never ran", async ({
  page,
}, info) => {
  test.setTimeout(90_000);
  const { setup, api, model, url, hits, close } = await sessionFixture(page);
  try {
    const projectId = await setup();
    const { sessionId } = await api<{ sessionId: string }>("/sessions", {
      projectId,
      ...model,
      role: "worker",
      autonomy: "supervised",
      workKey: `e2e:drop-${Date.now()}`,
      purpose: "Verify queued interruption",
      input: { text: "AFX-LIVEHOLD" },
    });
    const path = `/sessions/${sessionId}`;
    await page.goto(url + path);
    await expect.poll(hits, { timeout: 10_000 }).toEqual(["LIVEHOLD"]);
    const transcript = page.getByTestId("transcript-scroll");
    const delivered = transcript.getByText("AFX-LIVEHOLD", { exact: true });
    const dropped = transcript.getByText("AFX-DROPPED", { exact: true });
    await expect(delivered).toBeVisible();
    expect((await send(page, "DROPPED")).sessionId).toBe(sessionId);
    const rows = page.getByTestId("queued-message");
    await expect(rows).toContainText("AFX-DROPPED");
    await expect(dropped).toHaveCount(0);
    await api(`${path}/interrupt`, {});
    await expect(rows).toHaveCount(0);
    await expect(delivered).toBeVisible();
    await expect(dropped).toHaveCount(0);
    await page.reload();
    await expect(delivered).toBeVisible();
    await expect(dropped).toHaveCount(0);
    await expect(rows).toHaveCount(0);
    const snapshot = await api<{
      turns: { status: string }[];
      items: { item: { kind: string; status: string; input?: { text: string } } }[];
    }>(`${path}/snapshot`);
    expect(snapshot.turns.map((t) => t.status)).toEqual(["interrupted", "interrupted"]);
    expect(
      snapshot.items
        .filter(({ item }) => item.kind === "user_message")
        .map(({ item }) => [item.input?.text, item.status]),
    ).toEqual([
      ["AFX-LIVEHOLD", "completed"],
      ["AFX-DROPPED", "cancelled"],
    ]);
    expect(hits()).toEqual(["LIVEHOLD"]);
    await page.screenshot({ path: info.outputPath("interrupted-reload.png") });
  } finally {
    await close();
  }
});

for (const role of ["PM", "HOME"]) {
  test(`${role} shows the next user message while the current turn is held`, async ({
    page,
  }, info) => {
    test.setTimeout(90_000);
    const { setup, url, api, hits, release, close } = await sessionFixture(page);
    try {
      const project = await setup();
      const held = `${role}HOLD`;
      const next = `${role}NEXT`;
      await page.goto(url + (role === "PM" ? `/projects/${project}/pm` : "/home"));
      const { sessionId } = await send(page, held);
      await expect.poll(hits, { timeout: 10_000 }).toEqual([held]);
      expect((await send(page, next)).sessionId).toBe(sessionId);
      const row = page.getByTestId("queued-message");
      await expect(row).toHaveCount(1);
      await expect(row).toContainText("Next");
      await expect(row).toContainText(`AFX-${next}`);
      const listed = await api<{ messages: { input: { text: string } }[] }>(
        `/sessions/${sessionId}/queue`,
      );
      expect(listed.messages.map((m) => m.input.text)).toEqual([`AFX-${next}`]);
      expect(hits()).toEqual([held]);
      await expectTranscript(page, [`AFX-${next}`], []);
      await page.screenshot({ path: info.outputPath("queued.png") });
      release();
      await expect.poll(hits, { timeout: 10_000 }).toEqual([held, next]);
      await expect(row).toHaveCount(0);
      await expect(page.getByText(`reply ${next}`, { exact: true }).first()).toBeVisible();
      await expectTranscript(page, [`AFX-${next}`], [`AFX-${next}`]);
    } finally {
      await close();
    }
  });
}

test("Home-bound queued PM turn hides Edit, rejects PATCH, and keeps Delete", async ({
  page,
}, info) => {
  test.setTimeout(90_000);
  const { setup, url, token, api, hits, release, close } = await sessionFixture(page);
  try {
    const project = await setup();
    await page.goto(`${url}/projects/${project}/pm`);
    const { sessionId } = await send(page, "BOUNDHOLD");
    await expect.poll(hits, { timeout: 10_000 }).toEqual(["BOUNDHOLD"]);

    const relayed = await api<{ kind: string; turn: { status: string; turnId: string } }>(
      "/orchestration/home/project-request",
      { content: "AFX-BOUNDNEXT", targetProjectId: project },
    );
    expect(relayed.kind).toBe("delivered");
    expect(relayed.turn.status).toBe("queued");

    const row = page.getByTestId("queued-message");
    await expect(row).toHaveCount(1);
    await expect(row).toContainText("AFX-BOUNDNEXT");
    await expect(row.getByRole("button", { name: "Edit" })).toHaveCount(0);
    await expect(row.getByRole("button", { name: "Delete" })).toHaveCount(1);
    await page.screenshot({ path: info.outputPath("home-bound-queued-light.png") });
    await page.evaluate(() => document.documentElement.classList.add("dark"));
    await page.screenshot({ path: info.outputPath("home-bound-queued-dark.png") });

    const listed = await api<{ messages: { id: string; editable?: boolean }[] }>(
      `/sessions/${sessionId}/queue`,
    );
    expect(listed.messages).toHaveLength(1);
    expect(listed.messages[0]?.editable).toBe(false);

    const patchRes = await page.request.fetch(
      `${url}/api/sessions/${sessionId}/queue/${listed.messages[0]?.id}`,
      {
        method: "PATCH",
        data: { text: "AFX-TAMPERED" },
        headers: { authorization: `Bearer ${token}` },
      },
    );
    expect(patchRes.status()).toBe(409);
    const patchBody = (await patchRes.json()) as { error?: { code?: string } };
    expect(patchBody.error?.code).toBe("bound_turn_immutable");

    release();
    await expect.poll(hits, { timeout: 10_000 }).toEqual(["BOUNDHOLD", "BOUNDNEXT"]);
    await expect(row).toHaveCount(0);
  } finally {
    await close();
  }
});

test("materialRef-bound queued message hides Edit while ordinary queued message stays editable", async ({
  page,
}, info) => {
  test.setTimeout(90_000);
  const { setup, url, token, repo, api, hits, release, close } = await sessionFixture(page);
  try {
    const project = await setup();
    mkdirSync(join(repo, "docs"), { recursive: true });
    writeFileSync(join(repo, "docs", "draft.md"), "# Draft\nSummary only\n");
    const matList = await api<{
      items: { materialId: string; relPath: string; sha256: string; kind: string }[];
    }>(`/projects/${project}/materials?limit=20`);
    const draft = matList.items.find((item) => item.relPath === "docs/draft.md");
    expect(draft).toBeTruthy();

    await page.goto(`${url}/projects/${project}/pm`);
    const { sessionId } = await send(page, "MATHOLD");
    await expect.poll(hits, { timeout: 10_000 }).toEqual(["MATHOLD"]);

    const matQueued = await api<{ status: string; turnId: string }>(
      `/sessions/${sessionId}/messages`,
      {
        content: "AFX-MATBOUND Summarize draft.md",
        materialRef: {
          id: draft?.materialId,
          projectId: project,
          sha256: draft?.sha256,
          kind: draft?.kind,
        },
      },
    );
    expect(matQueued.status).toBe("queued");
    await send(page, "MATNORMAL");

    const rows = page.getByTestId("queued-message");
    await expect(rows).toHaveCount(2);
    const boundRow = rows.nth(0);
    const normalRow = rows.nth(1);
    await expect(boundRow).toContainText("AFX-MATBOUND");
    await expect(boundRow.getByRole("button", { name: "Edit" })).toHaveCount(0);
    await expect(boundRow.getByRole("button", { name: "Delete" })).toHaveCount(1);
    await expect(normalRow).toContainText("AFX-MATNORMAL");
    await expect(normalRow.getByRole("button", { name: "Edit" })).toHaveCount(1);
    await expect(normalRow.getByRole("button", { name: "Delete" })).toHaveCount(1);
    await page.screenshot({ path: info.outputPath("material-bound-queued-light.png") });
    await page.evaluate(() => document.documentElement.classList.add("dark"));
    await page.screenshot({ path: info.outputPath("material-bound-queued-dark.png") });

    const patchRes = await page.request.fetch(
      `${url}/api/sessions/${sessionId}/queue/turn-${matQueued.turnId}`,
      {
        method: "PATCH",
        data: { text: "AFX-MATTAMPERED Review PR" },
        headers: { authorization: `Bearer ${token}` },
      },
    );
    expect(patchRes.status()).toBe(409);
    const patchBody = (await patchRes.json()) as { error?: { code?: string } };
    expect(patchBody.error?.code).toBe("bound_turn_immutable");

    release();
    await expect.poll(hits, { timeout: 10_000 }).toEqual(["MATHOLD", "MATBOUND", "MATNORMAL"]);
    await expect(rows).toHaveCount(0);
  } finally {
    await close();
  }
});
