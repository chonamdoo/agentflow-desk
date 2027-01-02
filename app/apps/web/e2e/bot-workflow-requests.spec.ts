import { chmodSync, existsSync, mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type ProxiedServer, startProxiedServer } from "./support/proxied-server";
import { type E2eServer, startE2eServer } from "./support/server";

const B6_SCREENSHOT_DIR = resolve(
  import.meta.dirname,
  "../../../../.agent-flow/verify/web-b6-screenshots",
);

function b6Shot(name: string) {
  mkdirSync(B6_SCREENSHOT_DIR, { recursive: true });
  return join(B6_SCREENSHOT_DIR, name);
}

const WINDOW_MS = 1_500;
const LOAD_FAILED = /워크플로우를 새로 불러오지 못했습니다/;
const evidence = (name: string) =>
  process.env.AF_EVIDENCE_DIR ? { path: join(process.env.AF_EVIDENCE_DIR, name) } : {};

async function openPage(page: Page, server: E2eServer, slugs: string[]) {
  const headers = { authorization: `Bearer ${server.token}` };
  const api = `${server.url}/api`;
  const setup = await page.request.post(`${api}/setup/complete`, { headers, data: {} });
  expect(setup.ok()).toBe(true);
  const ids: string[] = [];
  for (const slug of slugs) {
    const created = await page.request.post(`${api}/bots`, {
      headers,
      data: { slug, displayName: slug, role: "editor" },
    });
    expect(created.status()).toBe(201);
    ids.push((await created.json()).bot.botId);
  }
  const loads: string[] = [];
  page.on("request", (request) => {
    const url = new URL(request.url());
    if (request.method() !== "GET") return;
    if (url.pathname === "/api/bots/workflows") {
      loads.push(`runs ${url.searchParams.get("botId")}`);
    } else {
      const bot = /^\/api\/bots\/([^/]+)\/workflows$/.exec(url.pathname)?.[1];
      if (bot) loads.push(`definitions ${bot}`);
    }
  });
  await page.goto(server.launchUrl);
  await page.goto(`${server.url}/bots/${ids[0]}`);
  await expect(page.getByTestId("bot-thread-view")).toBeVisible();
  return {
    api,
    headers,
    ids,
    loadsDuring: async (action: () => Promise<unknown>) => {
      loads.length = 0;
      await action();
      await expect.poll(() => loads.length).toBeGreaterThan(0);
      await page.waitForTimeout(WINDOW_MS);
      return [...loads].sort();
    },
    loadsWhile: async (action: () => Promise<unknown>) => {
      loads.length = 0;
      await action();
      await page.waitForTimeout(WINDOW_MS);
      return [...loads];
    },
  };
}

const once = (botId: string | undefined) => [`definitions ${botId}`, `runs ${botId}`];

const readyCheck = {
  kind: "check",
  stepName: "ready",
  predicate: { stateKey: "ready", op: "equals", expected: true },
  outputKey: "ready",
};

function holdSaves(server: ProxiedServer, botId: string | undefined) {
  const held: (() => void)[] = [];
  server.onPageRequest(new RegExp(`^/api/bots/${botId}/workflows/`), async ({ method }) => {
    if (method !== "PATCH") return undefined;
    const resumed = Promise.withResolvers<void>();
    held.push(resumed.resolve);
    await resumed.promise;
    return undefined;
  });
  return held;
}

test("a save that finishes after switching bots leaves the other bot alone", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const server = await startProxiedServer({ useAfStub: true });
  try {
    const { api, headers, ids, loadsDuring, loadsWhile } = await openPage(page, server, [
      "workflow-saving",
      "workflow-other",
    ]);
    const [saving, other] = ids;
    for (const [botId, name] of [
      [saving, "Saved flow"],
      [other, "Other flow one"],
      [other, "Other flow two"],
    ]) {
      const created = await page.request.post(`${api}/bots/${botId}/workflows`, {
        headers,
        data: { name, steps: [readyCheck] },
      });
      expect(created.status()).toBe(201);
    }
    const held = holdSaves(server, saving);
    const toggle = page.getByTestId("toggle-inspector-btn");
    const panel = page.getByTestId("inspector-disclosure-workflows");
    const editor = page.getByTestId("workflow-editor-panel");
    await page.getByTestId("ambient-actions").click();
    await toggle.click();
    await panel.locator("summary").click();
    await panel.getByRole("button", { name: "편집", exact: true }).click();
    await page.getByTestId("workflow-name-input").fill("Saved late");
    await page.getByTestId("workflow-save-btn").click();
    await expect.poll(() => held.length).toBe(1);

    await loadsDuring(async () => {
      await page.locator(`a[href="/bots/${other}"]`).first().click();
      await expect(page).toHaveURL(new RegExp(`/bots/${other}$`));
      if (!(await panel.count())) {
        await page.getByTestId("ambient-actions").click();
        await toggle.click();
      }
    });
    await expect(panel.locator("summary")).toHaveText("워크플로우2");
    await expect(editor).toHaveCount(0);
    expect(
      await loadsWhile(async () => {
        held[0]?.();
        await expect
          .poll(async () => {
            const response = await page.request.get(`${api}/bots/${saving}/workflows`, { headers });
            return (await response.json()).workflows[0].name;
          })
          .toBe("Saved late");
      }),
    ).toEqual([]);
    await expect(panel.locator("summary")).toHaveText("워크플로우2");
    await expect(panel).toContainText("Other flow one");
    await expect(panel).not.toContainText("Saved");
    await expect(page.getByTestId("workflow-save-btn")).toHaveCount(0);
  } finally {
    await server.stop();
  }
});

