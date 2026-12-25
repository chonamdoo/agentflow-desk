import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

function fakeProvider(base: string, env: NodeJS.ProcessEnv) {
  const bin = join(base, "work-key-bin");
  mkdirSync(bin);
  const script = join(bin, "provider.mjs");
  writeFileSync(
    script,
    `import { createInterface } from "node:readline";
import { appendFileSync } from "node:fs";
import { join } from "node:path";
const args = process.argv.slice(2);
const out = (v) => console.log(JSON.stringify(v));
if (args.includes("--version")) { console.log("claude 2.1.300"); process.exit(0); }
if (args[0] === "auth") { out({loggedIn:true,authMethod:"oauth",email:"fixture@example.test"}); process.exit(0); }
const input = createInterface({input:process.stdin})[Symbol.asyncIterator]();
const {value=""} = await Promise.race([input.next(),new Promise(resolve => setTimeout(() => resolve({}), 500))]);
const prompt = value + args.join(" ");
const trace = (name) => appendFileSync(join(import.meta.dirname, "details"), name + "\\n");
trace((prompt.includes("WORK-KEY-HOLD") ? "hold" : "") + (prompt.includes("Duplicate from the API") ? "duplicate" : "") || "other");
if (prompt.includes("Duplicate from the API")) appendFileSync(join(import.meta.dirname, "forced"), "1");
if (prompt.includes("WORK-KEY-HOLD")) {
  const id = "hold-" + process.pid;
  out({type:"control_request",request_id:id,request:{subtype:"can_use_tool",tool_name:"Bash",input:{command:"echo fixture"}}});
  for await (const line of input) {
    const msg = JSON.parse(line);
    if (msg.type==="control_response" && msg.response?.request_id===id) {
      trace("decision:" + msg.response?.response?.behavior);
      break;
    }
  }
}
out({type:"assistant",message:{id:"work-"+process.pid,role:"assistant",model:"${discoveredModel}",content:[{type:"text",text:"fixture done"}]}});
out({type:"result",subtype:"success",session_id:"work-"+process.pid,result:"fixture done"});
process.exit(0);
`,
  );
  const cli = join(bin, "claude");
  writeFileSync(cli, `#!/bin/sh\nexec "${process.execPath}" "${script}" "$@"\n`, { mode: 0o755 });
  return {
    ...withClaudeDiscovery(base, env),
    AFDESK_TEST_PROVIDER_BIN: cli,
    PATH: `${bin}:${env.PATH}`,
  };
}

