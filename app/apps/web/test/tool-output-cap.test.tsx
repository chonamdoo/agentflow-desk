import type { ToolOutputResponse } from "@codeden/contracts";
import { act, fireEvent, screen } from "@testing-library/react";
import { type ReactElement, useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { WorkGroup } from "@/components/thread/work/work-group";
import type { CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import type { WorkEntry } from "@/lib/transcript/timeline";
import { renderWithClient } from "./utils";

interface LiveProps<S> {
  initial: S;
  view: (state: S) => ReactElement;
  setter: { set?: (state: S) => void };
}

function Live<S>({ initial, view, setter }: LiveProps<S>) {
  const [state, set] = useState(initial);
  setter.set = set;
  return view(state);
}

/** Render `view(state)`; the returned setter changes the state the way live events do. */
function renderLive<S>(initial: S, view: (state: S) => ReactElement, client: CodeDenClient) {
  const setter: LiveProps<S>["setter"] = {};
  renderWithClient(<Live initial={initial} view={view} setter={setter} />, client);
  return (state: S) => act(() => setter.set?.(state));
}

/** A command still streaming, whose transcript copy is cut. */
const running = (id: string, tail: string, totalBytes = 50_000): WorkEntry => ({
  id,
  kind: "tool_call",
  toolKind: "command",
  status: "in_progress",
  toolName: "Bash",
  command: `run ${id}`,
  output: { text: tail, truncated: true, totalBytes },
});

const stored = (itemId: string): ToolOutputResponse => ({
  itemId,
  text: `FULL OUTPUT FROM ${itemId}`,
  totalBytes: 50_000,
  truncated: false,
  outputBytes: 50_000,
});

describe("a loaded output belongs to its own tool call", () => {
  const done: WorkEntry = {
    id: "done",
    kind: "tool_call",
    toolKind: "command",
    status: "completed",
    toolName: "Bash",
    command: "pnpm build",
  };
  const finished = (e: WorkEntry): WorkEntry => ({ ...e, status: "completed" });
  const a = running("a", "a tail\n");
  const b = running("b", "b tail\n");

  it("isn't shown on the next running command once it takes over the work group", async () => {
    const getToolOutput = vi.fn(async (_: string, itemId: string) => stored(itemId));
    const setEntries = renderLive(
      [done, a],
      (entries) => <WorkGroup sessionId="s1" entries={entries} live />,
      { ...createMockClient(), getToolOutput },
    );
    fireEvent.click(screen.getByRole("button", { name: "Show full output" }));
    expect(await screen.findByText("FULL OUTPUT FROM a")).toBeTruthy();

    setEntries([done, finished(a), b]);
    expect(screen.getByText("b tail")).toBeTruthy();
    expect(screen.queryByText(/FULL OUTPUT FROM a/)).toBeNull();
    expect(screen.getByRole("button", { name: "Show full output" })).toBeTruthy();
    expect(getToolOutput.mock.calls.map(([, itemId]) => itemId)).toEqual(["a"]);
  });
});
