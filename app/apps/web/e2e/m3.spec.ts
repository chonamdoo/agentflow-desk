import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import {
  ArchivedSessionsPage,
  SessionSnapshot,
  Snapshot,
  UiServerMessage,
} from "@codeden/contracts";
import { expect, type Page, test, type WebSocket } from "@playwright/test";
import { startE2eServer } from "./support/server";

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

async function apiAt<T>(
  page: Page,
  baseUrl: string,
  token: string,
  method: string,
  path: string,
  body?: unknown,
): Promise<T> {
  const res = await page.request.fetch(`${baseUrl}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${token}` },
    data: body,
  });
  const json = (await res.json().catch(() => null)) as T;
  expect(res.status(), `${method} ${path}: ${JSON.stringify(json)}`).toBeLessThan(300);
  return json;
}

async function api<T>(page: Page, method: string, path: string, body?: unknown): Promise<T> {
  return apiAt<T>(page, env("CODEDEN_E2E_URL"), env("CODEDEN_E2E_TOKEN"), method, path, body);
}

/** The demo repo's project (created by an earlier spec, or here). */
async function projectId(page: Page): Promise<string> {
  const repo = env("CODEDEN_E2E_REPO");
  const snap = await api<{ projects: { id: string; path: string }[] }>(page, "GET", "/snapshot");
  const norm = (p: string) => p.replaceAll("\\", "/").toLowerCase();
  const found = snap.projects.find((p) => norm(p.path) === norm(repo));
  if (found) return found.id;
  const created = await api<{ project: { id: string } }>(page, "POST", "/projects", {
    source: { type: "local", path: repo },
  });
  return created.project.id;
}

type Item = { automation: { id: string; templateId: string | null; name: string } };

async function automationFor(page: Page, project: string, templateId: string): Promise<Item> {
  const list = await api<{ automations: Item[] }>(page, "GET", `/automations?projectId=${project}`);
  const found = list.automations.find((i) => i.automation.templateId === templateId);
  if (!found) throw new Error(`no ${templateId} automation in the project`);
  return found;
}

async function setupAutomations(page: Page) {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await api(page, "POST", "/setup/complete", {});
  await api(page, "PATCH", "/settings", {
    appearance: { language: "en" },
    automations: { enabled: true },
  });
}