test("a held work key blocks a duplicate, skips inline and forces once from inbox", async ({
  page,
}) => {
  test.setTimeout(65_000);
  const waitingWorkspaceSignals: number[] = [];
  page.on("websocket", (socket) => {
    socket.on("framereceived", ({ payload }) => {
      if (payload.toString().includes("waiting_workspace")) {
        waitingWorkspaceSignals.push(Date.now());
      }
    });
  });
  const server = await startE2eServer({ pinPath: true, env: fakeProvider });
  const marker = join(server.home, "..", "work-key-bin", "forced");
  const journal = join(server.home, "..", "work-key-bin", "details");
  const markers = () => {
    if (!existsSync(journal)) return [];
    return readFileSync(journal, "utf8")
      .trim()
      .split("\n")
      .filter((entry) => entry && entry !== "other");
  };
  const launches = () => (existsSync(marker) ? readFileSync(marker, "utf8").length : 0);
  const api = (path: string, data?: unknown, method = data ? "POST" : "GET") =>
    page.request.fetch(`${server.url}/api${path}`, {
      method,
      headers: { authorization: `Bearer ${server.token}` },
      data,
    });
  const model = { provider: "claude", model: discoveredModel };
  try {
    const settings = await api(
      "/settings",
      {
        appearance: { language: "en" },
        providers: { allowlist: [{ ...model, account: "default" }], agent: model, pm: model },
      },
      "PATCH",
    );
    expect(settings.status()).toBe(200);
    await page.goto(server.launchUrl);
    await expect(page.getByTestId("setup-checklist")).toBeVisible();
    await expect(page.getByTestId("setup-checklist").getByText("Checking…")).toHaveCount(0);
    expect((await api("/setup/complete", {})).ok()).toBeTruthy();
    const project = await api("/projects", { source: { type: "local", path: server.repo } });
    expect(project.status()).toBe(201);
    const projectId: string = (await project.json()).project.id;
    const workKey = "task:held-key";
    const start = { ...model, projectId, role: "worker", autonomy: "supervised", workKey };
    const first = await api("/sessions", {
      ...start,
      purpose: "Hold the work key",
      input: { text: "WORK-KEY-HOLD" },
    });
    expect(first.status()).toBe(201);
    const { sessionId } = await first.json();
    const pending = async () => {
      const response = await api(`/sessions/${sessionId}/tool-approvals`);
      expect(response.status()).toBe(200);
      return (await response.json()).approvals.filter(
        (row: { status: string }) => row.status === "pending",
      ).length;
    };
    await expect.poll(pending, { timeout: 10_000 }).toBe(1);

    await page.goto(`${server.url}/projects/${projectId}/new`);
    const draft = page.getByTestId("new-session");
    await draft.getByRole("button", { name: "Session options" }).click();
    await page.getByLabel(/Work key/).fill(workKey);
    await page.keyboard.press("Escape");
    await expect(draft.getByTestId("work-key-chip")).toHaveText(workKey);
    const input = draft.getByLabel("Message", { exact: true });
    await input.fill("Do the same thing again");
    await expect(draft.locator("[data-composer-submit]")).toBeEnabled();
    await input.press("Enter");
    const inline = draft.getByTestId("conflict-card");
    await expect(inline).toContainText("Hold the work key");
    await expect(inline.getByRole("button", { name: "Wait" })).toBeDisabled();
    await expect(inline.getByRole("button", { name: "Join" })).toBeDisabled();
    await expect(inline.getByRole("button", { name: "Skip" })).toBeEnabled();
    await expect(inline.getByRole("button", { name: /Force/ })).toBeEnabled();
    await expect(inline).toContainText("This server does not support Wait, Join for this request.");
    await inline.getByRole("button", { name: /Skip/ }).click();
    await expect(page.getByText("Skipped", { exact: true })).toBeVisible();
    await expect(page).toHaveURL(new RegExp(`/projects/${projectId}$`));
    const list = async (query = `projectId=${encodeURIComponent(projectId)}`) => {
      const response = await api(query ? `/conflicts?${query}` : "/conflicts");
      expect(response.status()).toBe(200);
      return response.json();
    };
    expect(await list()).toEqual({ conflicts: [] });
    const previous = await api("/sessions", { ...start, input: { text: "Original request" } });
    expect(previous.status()).toBe(409);
    const replacesConflict = (await previous.json()).conflictId;
    expect(replacesConflict).toBeTruthy();
    const duplicate = { ...start, input: { text: "Duplicate from the API" }, replacesConflict };
    const responses = await Promise.all([api("/sessions", duplicate), api("/sessions", duplicate)]);
    expect(responses.map((r) => r.status())).toEqual([409, 409]);
    const blocked = await responses[0].json();
    expect(blocked.status).toBe("conflict");
    expect(blocked.conflictId).toBeTruthy();
    expect(blocked.conflictId).not.toBe(replacesConflict);
    const history = await list(`projectId=${encodeURIComponent(projectId)}&status=dismissed`);
    expect(history).toMatchObject({ conflicts: [{ id: replacesConflict, status: "dismissed" }] });
    expect(blocked.existing.map((s: { id: string }) => s.id)).toEqual([sessionId]);
    expect((await responses[1].json()).conflictId).toBe(blocked.conflictId);
    const resolve = `/conflicts/${blocked.conflictId}/resolve`;
    expect((await api(resolve, { resolution: "force", reason: " " })).status()).toBe(400);
    expect((await api(resolve, { resolution: "wait" })).status()).toBe(409);
    expect((await api(resolve, { resolution: "join", sessionId })).status()).toBe(409);
    const force = { resolution: "force", reason: "Needed a second run" };
    for (const altered of [
      { ...duplicate, workKey: "task:other" },
      { ...duplicate, projectId: "other" },
      { ...duplicate, role: "pm" },
      { ...duplicate, autonomy: "full" },
      { ...duplicate, input: { text: "" } },
      { ...duplicate, startedBy: { kind: "orchestrator" } },
    ]) {
      expect((await api(resolve, { ...force, start: altered })).status()).toBe(409);
    }
    const open = { conflicts: [{ id: blocked.conflictId, status: "open" }] };
    expect(await list()).toMatchObject(open);
    expect(await list("")).toMatchObject(open);
    expect(await list("projectId=other")).toEqual({ conflicts: [] });
    expect(launches()).toBe(0);
    await page.goto(`${server.url}/inbox`);
    const card = page.getByTestId("conflict-card").filter({ hasText: workKey });
    await expect(card).toBeVisible();
    const toKo = await api("/settings", { appearance: { language: "ko" } }, "PATCH");
    expect(toKo.status()).toBe(200);
    await expect(card).toContainText("이미 진행 중입니다");
    await expect(card.getByRole("button", { name: "기다리기" })).toBeVisible();
    await expect(card.getByRole("button", { name: "합치기" })).toBeVisible();
    await expect(card.getByRole("button", { name: "건너뛰기" })).toBeVisible();
    await expect(card.getByRole("button", { name: /강제 시작/ })).toBeVisible();
    await card.getByRole("button", { name: /강제 시작/ }).click();
    await expect(
      card.getByPlaceholder("중복으로 시작하는 까닭을 적어 주세요 (기록됨)"),
    ).toBeVisible();
    await expect(card.getByLabel("그대로 시작하는 까닭")).toBeVisible();
    await expect(card.getByRole("button", { name: "그대로 시작" })).toBeVisible();
    await expect(card.getByRole("button", { name: "취소" })).toBeVisible();
    const toEn = await api("/settings", { appearance: { language: "en" } }, "PATCH");
    expect(toEn.status()).toBe(200);
    await expect(card.getByLabel("Reason to start anyway")).toBeVisible();
    await card.getByLabel("Reason to start anyway").fill(force.reason);
    const answer = page.waitForResponse(
      (r) => r.url().endsWith(resolve) && r.request().method() === "POST",
    );
    await card.getByRole("button", { name: "Start anyway" }).click();
    const result = await (await answer).json();
    expect(result.conflict.resolution).toEqual(force);
    expect(result.result.status).toBe("started");
    expect(result.result.sessionId).not.toBe(sessionId);
    await expect(page).toHaveURL(new RegExp(`/sessions/${result.result.sessionId}$`));
    expect(await list()).toEqual({ conflicts: [] });
    expect((await (await api(resolve, force)).json()).result).toEqual(result.result);
    const forcedId: string = result.result.sessionId;
    const statuses = async (sid: string) => {
      const response = await api(`/sessions/${sid}/snapshot`);
      expect(response.status()).toBe(200);
      const snapshot = await response.json();
      return snapshot.turns.map((turn: { status: string }) => turn.status);
    };
    await expect.poll(() => waitingWorkspaceSignals.length).toBeGreaterThan(0);
    await expect.poll(async () => statuses(forcedId)).toEqual(["running"]);
    expect(await pending()).toBe(1);
    expect(launches()).toBe(0);
    expect(markers()).toEqual(["hold"]);
    await page.goto(`${server.url}/sessions/${sessionId}`);
    const allow = page.getByTestId("approval-allow-once-btn");
    await expect(allow).toBeEnabled();
    expect(await pending()).toBe(1);
    expect(await statuses(forcedId)).toEqual(["running"]);
    expect(launches()).toBe(0);
    await allow.click();
    await expect.poll(async () => statuses(sessionId)).toEqual(["completed"]);
    await expect.poll(launches).toBe(1);
    await expect.poll(async () => statuses(forcedId)).toEqual(["completed"]);
    expect(markers()).toEqual(["hold", "decision:allow", "duplicate"]);
    await page.goto(`${server.url}/sessions/${forcedId}`);
    await expect(page.getByText("fixture done", { exact: true }).first()).toBeVisible();
    await expect
      .poll(async () => (await api(`/sessions/${forcedId}/snapshot`)).text())
      .toContain("fixture done");
    expect(await pending()).toBe(0);
    await page.goto("about:blank");
    await server.restart();
    expect((await (await api(resolve, force)).json()).result).toEqual(result.result);
    expect((await api(resolve, { resolution: "skip" })).status()).toBe(409);
    expect(await list()).toEqual({ conflicts: [] });
    expect(await statuses(forcedId)).toEqual(["completed"]);
    expect(launches()).toBe(1);
    expect(markers()).toEqual(["hold", "decision:allow", "duplicate"]);
  } finally {
    await server.stop();
  }
});