test("run status reaches its end on screen without polling or reopening", async ({ page }) => {
  test.setTimeout(90_000);
  await page.setViewportSize({ width: 1440, height: 900 });
  let release = "";
  const server = await startProxiedServer({
    useAfStub: true,
    env: (base, env) => {
      release = join(base, "release-provider");
      const provider = join(base, "held-provider");
      const result = { type: "result", subtype: "success", session_id: "slow", result: "ok" };
      writeFileSync(
        provider,
        `#!/bin/sh\nwhile [ ! -f '${release}' ]; do sleep 0.1; done\nprintf '%s\\n' '${JSON.stringify(result)}'\n`,
      );
      chmodSync(provider, 0o755);
      return { ...env, AFDESK_TEST_PROVIDER_BIN: provider };
    },
  });
  try {
    const { api, headers, ids, loadsDuring, loadsWhile } = await openPage(page, server, [
      "workflow-runs",
    ]);
    const bot = `${api}/bots/${ids[0]}`;
    const send = async (path: string, data: unknown) => {
      const response = await page.request.post(`${bot}${path}`, { headers, data });
      expect(response.status()).toBe(201);
      return response.json();
    };
    await send("/workflows", { workflowId: "flow_check", name: "Check", steps: [readyCheck] });
    const ask = { kind: "ask_owner", stepName: "ask", question: "Go?", outputKey: "answer" };
    await send("/workflows", {
      workflowId: "flow_ask",
      name: "Ask",
      steps: [readyCheck, { ...ask, inputStateKeys: [] }],
    });
    await send("/workflows", { workflowId: "flow_linked", name: "Linked", steps: [readyCheck] });
    const { routine } = await send("/routines", {
      name: "Linked routine",
      prompt: "go",
      scheduleMode: "off",
      workflowId: "flow_linked",
    });
    const linkedStates = async () => {
      const response = await page.request.get(`${api}/bots/workflows?botId=${ids[0]}`, { headers });
      const runs = (await response.json()).workflows as { workflowId: string; status: string }[];
      return runs.filter((run) => run.workflowId === "flow_linked").map((run) => run.status);
    };
    const toggle = page.getByTestId("toggle-inspector-btn");
    const panel = page.getByTestId("inspector-disclosure-workflows");
    await page.getByTestId("ambient-actions").click();
    await toggle.click();
    await panel.locator("summary").click();

    await page.getByTestId("workflow-run-flow_check").click();
    await expect(panel).toContainText(/flow_check \(1\/1\)SUCCEEDED/);

    await page.getByTestId("workflow-run-flow_ask").click();
    await expect(panel).toContainText(/flow_ask \(1\/2\)WAITING_HANDOFF/);
    expect(await loadsWhile(() => page.waitForTimeout(5_000))).toEqual([]);
    await panel.getByRole("button", { name: "승인", exact: true }).click();
    await expect(panel).toContainText(/flow_ask \(2\/2\)SUCCEEDED/);

    const perRun = [...once(ids[0]), ...once(ids[0])].sort();
    const routineRun = `/routines/${encodeURIComponent(routine.routineId)}/run`;
    expect(
      await loadsDuring(async () => {
        await send(routineRun, {});
        await expect(panel).toContainText(/flow_linked \(0\/1\)RUNNING/);
        await panel.screenshot(evidence("workflow-run-running.png"));
        writeFileSync(release, "");
        await expect(panel).toContainText(/flow_linked \(1\/1\)SUCCEEDED/);
        await panel.screenshot(evidence("workflow-run-done.png"));
      }),
    ).toEqual(perRun);
    expect(await loadsWhile(() => page.waitForTimeout(5_000))).toEqual([]);

    server.onPageRequest(/^\/api\/.*workflows/, () => ({ status: 503, body: "" }));
    expect(
      await loadsDuring(async () => {
        await send(routineRun, {});
        await expect.poll(linkedStates).toEqual(["SUCCEEDED", "SUCCEEDED"]);
      }),
    ).toEqual(perRun);
    await expect(panel.locator("summary")).toHaveText("워크플로우3");
    await expect(page.getByTestId("workflow-card-flow_linked")).toBeAttached();
    await expect(panel).toContainText(/flow_linked \(1\/1\)SUCCEEDED/);
    await expect(panel.getByRole("alert")).toHaveText(LOAD_FAILED);
  } finally {
    await server.stop();
  }
});

