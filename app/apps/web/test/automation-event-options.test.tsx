import {
  AutomationEventName,
  type AutomationTrigger,
  type CapabilityId,
  type CapabilityState,
} from "@codeden/contracts";
import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { AutomationForm } from "@/components/automations/automation-form";
import { type AutomationDraft, blankDraft, draftProblems } from "@/components/automations/draft";
import { EVENT_LABEL, eventsForAction } from "@/components/automations/meta";
import { WorkflowBuilder } from "@/components/bots/workflow-builder";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const PM_EXTERNAL: CapabilityId = "automations.pm_message_external";
const WRITEBACK: CapabilityId = "automations.triage_writeback";
const WATCH: CapabilityId = "bots.workflow_watch_trigger";

function clientWith(available: readonly CapabilityId[]) {
  const client = createMockClient();
  const original = client.getSnapshot.bind(client);
  let loads = 0;
  vi.spyOn(client, "getSnapshot").mockImplementation(async () => {
    const snap = await original();
    const items: Record<string, CapabilityState> = {
      ...snap.capabilities?.items,
      "bots.workflow_triggers_skills": { state: "available" },
    };
    for (const id of [PM_EXTERNAL, WRITEBACK, WATCH]) {
      items[id] = available.includes(id)
        ? { state: "available" }
        : { state: "unavailable", reason: "disabled" };
    }
    loads += 1;
    return { ...snap, capabilities: { schema: 1, items } };
  });
  return { client, loaded: () => waitFor(() => expect(loads).toBeGreaterThan(0)) };
}

function Editor({
  initial,
  onDraft,
}: {
  initial: AutomationDraft;
  onDraft?: (d: AutomationDraft) => void;
}) {
  const [draft, setDraft] = useState(initial);
  return (
    <AutomationForm
      draft={draft}
      onChange={(next) => {
        setDraft(next);
        onDraft?.(next);
      }}
      projectTimezone="UTC"
      defaultAutonomy="auto"
      docKey="test"
      defaultWorkKey="automation:<name>"
    />
  );
}

const draftWith = (trigger: AutomationTrigger, action?: AutomationDraft["action"]) => {
  const draft = blankDraft("auto");
  return { ...draft, trigger, action: action ?? draft.action };
};
const button = (name: string) => screen.queryByRole("button", { name: new RegExp(name) });
const event = (name: AutomationEventName): AutomationTrigger => ({ type: "event", event: name });

it("labels and offers exactly the contract events", () => {
  expect(Object.keys(EVENT_LABEL)).toEqual(AutomationEventName.options);
  expect(eventsForAction("start_session", false)).toEqual(AutomationEventName.options);
  expect(eventsForAction("message_pm", true)).toEqual(AutomationEventName.options);
  expect(eventsForAction("message_pm", false)).toEqual([
    "session.finished",
    "session.failed",
    "session.needs_input",
  ]);
  expect(eventsForAction("triage", true)).toEqual([
    "issue.opened",
    "issue.labeled",
    "issue.commented",
  ]);
});

it.each([
  [{ type: "manual" }, true],
  [{ type: "cron", expression: "0 9 * * *" }, false],
  [event("session.finished"), true],
  [event("issue.opened"), false],
  [event("pr.merged"), false],
] as [AutomationTrigger, boolean][])(
  "offers the PM message for %j only where the server delivers it",
  async (trigger, withoutFlag) => {
    const closed = clientWith([]);
    const view = renderWithClient(<Editor initial={draftWith(trigger)} />, closed.client);
    await closed.loaded();
    expect(button("Start an agent session")).toBeTruthy();
    expect(button("Message the PM") !== null).toBe(withoutFlag);
    view.unmount();

    const open = clientWith([PM_EXTERNAL]);
    renderWithClient(<Editor initial={draftWith(trigger)} />, open.client);
    await waitFor(() => expect(button("Message the PM")).toBeTruthy());
  },
);

it("keeps a saved PM message on a schedule visible", async () => {
  const { client, loaded } = clientWith([]);
  renderWithClient(
    <Editor
      initial={draftWith(
        { type: "cron", expression: "0 9 * * *" },
        { type: "message_pm", message: "Morning" },
      )}
    />,
    client,
  );
  await loaded();
  expect(button("Message the PM")).toBeTruthy();
});

