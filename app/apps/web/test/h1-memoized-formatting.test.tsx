import type { Automation, AutomationListItem } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import {
  formatToolInput,
  MAX_TOOL_INPUT_PREVIEW_CHARS,
  ToolRow,
} from "@/components/thread/work/tool-row";
import { createMockClient } from "@/lib/api/mock";
import type { WorkEntry } from "@/lib/transcript/timeline";
import { AutomationPage } from "@/routes/automation";
import { renderWithClient } from "./utils";

vi.mock("@tanstack/react-router", () => ({
  Link: ({ children, className }: { children: ReactNode; className?: string }) => (
    <a href="#mock" className={className}>
      {children}
    </a>
  ),
  useNavigate: () => vi.fn(),
}));

const { mockAutomationItem } = vi.hoisted(() => {
  const automation: Automation = {
    id: "auto-1",
    name: "Nightly check",
    description: null,
    enabled: true,
    source: "database",
    templateId: null,
    target: { type: "project", projectId: "proj-1" },
    trigger: { type: "manual" },
    action: { type: "start_session", prompt: "Run checks", autonomy: "auto" },
    guards: {
      overlapPolicy: "skip-if-running",
      maxConcurrent: 1,
      maxPerDay: null,
      quietHours: null,
      catchUpMissed: false,
    },
    createdAt: "2026-01-01T00:00:00.000Z",
    updatedAt: "2026-01-01T00:00:00.000Z",
    createdBy: "user",
  };
  const item: AutomationListItem = {
    automation,
    states: [],
    lastRun: null,
    path: null,
    readOnly: false,
  };
  return { mockAutomationItem: item };
});

vi.mock("@/lib/automations", () => ({
  automationKeys: { all: ["automations"] },
  useAutomation: () => ({ data: mockAutomationItem, isLoading: false, error: null }),
  useAutomationRuns: () => ({ data: [], isLoading: false, error: null }),
}));

vi.mock("@/lib/queries", () => ({
  useProject: () => ({
    id: "proj-1",
    name: "Demo",
    path: "/tmp/demo",
    timezone: "UTC",
  }),
  useSnapshotData: (_selector: unknown, fallback: unknown) => fallback,
  useOptionalSnapshotData: (_selector: unknown, fallback: unknown) => fallback,
}));

vi.mock("@/components/automations/use-automation-actions", () => ({
  useAutomationActions: () => ({
    toggle: { mutate: vi.fn(), isPending: false },
    runNow: { mutate: vi.fn(), isPending: false },
    remove: { mutate: vi.fn(), isPending: false },
    duplicate: { mutate: vi.fn(), isPending: false },
    conflict: null,
    setConflict: vi.fn(),
  }),
}));

vi.mock("@/components/automations/detail-actions", () => ({
  DetailActions: () => null,
  OriginBadges: () => null,
}));

vi.mock("@/components/automations/export-menu", () => ({
  ExportMenu: () => null,
}));

vi.mock("@/components/automations/schedule-card", () => ({
  ScheduleCard: () => null,
}));

vi.mock("@/components/automations/runs-table", () => ({
  RunsTable: () => null,
}));

vi.mock("@/components/on-demand", () => ({
  CodeEditor: () => null,
}));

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

function AutomationMemoHarness() {
  const [tick, setTick] = useState(0);
  return (
    <div>
      <button type="button" onClick={() => setTick((n) => n + 1)}>
        unrelated-rerender-{tick}
      </button>
      <AutomationPage projectId="proj-1" automationId="auto-1" />
    </div>
  );
}

describe("H1 memoized formatting and dirty tracking", () => {
  it("formats tool inputs safely with bounded length, surrogate-pair preservation, and circular fallback", () => {
    expect(formatToolInput(undefined)).toBeNull();
    expect(formatToolInput({ query: "abc" })).toBe('{\n  "query": "abc"\n}');

    const prefix = "a".repeat(MAX_TOOL_INPUT_PREVIEW_CHARS - 2);
    const withBoundaryEmoji = `${prefix}😀tail`;
    const truncated = formatToolInput(withBoundaryEmoji);
    expect(truncated).not.toBeNull();
    expect(truncated?.endsWith("\n…")).toBe(true);
    const body = (truncated ?? "").slice(0, -2);
    const lastCode = body.charCodeAt(body.length - 1);
    expect(lastCode >= 0xd800 && lastCode <= 0xdbff).toBe(false);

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

  it("memoizes AutomationPage draft serialization across unrelated re-renders and tracks dirty state", async () => {
    const spy = vi.spyOn(JSON, "stringify");
    try {
      const client = createMockClient();
      renderWithClient(<AutomationMemoHarness />, client);

      const saveBtn = (await screen.findByRole("button", { name: "Save" })) as HTMLButtonElement;
      expect(saveBtn.disabled).toBe(true);
      expect(screen.queryByRole("button", { name: "Revert" })).toBeNull();

      const countAfterSettled = spy.mock.calls.length;
      fireEvent.click(screen.getByRole("button", { name: "unrelated-rerender-0" }));
      await waitFor(() => {
        expect(screen.getByRole("button", { name: "unrelated-rerender-1" })).toBeTruthy();
      });
      expect(spy.mock.calls.length).toBe(countAfterSettled);

      const nameInput = screen.getByDisplayValue("Nightly check");
      fireEvent.change(nameInput, { target: { value: "Hourly check" } });
      expect(saveBtn.disabled).toBe(false);
      expect(spy.mock.calls.length).toBe(countAfterSettled + 1);

      fireEvent.click(screen.getByRole("button", { name: "Revert" }));
      expect(saveBtn.disabled).toBe(true);
    } finally {
      spy.mockRestore();
    }
  });
});