test("M15 predicate authoring: explicit null, string 'null', value matrix, numeric validation, and unary switch (#2335)", async ({
  page,
}) => {
  test.setTimeout(90_000);
  await page.setViewportSize({ width: 1440, height: 900 });
  const server = await startE2eServer({ useAfStub: true });
  try {
    const { api, headers, ids } = await openPage(page, server, ["workflow-m15-author"]);
    const botId = ids[0];
    const toggle = page.getByTestId("toggle-inspector-btn");
    const panel = page.getByTestId("inspector-disclosure-workflows");
    const openPanel = async () => {
      await page.getByTestId("ambient-actions").click();
      await toggle.click();
      await panel.locator("summary").click();
    };
    const fetchWorkflows = async () => {
      const res = await page.request.get(`${api}/bots/${botId}/workflows`, { headers });
      expect(res.ok()).toBe(true);
      return (await res.json()).workflows as Array<{
        workflowId: string;
        name: string;
        definition: { steps: Array<{ predicate?: Record<string, unknown> }> };
      }>;
    };

    const writeBodies: Array<{ method: string; body: Record<string, unknown> }> = [];
    page.on("request", (req) => {
      const url = new URL(req.url());
      if (
        (req.method() === "POST" || req.method() === "PATCH") &&
        url.pathname.startsWith(`/api/bots/${botId}/workflows`)
      ) {
        const raw = req.postData();
        if (raw) {
          writeBodies.push({ method: req.method(), body: JSON.parse(raw) });
        }
      }
    });

    await openPanel();

    await page.getByTestId("workflow-create-btn").click();
    await page.getByTestId("workflow-name-input").fill("Null Roundtrip");
    const step0 = page.getByTestId("workflow-step-0");
    await step0.getByTestId("workflow-predicate-op").selectOption("not_equals");
    await step0.getByTestId("workflow-predicate-type").selectOption("null");
    await page.getByTestId("workflow-save-btn").click();
    await expect(panel).toContainText("Null Roundtrip");

    const postPred = (
      writeBodies[0]?.body.steps as Array<{ predicate: Record<string, unknown> }> | undefined
    )?.[0]?.predicate;
    expect(postPred && Object.hasOwn(postPred, "expected")).toBe(true);
    expect(postPred?.expected).toBeNull();

    const afterCreate = await fetchWorkflows();
    const createdPred = afterCreate[0]?.definition.steps[0]?.predicate;
    expect(createdPred && Object.hasOwn(createdPred, "expected")).toBe(true);
    expect(createdPred?.expected).toBeNull();

    await page.reload();
    await expect(page.getByTestId("bot-thread-view")).toBeVisible();
    await openPanel();
    await panel.getByRole("button", { name: "편집", exact: true }).click();
    await expect(
      page.getByTestId("workflow-step-0").getByTestId("workflow-predicate-type"),
    ).toHaveValue("null");
    await page.getByTestId("workflow-name-input").fill("Null Renamed");
    await page.getByTestId("workflow-save-btn").click();
    await expect(panel).toContainText("Null Renamed");

    const afterPatch = await fetchWorkflows();
    const patchedPred = afterPatch[0]?.definition.steps[0]?.predicate;
    expect(patchedPred && Object.hasOwn(patchedPred, "expected")).toBe(true);
    expect(patchedPred?.expected).toBeNull();

    await panel.getByRole("button", { name: "편집", exact: true }).click();
    await page
      .getByTestId("workflow-step-0")
      .getByTestId("workflow-predicate-type")
      .selectOption("string");
    await page.getByTestId("workflow-step-0").getByTestId("workflow-predicate-value").fill("null");
    await page.getByTestId("workflow-save-btn").click();
    await expect(page.getByTestId("workflow-editor-panel")).toHaveCount(0);
    const stringNullPred = (await fetchWorkflows())[0]?.definition.steps[0]?.predicate;
    expect(stringNullPred?.expected).toBe("null");
    await panel.getByRole("button", { name: "편집", exact: true }).click();
    await expect(
      page.getByTestId("workflow-step-0").getByTestId("workflow-predicate-type"),
    ).toHaveValue("string");
    await expect(
      page.getByTestId("workflow-step-0").getByTestId("workflow-predicate-value"),
    ).toHaveValue("null");

    const matrixCases: ReadonlyArray<{
      readonly type: string;
      readonly input?: string;
      readonly expected: unknown;
    }> = [
      { type: "boolean", input: "false", expected: false },
      { type: "number", input: "0", expected: 0 },
      { type: "string", input: "", expected: "" },
      { type: "json", input: "[]", expected: [] },
      { type: "json", input: "{}", expected: {} },
      { type: "null", expected: null },
    ];
    for (const c of matrixCases) {
      const s0 = page.getByTestId("workflow-step-0");
      await s0.getByTestId("workflow-predicate-type").selectOption(c.type);
      if (c.type === "boolean") {
        await s0.getByTestId("workflow-predicate-boolean").selectOption(c.input ?? "false");
      } else if (c.input !== undefined) {
        await s0.getByTestId("workflow-predicate-value").fill(c.input);
      }
      await page.getByTestId("workflow-save-btn").click();
      await expect(page.getByTestId("workflow-editor-panel")).toHaveCount(0);
      const savedPred = (await fetchWorkflows())[0]?.definition.steps[0]?.predicate;
      expect(savedPred && Object.hasOwn(savedPred, "expected")).toBe(true);
      expect(savedPred?.expected).toEqual(c.expected);
      await panel.getByRole("button", { name: "편집", exact: true }).click();
      await expect(
        page.getByTestId("workflow-step-0").getByTestId("workflow-predicate-type"),
      ).toHaveValue(c.type);
    }

    const s0Num = page.getByTestId("workflow-step-0");
    await s0Num.getByTestId("workflow-predicate-op").selectOption("gte");
    const beforeInvalidWrites = writeBodies.length;
    for (const bad of ["", "   ", "NaN", "Infinity", "1e999"]) {
      await s0Num.getByTestId("workflow-predicate-value").fill(bad);
      await page.getByTestId("workflow-save-btn").click();
      await expect(s0Num.getByTestId("workflow-predicate-error")).toBeVisible();
      expect(writeBodies.length).toBe(beforeInvalidWrites);
    }
    for (const good of [
      { text: "0", value: 0 },
      { text: "-1.5", value: -1.5 },
    ]) {
      await s0Num.getByTestId("workflow-predicate-value").fill(good.text);
      await page.getByTestId("workflow-save-btn").click();
      await expect(page.getByTestId("workflow-editor-panel")).toHaveCount(0);
      const savedNumPred = (await fetchWorkflows())[0]?.definition.steps[0]?.predicate;
      expect(savedNumPred?.expected).toBe(good.value);
      await panel.getByRole("button", { name: "편집", exact: true }).click();
    }

    for (const unaryOp of ["exists", "non_empty"] as const) {
      const s0Unary = page.getByTestId("workflow-step-0");
      await s0Unary.getByTestId("workflow-predicate-op").selectOption(unaryOp);
      await expect(s0Unary.getByTestId("workflow-predicate-type")).toHaveCount(0);
      await expect(s0Unary.getByTestId("workflow-predicate-value")).toHaveCount(0);
      await page.getByTestId("workflow-save-btn").click();
      await expect(page.getByTestId("workflow-editor-panel")).toHaveCount(0);
      const savedUnaryPred = (await fetchWorkflows())[0]?.definition.steps[0]?.predicate;
      expect(savedUnaryPred && Object.hasOwn(savedUnaryPred, "expected")).toBe(false);
      await panel.getByRole("button", { name: "편집", exact: true }).click();
    }

    const s0Back = page.getByTestId("workflow-step-0");
    await s0Back.getByTestId("workflow-predicate-op").selectOption("not_equals");
    await expect(s0Back.getByTestId("workflow-predicate-type")).toHaveValue("missing");
    const writesBeforeMissing = writeBodies.length;
    await page.getByTestId("workflow-save-btn").click();
    await expect(s0Back.getByTestId("workflow-predicate-error")).toBeVisible();
    expect(writeBodies.length).toBe(writesBeforeMissing);
  } finally {
    await server.stop();
  }
});

