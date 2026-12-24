import type { AgentConfigFile } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ConfigFilesView } from "@/components/agents/config-files-view";
import { WorkflowBuilder } from "@/components/bots/workflow-builder";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

vi.mock("@/components/on-demand", async (original) => ({
  ...(await original<typeof import("@/components/on-demand")>()),
  CodeEditor: ({
    value,
    onChange,
    docKey,
  }: {
    value: string;
    onChange: (next: string) => void;
    docKey: string;
  }) => (
    <textarea
      aria-label="editor"
      data-dockey={docKey}
      value={value}
      onChange={(e) => onChange(e.target.value)}
    />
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

describe("unsaved text of config files", () => {
  const entry = (name: string): AgentConfigFile => ({
    provider: "claude",
    root: "home",
    path: name,
    kind: "memory",
    scope: "user",
    name,
    absolutePath: `/home/me/${name}`,
    exists: true,
    sizeBytes: 9,
    modifiedAt: null,
  });

  function setup() {
    const disk = new Map<string, string | null>([
      ["ONE.md", "saved ONE.md"],
      ["TWO.md", "saved TWO.md"],
    ]);
    const hash = (path: string) => {
      const text = disk.get(path);
      return text == null ? null : `sha:${text}`;
    };
    const client = createMockClient();
    client.agentConfig.list = async () => ({
      files: [entry("ONE.md"), entry("TWO.md")],
      autoMemoryDir: null,
    });
    client.agentConfig.read = async (locator) => ({
      ...locator,
      absolutePath: `/home/me/${locator.path}`,
      exists: disk.get(locator.path) != null,
      content: disk.get(locator.path) ?? "",
      sha256: hash(locator.path),
    });
    client.agentConfig.diff = async (request) => ({
      absolutePath: `/home/me/${request.path}`,
      exists: true,
      changed: true,
      patch: "+typed",
      additions: 1,
      deletions: 0,
    });
    const write = vi.fn(async (request: { path: string; content: string }) => {
      disk.set(request.path, request.content);
      return {
        file: await client.agentConfig.read({ root: "home", path: request.path }),
        backupPath: null,
      };
    });
    client.agentConfig.write = write as unknown as typeof client.agentConfig.write;
    client.agentConfig.remove = (async (locator: { path: string }) => {
      disk.set(locator.path, null);
      return { backupPath: null };
    }) as unknown as typeof client.agentConfig.remove;
    renderWithClient(
      <ConfigFilesView projectId={null} kinds={["memory"]} emptyText="empty" />,
      client,
    );
    return { write };
  }

  const editor = () => screen.getByLabelText("editor") as HTMLTextAreaElement;
  const type = (value: string) => fireEvent.change(editor(), { target: { value } });
  const press = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
  const open = async (name: string) => {
    fireEvent.click(await screen.findByRole("button", { name: new RegExp(`^${name}`) }));
    await screen.findByLabelText("editor");
  };

  it("stays with each file until it is saved or reverted", async () => {
    setup();
    await open("ONE.md");
    type("typed one");
    await open("TWO.md");
    expect(editor().value).toBe("saved TWO.md");
    type("typed two");
    await open("ONE.md");
    expect(editor().value).toBe("typed one");
    press("Revert");
    expect(editor().value).toBe("saved ONE.md");
    await open("TWO.md");
    expect(editor().value).toBe("typed two");
    await open("ONE.md");
    expect(editor().value).toBe("saved ONE.md");
  });

  it("survives a late answer to an earlier save, and saves on top of it", async () => {
    const { write } = setup();
    const saved = vi.spyOn(toast, "success");
    const finish = Promise.withResolvers<void>();
    const answer = write.getMockImplementation();
    write.mockImplementationOnce(async (request) => {
      await finish.promise;
      return answer?.(request) as ReturnType<typeof write>;
    });
    await open("ONE.md");
    type("first");
    press("Review & save");
    fireEvent.click(await screen.findByRole("button", { name: "Save to file" }));
    await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
    press("Keep editing");
    await open("TWO.md");
    await open("ONE.md");
    type("first and more");
    finish.resolve();
    await waitFor(() => expect(saved).toHaveBeenCalledTimes(1));
    expect(editor().value).toBe("first and more");
    press("Review & save");
    fireEvent.click(await screen.findByRole("button", { name: "Save to file" }));
    await waitFor(() => expect(write).toHaveBeenCalledTimes(2));
    expect(write.mock.calls[1]?.[0]).toMatchObject({
      content: "first and more",
      expectedSha256: "sha:first",
    });
  });

  it("goes away when its file is deleted", async () => {
    setup();
    await open("ONE.md");
    type("typed one");
    press("Delete ONE.md");
    fireEvent.click(await screen.findByRole("button", { name: "Delete" }));
    await waitFor(() => expect(editor().value).toBe(""));
    await open("TWO.md");
    await open("ONE.md");
    expect(editor().value).toBe("");
  });

  it("does not rebuild the editor when typing returns to the saved text", async () => {
    setup();
    await open("ONE.md");
    type("typed one");
    await open("TWO.md");
    await open("ONE.md");
    const key = editor().dataset.dockey;
    type("saved ONE.md");
    expect(editor().value).toBe("saved ONE.md");
    expect(editor().dataset.dockey).toBe(key);
  });
});
