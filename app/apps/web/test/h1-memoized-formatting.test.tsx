import { fireEvent, screen } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { blankDraft } from "@/components/automations/draft";
import {
  formatToolInput,
  MAX_TOOL_INPUT_PREVIEW_CHARS,
  ToolRow,
} from "@/components/thread/work/tool-row";
import type { WorkEntry } from "@/lib/transcript/timeline";
import { serializeAutomationDraft } from "@/routes/automation";
import { renderWithClient } from "./utils";

function ToolRowMemoHarness({
  initial,
  withBumpedDuration,
  withChangedInput,
}: {
  initial: WorkEntry;
  withBumpedDuration: WorkEntry;
  withChangedInput: WorkEntry;
}) {
  const [entry, setEntry] = useState<WorkEntry>(initial);
  return (
    <div>
      <button type="button" onClick={() => setEntry(withBumpedDuration)}>
        bump-duration
      </button>
      <button type="button" onClick={() => setEntry(withChangedInput)}>
        change-input
      </button>
      <ToolRow sessionId="s1" entry={entry} defaultOpen />
    </div>
  );
}

describe("H1 memoized formatting helpers", () => {
  it("formats tool inputs safely with bounded preview length and circular fallback", () => {
    expect(formatToolInput(undefined)).toBeNull();
    expect(formatToolInput({ query: "abc" })).toBe('{\n  "query": "abc"\n}');

    const oversized = { text: "a".repeat(MAX_TOOL_INPUT_PREVIEW_CHARS + 500) };
    const truncated = formatToolInput(oversized);
    expect(truncated).not.toBeNull();
    expect(truncated?.endsWith("\n…")).toBe(true);
    expect((truncated?.length ?? 0) <= MAX_TOOL_INPUT_PREVIEW_CHARS + 2).toBe(true);

    const circular: Record<string, unknown> = {};
    circular.self = circular;
    expect(formatToolInput(circular)).toBe("[object Object]");
  });

  it("memoizes ToolRow input serialization across re-renders with stable entry.input", () => {
    const spy = vi.spyOn(JSON, "stringify");
    try {
      const stableInput = { server: "docs", query: "hooks" };
      const entry: WorkEntry = {
        id: "mcp-1",
        kind: "tool_call",
        toolKind: "mcp",
        status: "completed",
        toolName: "mcp__docs__search",
        server: "docs",
        tool: "search",
        input: stableInput,
      };

      renderWithClient(
        <ToolRowMemoHarness
          initial={entry}
          withBumpedDuration={{ ...entry, durationMs: 42 }}
          withChangedInput={{ ...entry, input: { server: "docs", query: "memo" } }}
        />,
      );
      expect(screen.getByText(/"query": "hooks"/)).toBeTruthy();
      const countAfterMount = spy.mock.calls.length;
      expect(countAfterMount).toBe(1);

      fireEvent.click(screen.getByRole("button", { name: "bump-duration" }));
      expect(spy.mock.calls.length).toBe(countAfterMount);

      fireEvent.click(screen.getByRole("button", { name: "change-input" }));
      expect(spy.mock.calls.length).toBe(countAfterMount + 1);
      expect(screen.getByText(/"query": "memo"/)).toBeTruthy();
    } finally {
      spy.mockRestore();
    }
  });

  it("serializes AutomationDraft deterministically for memoized dirty checks", () => {
    const base = blankDraft("auto");
    const same = blankDraft("auto");
    const edited = { ...blankDraft("auto"), name: "Nightly check" };

    expect(serializeAutomationDraft(base)).toBe(serializeAutomationDraft(same));
    expect(serializeAutomationDraft(base)).not.toBe(serializeAutomationDraft(edited));
  });
});