function escapeRegex(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

test("a template added on a project runs now on a supported provider stub and shows in history", async ({
  page,
}, testInfo) => {
  const calls = testInfo.outputPath("m3-provider-calls.txt");
  writeFileSync(calls, "");
  const server = await startE2eServer({
    legacyFixture: true,
    env: (base, serverEnv) => {
      const { AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: _, ...baseEnv } = serverEnv;
      const bin = join(base, "m3-provider-stub");
      writeFileSync(
        bin,
        `#!/bin/sh
if [ "$1" = app-server ]; then
  while IFS= read -r line; do
    case "$line" in
      *'"method":"initialize"'*) echo '{"id":1,"result":{}}' ;;
      *'"method":"model/list"'*) echo '{"id":2,"result":{"data":[{"model":"gpt-5.4","displayName":"GPT-5.4"},{"model":"gpt-5.5","displayName":"GPT-5.5","isDefault":true}]}}'; exit 0 ;;
    esac
  done
  exit 0
fi
printf 'ARGS:%s\\n' "$*" >> '${calls.replaceAll("'", "'\\''")}'
while [ "$#" -gt 0 ] && [ "$1" != exec ]; do shift; done
if [ "$#" -gt 0 ]; then
  model=""
  while [ "$#" -gt 0 ]; do
    if [ "$1" = "-m" ] || [ "$1" = "--model" ]; then
      model="$2"
      break
    fi
    shift
  done
  printf 'EXEC:%s:%s\\n' "$PWD" "$model" >> '${calls.replaceAll("'", "'\\''")}'
  printf '%s\\n' '{"type":"thread.started","thread_id":"m3-stub-'"$$"'"}' '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"confirmed-automation-'"$model"'"}}' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
fi
`,
        { mode: 0o755 },
      );
      return { ...baseEnv, AFDESK_TEST_PROVIDER_BIN: bin, AFDESK_TEST_DISCOVERY_BIN_CODEX: bin };
    },
  });

  try {
    const base = server.url;
    const req = <T>(method: string, path: string, body?: unknown) =>
      apiAt<T>(page, base, server.token, method, path, body);

    await page.goto(server.launchUrl);
    await req("POST", "/setup/complete", {});
    await req("PATCH", "/settings", {
      appearance: { language: "en" },
      automations: { enabled: true },
    });

    const created = await req<{ project: { id: string } }>("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const project = created.project.id;

    const codexProvider = async () => {
      const snap = await req<{
        runner: {
          providers: Array<{
            id: string;
            displayName: string;
            models: Array<{ id: string; label: string }>;
            capabilities: { discoveryStatus: string };
          }>;
        };
      }>("GET", "/snapshot");
      return snap.runner.providers.find((p) => p.id === "codex");
    };
    await expect
      .poll(async () => (await codexProvider())?.capabilities.discoveryStatus, { timeout: 20_000 })
      .toBe("live");
    const codex = await codexProvider();
    const targetModel = codex?.models[0];
    if (!codex || !targetModel) {
      throw new Error("codex provider with models is required for m3 E2E");
    }
    await req("PATCH", "/settings", {
      providers: {
        allowlist: [{ provider: "codex", model: targetModel.id, account: "default" }],
      },
    });

    await test.step("add the refactor sweep from the templates gallery, enabled", async () => {
      await page.goto(`${base}/projects/${project}/automations?tab=templates`);
      const card = page.locator('[data-template="refactor-sweep"]');
      await expect(card).toBeVisible();
      await card.getByRole("button", { name: "Add and enable" }).click();
      await expect(card.getByText("In this project")).toBeVisible();
    });

    await test.step("the automations list shows it on, with a human schedule", async () => {
      await page.getByRole("tab", { name: "Automations" }).click();
      const row = page.getByTestId("automation-row").filter({ hasText: "Refactor sweep" });
      await expect(row).toBeVisible();
      await expect(row.getByRole("switch", { name: "Enable Refactor sweep" })).toBeChecked();
      await expect(row).toContainText("Every Saturday at 03:00");
      await row.getByRole("link", { name: "Refactor sweep" }).click();
    });

    await test.step("pick a supported provider and model via model-picker and a manual trigger, then save", async () => {
      const editor = page.getByTestId("automation-editor");
      await expect(editor.getByTestId("cron-preview")).toContainText("Next:");
      await editor.getByRole("button", { name: /Only when I run it/, pressed: false }).click();
      const pickerTrigger = editor.getByRole("button", { name: /^Provider and model/ });
      await pickerTrigger.click();
      const picker = page.getByTestId("model-picker");
      await expect(picker).toBeVisible();
      await picker
        .getByRole("button", { name: new RegExp(`^${escapeRegex(codex.displayName)}`, "i") })
        .click();
      await picker
        .getByRole("option", { name: new RegExp(escapeRegex(targetModel.label)) })
        .first()
        .click();
      if (await picker.isVisible()) {
        await page.keyboard.press("Escape");
      }
      await expect(picker).toBeHidden();
      await expect(pickerTrigger).toContainText(
        new RegExp(`${escapeRegex(codex.displayName)}|${escapeRegex(targetModel.label)}`, "i"),
      );
      await page.getByRole("button", { name: "Save" }).click();
      await expect(page.getByText("Automation saved")).toBeVisible();
      await expect(page.getByRole("button", { name: "Save" })).toBeDisabled();
    });

    await test.step("run now: the isolated stub executes and the run links to its session", async () => {
      const schedule = page.getByTestId("schedule-card");
      const runRespPromise = page.waitForResponse(
        (res) =>
          res.request().method() === "POST" &&
          /\/api\/automations\/[^/]+\/run$/.test(new URL(res.url()).pathname),
      );
      await schedule.getByRole("button", { name: "Run now" }).click();
      const runResp = await runRespPromise;
      const runBody = await runResp.text();
      expect(runResp.status(), `POST /automations/:id/run body=${runBody}`).toBe(200);
      await expect(page.getByText("Run started")).toBeVisible();
      const run = page.getByTestId("run-row").first();
      await expect(run).toBeVisible();
      const link = run.getByTestId("run-session-link");
      await expect(link).toBeVisible();
      await expect(run).toHaveAttribute("data-status", /running|completed/);
      await link.click();
      await expect(page).toHaveURL(/\/sessions\/[^/]+$/);
      const sessionId = new URL(page.url()).pathname.split("/").at(-1);
      expect(sessionId).toBeTruthy();
      const detail = await req<{ session: { provider: string; model: string | null } }>(
        "GET",
        `/sessions/${sessionId}`,
      );
      expect(detail.session).toMatchObject({
        provider: "codex",
        model: targetModel.id,
      });
      await expect.poll(() => readFileSync(calls, "utf8"), { timeout: 15_000 }).toContain(`EXEC:`);
      await expect.poll(() => readFileSync(calls, "utf8")).toContain(targetModel.id);
      await expect
        .poll(
          async () => {
            const afterCalls = await req<{
              session: { status: string; provider: string; model: string | null };
              turns: Array<{ status: string; error?: unknown }>;
              items: Array<{ item: { kind: string; text?: string } }>;
            }>("GET", `/sessions/${sessionId}`);
            return { ...afterCalls, items: JSON.stringify(afterCalls.items) };
          },
          { timeout: 15_000 },
        )
        .toEqual(
          expect.objectContaining({
            items: expect.stringContaining(`confirmed-automation-${targetModel.id}`),
          }),
        );
      await expect(
        page.getByText(`confirmed-automation-${targetModel.id}`, { exact: true }).first(),
      ).toBeVisible({ timeout: 15_000 });
    });

    await test.step("the run completes when its session goes idle", async () => {
      await page.goto(`${base}/projects/${project}/automations?tab=runs`);
      const run = page.getByTestId("run-row").filter({ hasText: "Refactor sweep" }).first();
      await expect(run).toHaveAttribute("data-status", "completed", { timeout: 30_000 });
    });
  } finally {
    await server.stop();
  }
});

test("skip the next scheduled run from Now / Next, and see PM skips live", async ({ page }) => {
  await setupAutomations(page);
  const project = await projectId(page);
  const base = env("CODEDEN_E2E_URL");

  await test.step("enable the starter set from the templates gallery with local suitability", async () => {
    await page.goto(`${base}/projects/${project}/automations?tab=templates`);
    await page.getByRole("button", { name: "Enable starter set" }).click();
    await expect(page.getByText(/Starter set on: \d+ automations/)).toBeVisible();
  });

  const list = await api<{ automations: Item[] }>(page, "GET", `/automations?projectId=${project}`);
  expect(list.automations.some((i) => i.automation.templateId === "issue-triage")).toBe(false);
  const audit = await automationFor(page, project, "security-audit");
  const deps = await automationFor(page, project, "dependency-updates");
  for (const item of [audit, deps]) {
    await api(page, "POST", `/automations/${item.automation.id}/enable`, {});
  }

  await page.goto(`${base}/projects/${project}`);
  await page.getByTestId("project-tab-work").click();
  const next = page.getByTestId("next-runs");

  await test.step("the upcoming runs come from the scheduler", async () => {
    await expect(next.getByTestId("next-run").filter({ hasText: "Security audit" })).toHaveCount(1);
    await expect(
      next.getByTestId("next-run").filter({ hasText: "Dependency updates" }),
    ).toHaveCount(1);
  });

  await test.step("skip one inline: it is marked skipped and the following run is listed", async () => {
    await next.getByRole("button", { name: "Skip the next Security audit run" }).click();
    await expect(page.getByText(/Skipped the .* run/)).toBeVisible();
    const rows = next.getByTestId("next-run").filter({ hasText: "Security audit" });
    await expect(rows).toHaveCount(2);
    await expect(rows.first()).toHaveAttribute("data-skipped", "true");
    await expect(rows.first()).toContainText("Skipped");
  });

  await test.step("a skip made elsewhere (the PM, the API) shows up without a reload", async () => {
    await api(page, "POST", `/automations/${deps.automation.id}/skip-next`, { projectId: project });
    const rows = next.getByTestId("next-run").filter({ hasText: "Dependency updates" });
    await expect(rows.first()).toHaveAttribute("data-skipped", "true");
  });

  for (const item of [audit, deps]) {
    await api(page, "POST", `/automations/${item.automation.id}/disable`, {});
  }
});

function installCountingProvider(base: string) {
  const bin = join(base, "automation-provider.mjs");
  const calls = join(base, "calls");
  writeFileSync(calls, "");
  writeFileSync(
    bin,
    `#!${process.execPath}
import { appendFileSync, readFileSync } from "node:fs";
import { createInterface } from "node:readline";
const calls = ${JSON.stringify(calls)};
const emit = (frame) => console.log(JSON.stringify(frame));
function reply(provider) {
  appendFileSync(calls, provider + "\\n");
  return "C45 reply " + readFileSync(calls, "utf8").trim().split("\\n").length;
}
if (process.argv.includes("acp")) {
  for await (const line of createInterface({ input: process.stdin })) {
    const { id, method, params } = JSON.parse(line);
    if (id == null) continue;
    let result = {};
    if (method === "initialize") result = { protocolVersion: 1, agentCapabilities: { mcpCapabilities: { http: true } } };
    if (method === "session/new") result = { sessionId: "agy-" + process.pid };
    if (method === "session/prompt") {
      emit({ jsonrpc: "2.0", method: "session/update", params: {
        sessionId: params.sessionId, update: { sessionUpdate: "agent_message_chunk",
          content: { type: "text", text: reply("agy") } } } });
      result = { stopReason: "end_turn" };
    }
    emit({ jsonrpc: "2.0", id, result });
    if (method === "session/close") break;
  }
} else if (process.argv.includes("exec")) {
  emit({ type: "thread.started", thread_id: "thread-" + process.pid });
  emit({ type: "item.completed", item: { type: "agent_message", id: "item-" + process.pid, text: reply("codex") } });
  emit({ type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } });
} else if (process.argv.includes("-p") || process.argv.includes("--print")) {
  emit({ type: "result", subtype: "success", session_id: "session-" + process.pid, result: reply("claude") });
}
`,
    { mode: 0o755 },
  );
  return bin;
}

function installFailingDiscovery(base: string) {
  const bin = join(base, "model-discovery");
  writeFileSync(bin, "#!/bin/sh\nexit 1\n", { mode: 0o755 });
  return bin;
}

async function backgroundRecordsDone(baseUrl: string, ticket: string, sessionId: string) {
  const waiting = new Set(["claude models", "codex models", "first request"]);
  const socket = new globalThis.WebSocket(
    `${baseUrl.replace(/^http/, "ws")}/ws?ticket=${encodeURIComponent(ticket)}`,
  );
  let timer: NodeJS.Timeout | undefined;
  try {
    await new Promise<void>((resolve, reject) => {
      timer = setTimeout(
        () => reject(new Error(`events never arrived: ${[...waiting].join(", ")}`)),
        20_000,
      );
      socket.onerror = () => reject(new Error("events socket failed"));
      socket.onopen = () => socket.send(JSON.stringify({ type: "subscribe", fromSeq: 0 }));
      socket.onmessage = ({ data }) => {
        const message = JSON.parse(String(data));
        if (message.type !== "events") return;
        for (const event of message.events) {
          if (event.type === "providers.updated") {
            waiting.delete(`${event.payload.provider} models`);
          }
          if (event.type === "provider.model_telemetry" && event.sessionId === sessionId) {
            waiting.delete("first request");
          }
        }
        if (waiting.size === 0) resolve();
      };
    });
  } finally {
    clearTimeout(timer);
    socket.close();
  }
}

for (const hasTouch of [false, true]) {
  test.describe(`C45 ${hasTouch ? "touch" : "wide"}`, () => {
    test.use({
      hasTouch,
      viewport: hasTouch ? { width: 390, height: 844 } : { width: 1440, height: 900 },
    });

    for (const provider of ["claude", "codex", "agy"]) {
      test(`${provider}: a manual worker preserves the open session, archived worker view, and role guards`, async ({
        page,
        request: unauthenticated,
      }) => {
        const server = await startE2eServer({
          pinPath: true,
          env: (base, serverEnv) => {
            const { AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: _, ...inherited } = serverEnv;
            const discovery = installFailingDiscovery(base);
            return {
              ...inherited,
              AFDESK_TEST_PROVIDER_BIN: installCountingProvider(base),
              AFDESK_TEST_DISCOVERY_BIN_CLAUDE: discovery,
              AFDESK_TEST_DISCOVERY_BIN_CODEX: discovery,
            };
          },
        });
        try {
          const headers = { authorization: `Bearer ${server.token}` };
          const request = async (method: string, path: string, data?: unknown) => {
            const response = await page.request.fetch(`${server.url}/api${path}`, {
              method,
              headers,
              data,
            });
            expect(response.ok(), `${method} ${path}: ${response.status()}`).toBe(true);
            return response;
          };
          const errors: string[] = [];
          page.on("pageerror", (error) => errors.push(error.message));
          await page.goto(server.launchUrl);
          await request("POST", "/setup/complete", {});
          await request("PATCH", "/settings", { automations: { enabled: true } });
          const project = await request("POST", "/projects", {
            source: { type: "local", path: server.repo },
          });
          const projectId = (await project.json()).project.id;
          if (provider === "agy") {
            const readOnly = await page.request.post(`${server.url}/api/sessions`, {
              headers,
              data: { projectId, provider, role: "pm", input: { text: "Read-only request" } },
            });
            expect(readOnly.status()).toBe(503);
            expect((await readOnly.json()).error.code).toBe("capability_unavailable");
          }
          for (const badRole of ["unknown", "explorer"]) {
            const rejectedCreate = await page.request.post(`${server.url}/api/sessions`, {
              headers,
              data: { projectId, provider, role: badRole, title: "Rejected Role" },
            });
            expect(rejectedCreate.status()).toBe(400);
            expect((await rejectedCreate.json()).error.code).toBe("invalid_session_role");
          }
          const start = await request("POST", "/sessions", {
            projectId,
            provider,
            role: "agent",
            title: "C45 Primary Session",
            purpose: "C45 conversation",
            input: { text: "First request" },
          });
          const { sessionId } = await start.json();
          await request("GET", "/snapshot");
          const { ticket } = await (await request("POST", "/auth/ws-ticket", {})).json();
          await backgroundRecordsDone(server.url, ticket, sessionId);
          const beforeRejectedPatch = Snapshot.parse(
            await (await request("GET", "/snapshot")).json(),
          );
          const rejectedPatch = await page.request.patch(
            `${server.url}/api/sessions/${sessionId}`,
            {
              headers,
              data: { role: "unknown", title: "Should Not Mutate" },
            },
          );
          expect(rejectedPatch.status()).toBe(400);
          expect((await rejectedPatch.json()).error.code).toBe("invalid_session_role");
          const afterRejectedPatch = Snapshot.parse(
            await (await request("GET", "/snapshot")).json(),
          );
          expect(afterRejectedPatch.seq).toBe(beforeRejectedPatch.seq);
          expect(afterRejectedPatch.sessions.find((s) => s.id === sessionId)?.title).toBe(
            "C45 Primary Session",
          );

          const url = `${server.url}/sessions/${sessionId}`;
          const subscriptions = new Set<WebSocket>();
          let updatedSeq = 0;
          let documentId = 0;
          page.on("websocket", (socket) => {
            if (new URL(socket.url()).pathname !== "/ws") return;
            const openedIn = documentId;
            socket.on("close", () => subscriptions.delete(socket));
            socket.on("framesent", ({ payload }) => {
              const frame = JSON.parse(payload.toString());
              if (frame.type === "subscribe" && frame.agentEvents === false) {
                subscriptions.add(socket);
              }
              if (frame.type === "unsubscribe") subscriptions.delete(socket);
            });
            socket.on("framereceived", ({ payload }) => {
              if (openedIn !== documentId || !subscriptions.has(socket)) return;
              const message = UiServerMessage.safeParse(JSON.parse(payload.toString()));
              if (!message.success || message.data.type !== "events") return;
              for (const event of message.data.events) {
                if (event.sessionId === sessionId && event.type === "session.updated") {
                  updatedSeq = Math.max(updatedSeq, event.seq);
                }
              }
            });
          });
          await page.goto(url);
          const thread = page.locator("[data-retained-transcripts]");
          const first = thread.getByText("C45 reply 1", { exact: true });
          await expect(first).toBeVisible();
          await expect.poll(() => subscriptions.size).toBeGreaterThan(0);
          const before = Snapshot.parse(await (await request("GET", "/snapshot")).json());
          expect(before.sessions.filter((s) => s.role === "worker")).toHaveLength(0);

          const created = await request("POST", "/automations", {
            name: "C45 manual",
            trigger: { type: "manual" },
            enabled: true,
            action: { type: "start_session", provider, prompt: "Check the project" },
            target: { type: "project", projectId },
          });
          expect(created.status()).toBe(201);
          const { id } = await created.json();
          const denied = await unauthenticated.post(`${server.url}/api/automations/${id}/run`, {
            data: { projectId },
          });
          expect(denied.status()).toBe(401);
          const calls = join(server.home, "..", "calls");
          expect(readFileSync(calls, "utf8").trim().split("\n")).toEqual([provider]);
          const run = await request("POST", `/automations/${id}/run`, { projectId });
          expect(run.status()).toBe(200);
          const { sessionId: workerId } = await run.json();
          await expect
            .poll(async () => {
              const response = await request("GET", `/sessions/${workerId}/snapshot`);
              return SessionSnapshot.parse(await response.json()).session.status;
            })
            .toMatch(/^(idle|completed)$/);
          await expect(first).toBeVisible();

          expect(readFileSync(calls, "utf8").trim().split("\n")).toEqual([provider, provider]);
          const originalSockets = new Set(subscriptions);
          await page.goto("about:blank");
          documentId++;
          const loading = page.waitForResponse(`${server.url}/api/snapshot`);
          await page.goto(url);
          const snapshot = await loading;
          expect(snapshot.status()).toBe(200);
          const decoded = Snapshot.parse(await snapshot.json());
          expect(decoded.automations).toEqual([
            expect.objectContaining({ id, source: "database" }),
          ]);
          expect(decoded.scheduled).toEqual([]);
          expect(decoded.sessions.filter((s) => s.role === "worker")).toEqual([
            expect.objectContaining({ id: workerId, provider }),
          ]);
          await expect(first).toBeVisible();
          await expect
            .poll(() => [...subscriptions].some((socket) => !originalSockets.has(socket)))
            .toBe(true);
          await request("POST", `/sessions/${sessionId}/messages`, {
            input: { text: "Follow-up request" },
          });
          await expect.poll(() => updatedSeq).toBeGreaterThan(decoded.seq);
          const reply = thread.getByText("C45 reply 3", { exact: true });
          await expect(reply).toBeVisible();
          await expect(first).toHaveCount(1);
          await page.context().setOffline(true);
          try {
            await expect(first).toHaveCount(1);
            await expect(reply).toHaveCount(1);
          } finally {
            await page.context().setOffline(false);
          }
          await page.reload();
          await expect(first).toHaveCount(1);
          await expect(reply).toHaveCount(1);
          await expect
            .poll(async () => {
              const final = await request("GET", `/sessions/${sessionId}/snapshot`);
              const transcript = SessionSnapshot.parse(await final.json());
              return transcript.turns.map((turn) => turn.status);
            })
            .toEqual(["completed", "completed"]);

          await page.goto(`${server.url}/sessions/${workerId}`);
          await expect(page.locator('header [data-role="worker"]')).toBeVisible();
          await expect(thread.getByText("C45 reply 2", { exact: true })).toBeVisible();
          await expect(page.getByTestId("read-only-badge")).toHaveCount(0);

          const badSearchRole = await page.request.get(
            `${server.url}/api/search/transcripts?q=C45&role=worker`,
            { headers },
          );
          expect(badSearchRole.status()).toBe(400);

          await request("POST", `/sessions/${workerId}/archive`, {});
          const snapAfterArchive = Snapshot.parse(await (await request("GET", "/snapshot")).json());
          expect(snapAfterArchive.archivedSessionCounts[projectId]).toBe(1);
          const archivedPage = ArchivedSessionsPage.parse(
            await (await request("GET", `/projects/${projectId}/sessions/archived`)).json(),
          );
          expect(archivedPage.sessions).toEqual([
            expect.objectContaining({ id: workerId, role: "worker" }),
          ]);
          await page.goto(`${server.url}/projects/${projectId}?tab=work&archived=true`);
          await expect(page.locator(`a[href="/sessions/${workerId}"]`)).toBeVisible();

          expect(readFileSync(calls, "utf8").trim().split("\n")).toEqual([
            provider,
            provider,
            provider,
          ]);
          expect(errors).toEqual([]);
        } finally {
          await server.stop();
        }
      });
    }
  });
}
