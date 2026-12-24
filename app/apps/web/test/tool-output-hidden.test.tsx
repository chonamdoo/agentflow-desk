import type { ToolOutput } from "@codeden/contracts";
import { fireEvent, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ToolRow } from "@/components/thread/work/tool-row";
import { isHiddenMarker } from "@/components/thread/work/tool-summary";
import { createMockClient } from "@/lib/api/mock";
import type { WorkEntry } from "@/lib/transcript/timeline";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const MARKER = "[REDACTED sha256:0123456789ab]";
const EN = "Output hidden because it may contain secrets.";
const KO = "비밀 값이 있을 수 있어 출력을 가렸어요.";

const stored = (text: string): ToolOutput => ({
  text,
  truncated: false,
  totalBytes: new TextEncoder().encode(text).length,
});

const command = (over: Partial<WorkEntry> = {}, toolName = "Bash"): WorkEntry =>
  ({
    id: "c",
    kind: "tool_call",
    toolKind: "command",
    status: "completed",
    toolName,
    command: "cat .env",
    exitCode: 0,
    output: stored(MARKER),
    ...over,
  }) as WorkEntry;

const mcp = (over: Partial<WorkEntry> = {}): WorkEntry =>
  ({
    id: "m",
    kind: "tool_call",
    toolKind: "mcp",
    status: "completed",
    toolName: "mcp__vault__read",
    server: "vault",
    tool: "read",
    output: stored(MARKER),
    ...over,
  }) as WorkEntry;

const failedCommand = (toolName?: string) =>
  command({ status: "failed", exitCode: 1, error: { message: MARKER } }, toolName);

const show = (entry: WorkEntry, open = true) =>
  renderWithClient(<ToolRow sessionId="s1" entry={entry} defaultOpen={open} />);

const expectNothingRaw = () => {
  const text = document.body.textContent ?? "";
  expect(text).not.toContain("REDACTED");
  expect(text).not.toContain("No output");
  expect(text).not.toContain("Waiting for output");
};

afterEach(() => useLocaleStore.getState().setLanguage("en"));

describe("the redaction marker", () => {
  it.each([MARKER, `\n  ${MARKER}\n`, "[REDACTED sha256:0123456789AB]"])(
    "is the whole text in %j",
    (text) => expect(isHiddenMarker(text)).toBe(true),
  );

  it.each([
    undefined,
    "",
    "[REDACTED]",
    "[REDACTED sha256:0123456789a]",
    "[REDACTED sha256:0123456789abc]",
    "[REDACTED sha256:0123456789ag]",
    `token=${MARKER}`,
    `${MARKER}\nok`,
    `${MARKER} ${MARKER}`,
    `${MARKER}\n...`,
  ])("is not the whole text in %j", (text) => expect(isHiddenMarker(text)).toBe(false));
});

describe.each([
  ["claude", "Bash"],
  ["codex", "command_execution"],
  ["agy", "run_command"],
  ["an unknown provider", "acme_shell"],
])("a wholly hidden output from %s", (_, toolName) => {
  it("says why on a command that succeeded", () => {
    show(command({}, toolName));
    expect(screen.getByText(EN)).toBeTruthy();
    expect(screen.getByText("exit 0")).toBeTruthy();
    expect(screen.queryByTestId("tool-call-error-inline")).toBeNull();
    expectNothingRaw();
  });

  it("keeps a failed command failed, with the reason under its row", () => {
    show(failedCommand(toolName), false);
    expect(screen.getByTestId("tool-call-error-inline").textContent).toBe(EN);
    expect(screen.getByText("exit 1")).toBeTruthy();
    expectNothingRaw();
  });

  it("says the reason once when the failed command is open", () => {
    show(failedCommand(toolName));
    expect(screen.getAllByText(EN)).toHaveLength(1);
    expect(screen.getAllByText("exit 1").length).toBeGreaterThan(0);
    expectNothingRaw();
  });

  it("says why while the command still runs", () => {
    show(command({ status: "in_progress", exitCode: undefined }, toolName), false);
    expect(screen.getByText(EN)).toBeTruthy();
    expect(screen.getByText("Running")).toBeTruthy();
    expectNothingRaw();
  });
});