test("M15 predicate runtime: input errors block branch/file effects, fail post-handoff step, and server rejects direct invalid requests (#2335)", async ({
  page,
}) => {
  test.setTimeout(90_000);
  await page.setViewportSize({ width: 1440, height: 900 });
  const server = await startE2eServer({ useAfStub: true });
  try {
    const { api, headers, ids } = await openPage(page, server, ["workflow-m15-runtime"]);
    const botId = ids[0];
    const botApi = `${api}/bots/${botId}`;

    const createFlow = async (workflowId: string, name: string, steps: unknown[]) => {
      const res = await page.request.post(`${botApi}/workflows`, {
        headers,
        data: { workflowId, name, steps },
      });
      expect(res.status()).toBe(201);
    };

    await createFlow("wf_err_branch", "Error Branch", [
      {
        kind: "decide_rule",
        stepName: "gate",
        predicate: { stateKey: "missing_key", op: "not_equals", expected: null },
        thenNextIndex: 2,
        elseNextIndex: 1,
      },
      {
        kind: "file",
        stepName: "write_should_not_run",
        relPath: "m15-err-branch.txt",
        mode: "write",
        contentFromStateKey: "ready",
        outputKey: "written",
      },
      {
        kind: "ask_owner",
        stepName: "ask_should_not_run",
        question: "Proceed?",
        inputStateKeys: [],
        outputKey: "ans",
      },
    ]);

    await createFlow("wf_false_branch", "False Branch", [
      {
        kind: "decide_rule",
        stepName: "gate_false",
        predicate: { stateKey: "ready", op: "equals", expected: false },
        thenNextIndex: 2,
        elseNextIndex: 1,
      },
      {
        kind: "file",
        stepName: "write_else_runs",
        relPath: "m15-false-branch.txt",
        mode: "write",
        contentFromStateKey: "ready",
        outputKey: "written",
      },
      {
        kind: "ask_owner",
        stepName: "ask_after_file",
        question: "Proceed?",
        inputStateKeys: [],
        outputKey: "ans",
      },
    ]);

    await createFlow("wf_post_handoff", "Post Handoff", [
      {
        kind: "ask_owner",
        stepName: "first_ask",
        question: "Approve?",
        inputStateKeys: [],
        outputKey: "first_ans",
      },
      {
        kind: "check",
        stepName: "missing_check",
        predicate: { stateKey: "missing_key", op: "equals", expected: null },
        outputKey: "chk",
      },
      {
        kind: "ask_owner",
        stepName: "second_ask",
        question: "Second?",
        inputStateKeys: [],
        outputKey: "second_ans",
      },
    ]);

    const toggle = page.getByTestId("toggle-inspector-btn");
    const panel = page.getByTestId("inspector-disclosure-workflows");
    await page.getByTestId("ambient-actions").click();
    await toggle.click();
    await panel.locator("summary").click();

    await page.getByTestId("workflow-run-wf_err_branch").click();
    await expect(panel).toContainText(/wf_err_branch \(0\/3\)FAILED/);
    await expect(page.getByTestId("workflow-step-failure")).toContainText(
      "E_WORKFLOW_PREDICATE_STATE_MISSING",
    );

    const errRunsRes = await page.request.get(`${api}/bots/workflows?botId=${botId}`, { headers });
    const errRuns = (await errRunsRes.json()).workflows as Array<{
      workflowRunId: string;
      workflowId: string;
      status: string;
      completedSteps: number;
      currentStepIndex: number;
    }>;
    const errRun = errRuns.find((r) => r.workflowId === "wf_err_branch");
    expect(errRun?.status).toBe("FAILED");
    expect(errRun?.completedSteps).toBe(0);
    expect(errRun?.currentStepIndex).toBe(0);
    const errStepsRes = await page.request.get(
      `${api}/bots/workflows/${errRun?.workflowRunId}/steps`,
      { headers },
    );
    const errDetails = (await errStepsRes.json()) as {
      steps: Array<{ status: string }>;
      handoffs: unknown[];
    };
    expect(errDetails.steps.filter((s) => s.status === "succeeded")).toHaveLength(0);
    expect(errDetails.steps.filter((s) => s.status === "skipped")).toHaveLength(0);
    expect(errDetails.handoffs).toHaveLength(0);
    expect(existsSync(join(server.home, "m15-err-branch.txt"))).toBe(false);

    await page.getByTestId("workflow-run-wf_false_branch").click();
    await expect(panel).toContainText(/wf_false_branch \(2\/3\)WAITING_HANDOFF/);

    await page.getByTestId("workflow-run-wf_post_handoff").click();
    await expect(panel).toContainText(/wf_post_handoff \(0\/3\)WAITING_HANDOFF/);
    await panel.getByRole("button", { name: "승인", exact: true }).click();
    await expect(panel).toContainText(/wf_post_handoff \(1\/3\)FAILED/);
    await expect(page.getByTestId("workflow-step-failure")).toContainText(
      "E_WORKFLOW_PREDICATE_STATE_MISSING",
    );

    const postRunsRes = await page.request.get(`${api}/bots/workflows?botId=${botId}`, { headers });
    const postRuns = (await postRunsRes.json()).workflows as Array<{
      workflowRunId: string;
      workflowId: string;
      status: string;
      completedSteps: number;
    }>;
    const postRun = postRuns.find((r) => r.workflowId === "wf_post_handoff");
    expect(postRun?.status).toBe("FAILED");
    expect(postRun?.completedSteps).toBe(1);
    const postStepsRes = await page.request.get(
      `${api}/bots/workflows/${postRun?.workflowRunId}/steps`,
      { headers },
    );
    const postDetails = (await postStepsRes.json()) as {
      steps: Array<{ stepIndex: number; status: string }>;
      handoffs: Array<{ stepIndex: number }>;
    };
    expect(postDetails.steps.some((s) => s.stepIndex === 0 && s.status === "succeeded")).toBe(true);
    expect(postDetails.steps.some((s) => s.stepIndex === 1 && s.status === "failed")).toBe(true);
    expect(postDetails.handoffs.filter((h) => h.stepIndex === 2)).toHaveLength(0);

    const invalidPredicates = [
      { stateKey: "k", op: "equals" },
      { stateKey: "k", op: "not_equals", expecetd: null },
      { stateKey: "k", op: "gte", expected: null },
      { stateKey: "k", op: "exists", expected: false },
    ];
    for (const badPred of invalidPredicates) {
      const badPost = await page.request.post(`${botApi}/workflows`, {
        headers,
        data: {
          name: "Bad Direct Post",
          steps: [{ kind: "check", stepName: "bad", predicate: badPred }],
        },
      });
      expect(badPost.status()).toBe(400);
      expect((await badPost.json()).error?.code).toBe("invalid_workflow_definition");

      const badPatch = await page.request.patch(`${botApi}/workflows/wf_err_branch`, {
        headers,
        data: {
          steps: [{ kind: "check", stepName: "bad", predicate: badPred }],
        },
      });
      expect(badPatch.status()).toBe(400);
      expect((await badPatch.json()).error?.code).toBe("invalid_workflow_definition");
    }
  } finally {
    await server.stop();
  }
});