it("shows only the triage switches the server applies", async () => {
  const triage = draftWith(event("issue.opened"), { type: "triage" });
  const closed = clientWith([]);
  const view = renderWithClient(<Editor initial={triage} />, closed.client);
  await closed.loaded();
  expect(screen.getByRole("switch", { name: /Start a session for ready issues/ })).toBeTruthy();
  expect(screen.queryByRole("switch", { name: /Comment on the issue/ })).toBeNull();
  expect(screen.queryByRole("switch", { name: /Close duplicates/ })).toBeNull();
  view.unmount();

  const open = clientWith([WRITEBACK]);
  renderWithClient(<Editor initial={triage} />, open.client);
  await waitFor(() =>
    expect(screen.getByRole("switch", { name: /Comment on the issue/ })).toBeTruthy(),
  );
  expect(screen.getByRole("switch", { name: /Close duplicates/ })).toBeTruthy();
});

it("moves triage to an issue event and rejects any other event", async () => {
  const onDraft = vi.fn();
  const { client } = clientWith([]);
  renderWithClient(
    <Editor initial={draftWith({ type: "manual" }, { type: "triage" })} onDraft={onDraft} />,
    client,
  );
  fireEvent.click(screen.getByRole("button", { name: /When something happens/ }));
  expect(onDraft.mock.lastCall?.[0].trigger).toEqual(event("issue.opened"));
  const problem = "Triage runs when an issue event happens.";
  expect(draftProblems(draftWith(event("pr.opened"), { type: "triage" }), "UTC")).toContain(
    problem,
  );
  expect(draftProblems(draftWith(event("issue.labeled"), { type: "triage" }), "UTC")).not.toContain(
    problem,
  );
});

const flow = (trigger: object) => ({
  workflowId: "wf-1",
  name: "Saved flow",
  description: "",
  enabled: true,
  version: 1,
  trigger,
  skillIds: [],
  definition: {
    steps: [
      {
        kind: "check",
        stepName: "c",
        predicate: { stateKey: "ready", op: "equals", expected: true },
        outputKey: "c",
      },
    ],
  },
});

function serveFlow(trigger: object) {
  const writes: { trigger: { type: string; event?: string } }[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const { pathname } = new URL(String(input), "http://localhost");
    if (init?.method && init.method !== "GET") {
      writes.push(JSON.parse(String(init.body)));
      return Response.json({ workflow: flow(trigger) });
    }
    return Response.json({
      workflows: pathname === "/api/bots/bot-1/workflows" ? [flow(trigger)] : [],
    });
  });
  return writes;
}

const triggerSelect = async () =>
  within(await screen.findByTestId("workflow-trigger-section")).getByRole<HTMLSelectElement>(
    "combobox",
  );
const values = (select: HTMLSelectElement) => Array.from(select.options, (o) => o.value);

it("hides the watch trigger for a new workflow until the server can run it", async () => {
  serveFlow({ type: "manual" });
  const view = renderWithClient(<WorkflowBuilder botId="bot-1" />, clientWith([]).client);
  await screen.findByTestId("workflow-card-wf-1");
  fireEvent.click(screen.getByTestId("workflow-create-btn"));
  expect(values(await triggerSelect())).toEqual(["manual", "schedule", "event"]);
  view.unmount();

  renderWithClient(<WorkflowBuilder botId="bot-1" />, clientWith([WATCH]).client);
  await screen.findByTestId("workflow-card-wf-1");
  fireEvent.click(screen.getByTestId("workflow-create-btn"));
  expect(values(await triggerSelect())).toContain("watch");
});

it.each([
  { type: "watch", watchId: "watch-7" },
  { type: "event", event: "issue.labeled", scope: "p-1" },
])("keeps the saved $type trigger when a workflow is edited", async (trigger) => {
  const writes = serveFlow(trigger);
  renderWithClient(<WorkflowBuilder botId="bot-1" />, clientWith([]).client);
  fireEvent.click(
    within(await screen.findByTestId("workflow-card-wf-1")).getByRole("button", { name: /편집/ }),
  );
  expect((await triggerSelect()).value).toBe(trigger.type);
  fireEvent.click(screen.getByTestId("workflow-save-btn"));
  await waitFor(() => expect(writes).toHaveLength(1));
  expect(writes[0]?.trigger).toEqual(trigger);
});

it("saves a contract event for a new event workflow", async () => {
  const writes = serveFlow({ type: "manual" });
  renderWithClient(<WorkflowBuilder botId="bot-1" />, clientWith([]).client);
  fireEvent.click(
    within(await screen.findByTestId("workflow-card-wf-1")).getByRole("button", { name: /편집/ }),
  );
  fireEvent.change(await triggerSelect(), { target: { value: "event" } });
  fireEvent.click(screen.getByTestId("workflow-save-btn"));
  await waitFor(() => expect(writes).toHaveLength(1));
  expect(AutomationEventName.options).toContain(writes[0]?.trigger.event);
});