describe("a wholly hidden output on other tools", () => {
  it("notes it on a succeeded MCP row and in its details", () => {
    show(mcp(), false);
    expect(screen.getByText(EN)).toBeTruthy();
    expectNothingRaw();
    fireEvent.click(screen.getByRole("button", { expanded: false }));
    expect(screen.getAllByText(EN)).toHaveLength(2);
    expectNothingRaw();
  });

  it("says it once on a failed MCP row", () => {
    show(mcp({ status: "failed", error: { message: MARKER } }), false);
    expect(screen.getAllByText(EN)).toHaveLength(1);
    expect(screen.getByTestId("tool-call-error-inline").textContent).toBe(EN);
    expectNothingRaw();
  });

  it("keeps a reported error beside the reason", () => {
    show(mcp({ status: "failed", error: { message: "Server closed the connection" } }));
    expect(screen.getByText(EN)).toBeTruthy();
    expect(screen.getByText("Server closed the connection")).toBeTruthy();
    expectNothingRaw();
  });

  it("says why when a failed call has only a hidden error", () => {
    show(mcp({ status: "failed", output: undefined, error: { message: MARKER } }));
    expect(screen.getByText(EN)).toBeTruthy();
    expectNothingRaw();
  });

  it("says why on a file edit", () => {
    show({
      id: "f",
      kind: "tool_call",
      toolKind: "file_edit",
      status: "failed",
      toolName: "Edit",
      changes: [{ path: "/w/.env", change: "modify" }],
      output: stored(MARKER),
      error: { message: MARKER },
    });
    expect(screen.getByText(EN)).toBeTruthy();
    expectNothingRaw();
  });

  it("says only the reason on a file edit whose hidden output was cut", () => {
    show({
      id: "f",
      kind: "tool_call",
      toolKind: "file_edit",
      status: "completed",
      toolName: "Edit",
      changes: [{ path: "/w/.env", change: "modify" }],
      output: { text: MARKER, truncated: true, totalBytes: 2_000_000 },
    });
    expect(screen.getByText(EN)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Show full output" })).toBeNull();
    expectNothingRaw();
  });

  it("speaks Korean when the app does", () => {
    useLocaleStore.getState().setLanguage("ko");
    show(command());
    expect(screen.getByText(KO)).toBeTruthy();
    expectNothingRaw();
  });
});

describe("a cut output that turns out hidden", () => {
  const cut = { text: MARKER, truncated: true, totalBytes: 2_000_000 };

  it("still offers the stored output", () => {
    show(command({ output: cut }));
    expect(screen.getByText(EN)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Show full output" })).toBeTruthy();
    expectNothingRaw();
  });

  it("says why when the loaded output is the marker", async () => {
    const client = createMockClient();
    const getToolOutput = vi.fn(async (_: string, itemId: string) => ({
      itemId,
      text: MARKER,
      totalBytes: MARKER.length,
      truncated: false,
      outputBytes: MARKER.length,
    }));
    renderWithClient(
      <ToolRow
        sessionId="s1"
        entry={command({ output: { ...cut, text: "the last lines\n" } })}
        defaultOpen
      />,
      { ...client, getToolOutput },
    );
    expect(screen.queryByText(EN)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Show full output" }));
    expect(await screen.findByText(EN)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Show less" })).toBeTruthy();
    expectNothingRaw();
  });
});

describe("output the server did not hide as a whole", () => {
  it.each([
    `TOKEN=${MARKER}\ndone`,
    "[REDACTED] in the header [REDACTED]",
    "[INFO] ready [ok]",
    "plain output",
  ])("is shown as it is: %j", (text) => {
    show(command({ output: stored(text) }));
    expect(document.querySelector("pre")?.textContent).toBe(text);
    expect(screen.queryByText(EN)).toBeNull();
  });

  it("keeps a failed command's own error", () => {
    show(
      command({
        status: "failed",
        exitCode: 2,
        output: stored("boom\n"),
        error: { message: "boom" },
      }),
    );
    expect(screen.getByText("boom", { selector: "p" })).toBeTruthy();
    expect(screen.queryByText(EN)).toBeNull();
  });

  it("keeps a hidden first line as the error when the rest of the output is shown", () => {
    show(
      command({
        status: "failed",
        exitCode: 2,
        output: stored(`${MARKER}\nboom\n`),
        error: { message: MARKER },
      }),
    );
    expect(screen.getByText(MARKER, { selector: "p" })).toBeTruthy();
    expect(screen.queryByText(EN)).toBeNull();
  });
});