test("#5286 U18 real server: vN immutable replay, isolated workflow trials (tools/confirm/WS/adopt/cancel/delete/409/simulated), and mobile:readonly 403", async ({
  page,
  browser,
}) => {
  test.setTimeout(150_000);
  await page.setViewportSize({ width: 1440, height: 900 });
  const server = await startE2eServer({ useAfStub: true });
  try {
    const { api, headers, ids } = await openPage(page, server, ["workflow-u18-real"]);
    const botId = ids[0];
    expect(botId).toBeTruthy();

    const snapRes = await page.request.get(`${api}/snapshot`, { headers });
    expect(snapRes.ok()).toBe(true);
    const snapJson = (await snapRes.json()) as {
      capabilities?: { items?: Record<string, { state?: string }> };
    };
    expect(snapJson.capabilities?.items?.["bots.workflow_trials"]?.state).toBe("available");

    const createV1 = await page.request.post(`${api}/bots/${botId}/workflows`, {
      headers,
      data: {
        workflowId: "wf_u18_replay",
        name: "U18 Replay Flow",
        steps: [
          {
            kind: "check",
            stepName: "v1_check",
            predicate: { stateKey: "ready", op: "equals", expected: true },
            outputKey: "chk",
          },
          {
            kind: "decide_rule",
            stepName: "v1_branch",
            predicate: { stateKey: "ready", op: "equals", expected: true },
            thenNextIndex: 3,
            elseNextIndex: 2,
          },
          {
            kind: "file",
            stepName: "v1_skipped_write",
            relPath: "notes/out.md",
            mode: "write",
            contentFromStateKey: "chk",
            outputKey: "written",
          },
        ],
      },
    });
    expect(createV1.status()).toBe(201);

    const runV1 = await page.request.post(`${api}/bots/${botId}/workflows/wf_u18_replay/run`, {
      headers,
      data: { initialState: { ready: true } },
    });
    expect(runV1.status()).toBe(201);
    const runV1Id = (await runV1.json()).workflowRun.workflowRunId as string;

    const patchV2 = await page.request.patch(`${api}/bots/${botId}/workflows/wf_u18_replay`, {
      headers,
      data: {
        steps: [
          {
            kind: "check",
            stepName: "v2_only_check",
            predicate: { stateKey: "ready", op: "equals", expected: true },
            outputKey: "chk2",
          },
        ],
      },
    });
    expect(patchV2.status()).toBe(200);

    const runV2 = await page.request.post(`${api}/bots/${botId}/workflows/wf_u18_replay/run`, {
      headers,
      data: { initialState: { ready: true } },
    });
    expect(runV2.status()).toBe(201);
    const runV2Id = (await runV2.json()).workflowRun.workflowRunId as string;

    const createSimFlow = await page.request.post(`${api}/bots/${botId}/workflows`, {
      headers,
      data: {
        workflowId: "wf_u18_trial_sim",
        name: "U18 Trial Overlay Flow",
        steps: [
          {
            kind: "check",
            stepName: "precheck",
            predicate: { stateKey: "ready", op: "equals", expected: true },
            outputKey: "ok_text",
          },
          {
            kind: "file",
            stepName: "write_draft",
            relPath: "notes/trial-draft.md",
            mode: "write",
            contentFromStateKey: "ok_text",
            outputKey: "overlay_out",
          },
        ],
      },
    });
    expect(createSimFlow.status()).toBe(201);

    const createManualFailFlow = await page.request.post(`${api}/bots/${botId}/workflows`, {
      headers,
      data: {
        workflowId: "wf_u18_trial_manual_fail",
        name: "U18 Trial Manual Failing Overlay Flow",
        steps: [
          {
            kind: "file",
            stepName: "write_before_fail",
            relPath: "notes/fail-draft.md",
            mode: "write",
            contentFromStateKey: "ready",
            outputKey: "draft_out",
          },
          {
            kind: "check",
            stepName: "failing_gate",
            predicate: { stateKey: "ready", op: "equals", expected: false },
            outputKey: "gate_ok",
          },
        ],
      },
    });
    expect(createManualFailFlow.status()).toBe(201);

    const createFailFlow = await page.request.post(`${api}/bots/${botId}/workflows`, {
      headers,
      data: {
        workflowId: "wf_u18_trial_fail",
        name: "U18 Trial Failing Overlay Flow",
        trigger: { type: "schedule", cron: "0 9 * * 1-5" },
        steps: [
          {
            kind: "file",
            stepName: "write_before_fail",
            relPath: "notes/fail-draft.md",
            mode: "write",
            contentFromStateKey: "ready",
            outputKey: "draft_out",
          },
          {
            kind: "check",
            stepName: "failing_gate",
            predicate: { stateKey: "ready", op: "equals", expected: false },
            outputKey: "gate_ok",
          },
        ],
      },
    });
    expect(createFailFlow.status()).toBe(201);

    await page.request.patch(`${api}/settings`, {
      headers,
      data: { appearance: { theme: "light", language: "ko" } },
    });
    await page.goto(`${server.url}/bots/${botId}`);
    await expect(page.getByTestId("bot-thread-view")).toBeVisible();
    await page.getByTestId("ambient-actions").click();
    await page.getByTestId("toggle-inspector-btn").click();
    const panel = page.getByTestId("inspector-disclosure-workflows");
    await panel.locator("summary").click();
    await expect(page.getByTestId("workflow-card-wf_u18_replay")).toBeVisible();

    await expect(page.getByTestId(`workflow-run-number-${runV1Id}`)).toHaveText("#1");
    await expect(page.getByTestId(`workflow-run-version-${runV1Id}`)).toHaveText("v1");
    await expect(page.getByTestId(`workflow-run-number-${runV2Id}`)).toHaveText("#2");
    await expect(page.getByTestId(`workflow-run-version-${runV2Id}`)).toHaveText("v2");

    await page.getByTestId(`workflow-run-inspect-${runV1Id}`).click();
    const snapshotBox = page.getByTestId("workflow-run-snapshot");
    await expect(snapshotBox).toBeVisible();
    await expect(snapshotBox).toHaveAttribute("data-snapshot-version", "1");
    await expect(snapshotBox).toHaveAttribute("data-readonly", "true");
    await expect(page.getByTestId("workflow-run-snapshot-historical-note")).toContainText("v2");
    await expect(page.getByTestId("workflow-snapshot-node-0")).toContainText("v1_check");
    await expect(page.getByTestId("workflow-snapshot-node-0")).toHaveAttribute(
      "data-display-state",
      "succeeded",
    );
    await expect(page.getByTestId("workflow-snapshot-node-1")).toContainText("참→종료 / 거짓→#3");
    await expect(page.getByTestId("workflow-snapshot-node-1")).not.toContainText("#4");
    await expect(page.getByTestId("workflow-snapshot-node-2")).toContainText("v1_skipped_write");
    await expect(page.getByTestId("workflow-snapshot-node-2")).toHaveAttribute(
      "data-display-state",
      "skipped",
    );
    await expect(snapshotBox).not.toContainText("v2_only_check");
    await snapshotBox.scrollIntoViewIfNeeded();
    await page.screenshot({
      path: b6Shot("5286-u18-replay-1440-light.png"),
      animations: "disabled",
    });
    await page.request.patch(`${api}/settings`, {
      headers,
      data: { appearance: { theme: "dark", language: "ko" } },
    });
    await page.evaluate(() => {
      document.documentElement.classList.add("dark");
      document.documentElement.style.colorScheme = "dark";
    });
    await snapshotBox.scrollIntoViewIfNeeded();
    await page.screenshot({
      path: b6Shot("5286-u18-replay-1440-dark.png"),
      animations: "disabled",
    });
    await page.request.patch(`${api}/settings`, {
      headers,
      data: { appearance: { theme: "light", language: "ko" } },
    });
    await page.evaluate(() => {
      document.documentElement.classList.remove("dark");
      document.documentElement.style.colorScheme = "light";
    });

    await page.getByTestId("workflow-trial-load-tools-btn").click();
    const toolsPanel = page.getByTestId("workflow-trial-tools-panel");
    await expect(toolsPanel).toBeVisible();
    await expect(toolsPanel).toHaveAttribute("data-trigger-profile", "schedule");
    await expect(toolsPanel).toContainText("예약 실행");
    await expect(toolsPanel.getByTestId("workflow-trial-tool-model.bot_turn")).toBeVisible();
    await expect(toolsPanel.getByTestId("workflow-trial-tool-model.bot_turn")).toContainText(
      "봇 한 번 답변",
    );
    await expect(toolsPanel.getByTestId("workflow-trial-tool-model.bot_turn")).not.toContainText(
      "model.bot_turn",
    );
    await expect(toolsPanel.getByTestId("workflow-trial-tool-af.delegate")).toBeVisible();

    await page.getByTestId("workflow-trial-run-immediately").uncheck();
    await page.getByTestId("workflow-trial-start-wf_u18_trial_sim").click();
    await expect(toolsPanel).toHaveAttribute("data-trigger-profile", "manual");
    await expect(toolsPanel).toContainText("수동 실행");
    const trialPanel = page.getByTestId("workflow-trial-panel");
    await expect(trialPanel).toBeVisible();
    await expect(trialPanel).toHaveAttribute("data-trial-status", "awaiting_confirmation");
    const firstTrialId = (await trialPanel.getAttribute("data-trial-id")) ?? "";
    expect(firstTrialId).toBeTruthy();

    const firstMetaRes = await page.request.get(
      `${api}/bots/${botId}/workflow-trials/${encodeURIComponent(firstTrialId)}`,
      { headers },
    );
    expect(firstMetaRes.status()).toBe(200);
    const firstMeta = (await firstMetaRes.json()) as {
      trial: { revision: number; lockedSpecSha256: string };
    };
    const externalConfirmRes = await page.request.post(
      `${api}/bots/${botId}/workflow-trials/${encodeURIComponent(firstTrialId)}/confirm`,
      {
        headers,
        data: {
          expectedRevision: firstMeta.trial.revision,
          lockedSpecSha256: firstMeta.trial.lockedSpecSha256,
        },
      },
    );
    expect(externalConfirmRes.ok()).toBe(true);

    await expect(trialPanel).toHaveAttribute("data-trial-status", "passed", { timeout: 15_000 });
    const receiptBox = page.getByTestId("workflow-trial-receipt");
    await expect(receiptBox).toBeVisible();
    await expect(receiptBox).toHaveAttribute("data-receipt-verdict", "passed_wiring_only");
    await expect(receiptBox).not.toContainText("passed_wiring_only");
    await expect(receiptBox).not.toContainText("run.done");
    const simulatedStep = page.getByTestId("workflow-trial-simulated-step-1");
    await expect(simulatedStep).toBeVisible();
    await simulatedStep.locator("summary").click();
    await expect(simulatedStep).toHaveAttribute("open", "");
    await expect(simulatedStep).toHaveAttribute("data-trial-passed", "true");
    await expect(simulatedStep).toContainText("시범 검사 통과 · 실제 발송 없음");
    await expect(simulatedStep).toContainText("파일 쓰기");
    await expect(simulatedStep).not.toContainText("file.write");
    const decisionBar = page.getByTestId("workflow-trial-decision-actions");
    expect(await decisionBar.locator("button").count()).toBeLessThanOrEqual(3);
    expect(
      await decisionBar.locator('button[data-emphasis="primary"]').count(),
    ).toBeLessThanOrEqual(1);

    const panelText = (await page.getByTestId("workflow-trial-section").textContent()) ?? "";
    const replayText = (await snapshotBox.textContent()) ?? "";
    for (const forbidden of ["ReAct", "Evaluator", "taint", "stateKey"]) {
      expect(panelText).not.toContain(forbidden);
      expect(replayText).not.toContain(forbidden);
    }

    await trialPanel.scrollIntoViewIfNeeded();
    await page.screenshot({
      path: b6Shot("5286-u18-replay-and-trial-1440-light.png"),
      animations: "disabled",
    });

    await page.request.patch(`${api}/settings`, {
      headers,
      data: { appearance: { theme: "dark", language: "ko" } },
    });
    await page.evaluate(() => {
      document.documentElement.classList.add("dark");
      document.documentElement.style.colorScheme = "dark";
    });
    await trialPanel.scrollIntoViewIfNeeded();
    await page.screenshot({
      path: b6Shot("5286-u18-replay-and-trial-1440-dark.png"),
      animations: "disabled",
    });

    await page.setViewportSize({ width: 320, height: 640 });
    await expect(trialPanel).toBeVisible();
    await trialPanel.scrollIntoViewIfNeeded();
    const trialOverflow = await page.evaluate(() => ({
      scrollWidth: document.documentElement.scrollWidth,
      clientWidth: document.documentElement.clientWidth,
    }));
    expect(trialOverflow.scrollWidth).toBeLessThanOrEqual(trialOverflow.clientWidth);
    await page.screenshot({
      path: b6Shot("5286-u18-replay-and-trial-320-dark.png"),
      animations: "disabled",
    });

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.getByTestId("workflow-trial-adopt-btn").click();
    await expect(trialPanel).toHaveAttribute("data-trial-status", "adopted");
    await expect(page.getByTestId("workflow-trial-receipt-badge")).toContainText("반영 완료");

    const staleAdoptRes = await page.request.post(
      `${api}/bots/${botId}/workflow-trials/${encodeURIComponent(firstTrialId)}/adopt`,
      {
        headers,
        data: { expectedRevision: 1 },
      },
    );
    expect(staleAdoptRes.status()).toBe(409);

    await page.getByTestId("workflow-trial-start-wf_u18_trial_sim").click();
    await expect(trialPanel).toHaveAttribute("data-trial-status", "awaiting_confirmation");
    await page.getByTestId("workflow-trial-confirm-btn").click();
    await expect(trialPanel).toHaveAttribute("data-trial-status", "passed");
    const driftPatchRes = await page.request.patch(
      `${api}/bots/${botId}/workflows/wf_u18_trial_sim`,
      {
        headers,
        data: {
          steps: [
            {
              kind: "check",
              stepName: "precheck_drifted",
              predicate: { stateKey: "ready", op: "equals", expected: true },
              outputKey: "ok_text",
            },
            {
              kind: "file",
              stepName: "write_draft",
              relPath: "notes/trial-draft.md",
              mode: "write",
              contentFromStateKey: "ok_text",
              outputKey: "overlay_out",
            },
          ],
        },
      },
    );
    expect(driftPatchRes.status()).toBe(200);
    await page.getByTestId("workflow-trial-adopt-btn").click();
    await expect(page.getByTestId("workflow-trial-error")).toBeVisible({ timeout: 15_000 });
    await page.getByTestId("workflow-trial-cancel-btn").click();
    await expect(trialPanel).toHaveAttribute("data-trial-status", "cancelled");
    await page.getByTestId("workflow-trial-more-btn").click();
    await page.getByTestId("workflow-trial-delete-btn").click();
    await expect(page.getByTestId("workflow-trial-panel")).toHaveCount(0);

    const immediateTrialRequests: Array<{ url: string; runImmediately?: unknown }> = [];
    const captureImmediateTrial = (req: {
      method: () => string;
      url: () => string;
      postDataJSON: () => unknown;
    }) => {
      if (req.method() !== "POST") return;
      const pathname = new URL(req.url()).pathname;
      if (pathname.endsWith("/workflow-trials")) {
        const body = req.postDataJSON() as { runImmediately?: unknown } | null;
        immediateTrialRequests.push({ url: pathname, runImmediately: body?.runImmediately });
      } else if (pathname.endsWith("/confirm")) {
        immediateTrialRequests.push({ url: pathname });
      }
    };
    page.on("request", captureImmediateTrial);
    await page.getByTestId("workflow-trial-run-immediately").check();
    await page.getByTestId("workflow-trial-start-wf_u18_trial_fail").click();
    await expect(trialPanel).toHaveAttribute("data-trial-status", "blocked", { timeout: 15_000 });
    await expect(page.getByTestId("workflow-trial-reason")).toContainText("E_POLICY_ASK_CEILING");
    page.off("request", captureImmediateTrial);
    expect(immediateTrialRequests.some((r) => r.runImmediately === false)).toBe(true);
    expect(immediateTrialRequests.some((r) => r.url.endsWith("/confirm"))).toBe(true);
    const scheduleTrialId = (await trialPanel.getAttribute("data-trial-id")) ?? "";
    expect(scheduleTrialId).toBeTruthy();
    await expect(toolsPanel).toHaveAttribute("data-trigger-profile", "schedule");
    await expect(toolsPanel).toContainText("예약 실행");

    await page.getByTestId("workflow-trial-start-wf_u18_trial_manual_fail").click();
    await expect(trialPanel).toHaveAttribute("data-trial-status", "failed", { timeout: 15_000 });
    const failedSimulatedStep = page.getByTestId("workflow-trial-simulated-step-0");
    await expect(failedSimulatedStep).toBeVisible();
    await failedSimulatedStep.locator("summary").click();
    await expect(failedSimulatedStep).toHaveAttribute("open", "");
    await expect(failedSimulatedStep).toHaveAttribute("data-trial-passed", "false");
    await expect(failedSimulatedStep).toContainText("모의 실행됨 · 실제 발송 없음");
    await expect(failedSimulatedStep).not.toContainText("시범 검사 통과");

    await page.getByTestId("workflow-trial-run-immediately").uncheck();
    await page.getByTestId("workflow-trial-start-wf_u18_trial_sim").click();
    await expect(trialPanel).toHaveAttribute("data-trial-status", "awaiting_confirmation");
    await expect(toolsPanel).toHaveAttribute("data-trigger-profile", "manual");
    await expect(toolsPanel).toContainText("수동 실행");
    const closedTrialId = (await trialPanel.getAttribute("data-trial-id")) ?? "";
    expect(closedTrialId).toBeTruthy();
    await page.getByTestId("workflow-trial-more-btn").click();
    await page.getByTestId("workflow-trial-close-btn").click();
    await expect(page.getByTestId("workflow-trial-panel")).toHaveCount(0);
    const lateCancelRes = await page.request.post(
      `${api}/bots/${botId}/workflow-trials/${encodeURIComponent(closedTrialId)}/cancel`,
      { headers },
    );
    expect(lateCancelRes.status()).toBe(200);
    await page.waitForTimeout(400);
    await expect(page.getByTestId("workflow-trial-panel")).toHaveCount(0);

    await page.getByTestId("workflow-trial-lookup-input").fill(scheduleTrialId);
    await page.getByTestId("workflow-trial-lookup-btn").click();
    await expect(trialPanel).toHaveAttribute("data-trial-id", scheduleTrialId);
    await expect(toolsPanel).toHaveAttribute("data-trigger-profile", "schedule");
    await expect(toolsPanel).toContainText("예약 실행");

    const pairRes = await page.request.post(`${api}/network/mobile-pair`, {
      headers,
      data: { scope: "mobile:readonly", allowLoopback: true },
    });
    expect(pairRes.ok()).toBe(true);
    const { code } = (await pairRes.json()) as { code: string };
    const exchangeRes = await page.request.post(`${api}/auth/pair/exchange`, {
      headers,
      data: { code, deviceName: "U18-Reader", scope: "mobile:readonly" },
    });
    expect(exchangeRes.ok()).toBe(true);
    const { boundHost, sessionToken } = (await exchangeRes.json()) as {
      boundHost: string;
      sessionToken: string;
    };
    const roHeaders = { authorization: `Bearer ${sessionToken}` };
    const roOrigin = `http://${boundHost}`;

    const roToolsRes = await page.request.get(
      `${roOrigin}/api/bots/${botId}/workflow-trials/tools`,
      {
        headers: roHeaders,
      },
    );
    expect(roToolsRes.status()).toBe(403);
    const roCreateRes = await page.request.post(`${roOrigin}/api/bots/${botId}/workflow-trials`, {
      headers: roHeaders,
      data: { source: { kind: "workflow", workflowId: "wf_u18_trial_sim" } },
    });
    expect(roCreateRes.status()).toBe(403);

    const roGetRes = await page.request.get(
      `${roOrigin}/api/bots/${botId}/workflow-trials/${encodeURIComponent(firstTrialId)}`,
      { headers: roHeaders },
    );
    expect(roGetRes.status()).toBe(200);
    const roGetJson = (await roGetRes.json()) as {
      trial: {
        draftDefinition?: unknown;
        tools?: unknown;
        verifiedTrialReceipt?: { botPolicyPins?: unknown };
      };
    };
    expect(roGetJson.trial.draftDefinition).toBeUndefined();
    expect(roGetJson.trial.tools).toBeUndefined();
    expect(roGetJson.trial.verifiedTrialReceipt?.botPolicyPins).toBeUndefined();

    const roCtx = await browser.newContext({
      extraHTTPHeaders: roHeaders,
    });
    try {
      const roPage = await roCtx.newPage();
      await roPage.setViewportSize({ width: 1280, height: 800 });
      await roPage.goto(`${roOrigin}/bots/${botId}`);
      await expect(roPage.getByTestId("bot-thread-view")).toBeVisible();
      await roPage.getByTestId("ambient-actions").click();
      await roPage.getByTestId("toggle-inspector-btn").click();
      const roPanel = roPage.getByTestId("inspector-disclosure-workflows");
      await roPanel.locator("summary").click();
      await expect(roPage.getByTestId("workflow-trial-readonly-badge")).toBeVisible();
      await expect(roPage.getByTestId("workflow-trial-load-tools-btn")).toHaveCount(0);
      await expect(roPage.getByTestId("workflow-trial-start-wf_u18_trial_sim")).toHaveCount(0);
      await roPage.getByTestId("workflow-trial-lookup-input").fill(firstTrialId);
      await roPage.getByTestId("workflow-trial-lookup-btn").click();
      await expect(roPage.getByTestId("workflow-trial-panel")).toBeVisible();
      await expect(roPage.getByTestId("workflow-trial-receipt")).toBeVisible();
      await expect(roPage.getByTestId("workflow-trial-adopt-btn")).toHaveCount(0);
      await expect(roPage.getByTestId("workflow-trial-delete-btn")).toHaveCount(0);
    } finally {
      await roCtx.close();
    }
  } finally {
    await server.stop();
  }
});

