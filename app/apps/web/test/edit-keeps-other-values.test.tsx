import type { AgentConfigFile } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ConfigFilesView } from "@/components/agents/config-files-view";
import { WorkflowBuilder } from "@/components/bots/workflow-builder";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

vi.mock("@/components/on-demand", async (original) => ({
  ...(await original<typeof import("@/components/on-demand")>()),
  CodeEditor: ({ value, onChange }: { value: string; onChange: (next: string) => void }) => (
    <textarea aria-label="editor" value={value} onChange={(e) => onChange(e.target.value)} />
  ),
}));

afterEach(() => vi.restoreAllMocks());

const steps = [
  {
    kind: "check",
    stepName: "ready",
    predicate: { stateKey: "ready", op: "equals", expected: true },
    outputKey: "out",
    addedLater: { keep: ["me"] },
  },
  {
    kind: "decide_rule",
    stepName: "branch",
    predicate: { op: "gte", stateKey: "count", expected: 3 },
    thenNextIndex: 2,
    elseNextIndex: 3,
    addedLater: "keep",
  },
  { kind: "ask_owner", stepName: "ask", question: "ok?", outputKey: "answer", addedLater: 1 },
];
const triggers = [
  { type: "manual" },
  { type: "schedule", cron: "15 7 * * 2", timezone: "America/New_York" },
  { type: "watch", watchId: "inbox-watch" },
  { type: "event", event: "issue.opened" },
];

async function openWorkflow(trigger: object) {
  const sent: unknown[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    if (init?.method === "PATCH") {
      sent.push(JSON.parse(String(init.body)));
      return Response.json({ workflow: {} });
    }
    return Response.json({
      workflows: String(input).includes("/bots/b/")
        ? [
            {
              workflowId: "wf",
              name: "first",
              description: "about",
              enabled: true,
              version: 4,
              trigger,
              skillIds: ["unlisted-skill"],
              definition: { steps },
            },
          ]
        : [],
    });
  });
  const base = createMockClient();
  const snapshot = await base.getSnapshot();
  const client = {
    ...base,
    getSnapshot: async () => ({
      ...snapshot,
      capabilities: {
        schema: 1 as const,
        items: { "bots.workflow_triggers_skills": { state: "available" as const } },
      },
    }),
  };
  renderWithClient(<WorkflowBuilder botId="b" />, client);
  fireEvent.click(await screen.findByRole("button", { name: "편집" }));
  return {
    sent,
    save: async () => {
      fireEvent.click(screen.getByTestId("workflow-save-btn"));
      await waitFor(() => expect(screen.queryByTestId("workflow-editor-panel")).toBeNull());
    },
  };
}

describe("saving a workflow", () => {
  it.each(triggers)("sends only the new name when it starts by $type", async (trigger) => {
    const { sent, save } = await openWorkflow(trigger);
    fireEvent.change(screen.getByTestId("workflow-name-input"), { target: { value: "second" } });
    await save();
    expect(sent).toEqual([{ name: "second" }]);
  });

  it.each(triggers)(
    "sends no values when nothing changed and it starts by $type",
    async (trigger) => {
      const { sent, save } = await openWorkflow(trigger);
      await save();
      expect(sent).toEqual([{}]);
    },
  );

  it("keeps the time zone when only the schedule changes", async () => {
    const { sent, save } = await openWorkflow(triggers[1] as object);
    const section = within(await screen.findByTestId("workflow-trigger-section"));
    fireEvent.change(section.getByLabelText("Cron"), { target: { value: "45 8 * * 1" } });
    await save();
    expect(sent).toEqual([
      { trigger: { type: "schedule", cron: "45 8 * * 1", timezone: "America/New_York" } },
    ]);
  });

  it("keeps what it does not know in the steps when one of them changes", async () => {
    const { sent, save } = await openWorkflow(triggers[0] as object);
    const first = within(screen.getByTestId("workflow-step-0"));
    fireEvent.change(first.getByTestId("workflow-predicate-state-key"), {
      target: { value: "done" },
    });
    await save();
    const [check, ...others] = steps;
    expect(sent).toEqual([
      { steps: [{ ...check, predicate: { ...check?.predicate, stateKey: "done" } }, ...others] },
    ]);
  });
});

it("keeps unsaved text of each file until it is saved or reverted", async () => {
  const entry = (name: string, projectId?: string): AgentConfigFile => ({
    provider: "claude",
    root: "home",
    path: name,
    ...(projectId && { projectId }),
    kind: "memory",
    scope: "user",
    name,
    absolutePath: `/home/me/${name}`,
    exists: true,
    sizeBytes: 9,
    modifiedAt: null,
  });
  const client = createMockClient();
  client.agentConfig.list = async () => ({
    files: [entry("ONE.md"), entry("TWO.md")],
    autoMemoryDir: null,
  });
  client.agentConfig.read = async (locator) => ({
    ...locator,
    absolutePath: `/home/me/${locator.path}`,
    exists: true,
    content: `saved ${locator.path}`,
    sha256: "a",
  });
  renderWithClient(
    <ConfigFilesView projectId={null} kinds={["memory"]} emptyText="empty" />,
    client,
  );
  const text = () => (screen.getByLabelText("editor") as HTMLTextAreaElement).value;
  const open = async (name: string) => {
    fireEvent.click(await screen.findByRole("button", { name: new RegExp(`^${name}`) }));
    await screen.findByLabelText("editor");
  };
  await open("ONE.md");
  fireEvent.change(screen.getByLabelText("editor"), { target: { value: "typed one" } });
  await open("TWO.md");
  expect(text()).toBe("saved TWO.md");
  fireEvent.change(screen.getByLabelText("editor"), { target: { value: "typed two" } });
  await open("ONE.md");
  expect(text()).toBe("typed one");
  fireEvent.click(screen.getByRole("button", { name: "Revert" }));
  expect(text()).toBe("saved ONE.md");
  await open("TWO.md");
  expect(text()).toBe("typed two");
  await open("ONE.md");
  expect(text()).toBe("saved ONE.md");
});