test("#5286 U18 capability gating: zero workflow-trials HTTP calls when bots.workflow_trials is unavailable", async ({
  page,
}) => {
  test.setTimeout(90_000);
  await page.setViewportSize({ width: 1440, height: 900 });
  const server = await startProxiedServer({ useAfStub: true });
  try {
    const trialRequests: string[] = [];
    page.on("request", (req) => {
      if (new URL(req.url()).pathname.includes("/workflow-trials")) {
        trialRequests.push(`${req.method()} ${req.url()}`);
      }
    });
    server.onPageRequest(/^\/api\/snapshot$/, async ({ url, method, headers }) => {
      if (method !== "GET") return undefined;
      const upstream = await fetch(`${server.directUrl}${url}`, {
        headers: Object.fromEntries(
          Object.entries(headers).filter(
            (pair): pair is [string, string] => typeof pair[1] === "string",
          ),
        ),
      });
      const data = (await upstream.json()) as {
        capabilities?: { items?: Record<string, unknown> };
      };
      if (data.capabilities?.items) {
        delete data.capabilities.items["bots.workflow_trials"];
      }
      return {
        status: upstream.status,
        headers: { "content-type": "application/json" },
        body: JSON.stringify(data),
      };
    });

    const { api, headers, ids } = await openPage(page, server, ["workflow-no-trials"]);
    const botId = ids[0];
    const created = await page.request.post(`${api}/bots/${botId}/workflows`, {
      headers,
      data: { workflowId: "wf_legacy_only", name: "Legacy Flow", steps: [readyCheck] },
    });
    expect(created.status()).toBe(201);

    await page.goto(`${server.url}/bots/${botId}`);
    await expect(page.getByTestId("bot-thread-view")).toBeVisible();
    await page.getByTestId("ambient-actions").click();
    await page.getByTestId("toggle-inspector-btn").click();
    const panel = page.getByTestId("inspector-disclosure-workflows");
    await panel.locator("summary").click();
    await expect(page.getByTestId("workflow-card-wf_legacy_only")).toBeVisible();
    await expect(page.getByTestId("workflow-trial-section")).toHaveCount(0);
    await expect(page.getByTestId("workflow-trial-start-wf_legacy_only")).toHaveCount(0);

    await page.getByTestId("workflow-create-btn").click();
    const stepKindSelect = page.getByTestId("workflow-add-step-kind");
    await expect(stepKindSelect).toBeVisible();
    await expect(stepKindSelect.locator('option[value="extract"]')).toHaveCount(0);
    await expect(stepKindSelect.locator('option[value="bot_turn"]')).toHaveCount(0);

    await page.getByTestId("workflow-run-wf_legacy_only").click();
    await expect(panel).toContainText(/wf_legacy_only \(1\/1\)SUCCEEDED/);
    expect(trialRequests).toEqual([]);
  } finally {
    await server.stop();
  }
});
