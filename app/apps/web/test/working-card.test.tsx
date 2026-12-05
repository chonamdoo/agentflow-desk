import type { Snapshot } from "@codeden/contracts";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { SessionComposer } from "@/components/composer/composer";
import { ApprovalCard } from "@/components/thread/cards/approval-card";
import { FirstMessage } from "@/components/thread/first-message";
import { ThreadView } from "@/components/thread/thread-view";
import { TimelineRowView } from "@/components/thread/timeline-row";
import { Transcript } from "@/components/thread/transcript";
import { WorkGroup } from "@/components/thread/work/work-group";
import {
  deriveWorkingTurn,
  formatWorkingElapsed,
  WorkingCard,
  WorkingRoom,
  type WorkingRoomItem,
  type WorkingStep,
} from "@/components/thread/working-card";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { snapshotKey } from "@/lib/queries";
import { applyAgentEvent, emptyTranscript } from "@/lib/transcript/reducer";
import { renderWithClient } from "./utils";

const FORBIDDEN_COPY_TOKENS = [
  "CodeDen",
  "E-Stop",
  "L0",
  "L1",
  "L2",
  "L3",
  "처리 중",
  "로딩 중",
  "잠시만요",
];

describe("formatWorkingElapsed", () => {
  it("formats sub-minute seconds, tenths when precise, and m:ss at 60s+", () => {
    expect(formatWorkingElapsed(0)).toBe("0초");
    expect(formatWorkingElapsed(3_000)).toBe("3초");
    expect(formatWorkingElapsed(4_200, { precise: true })).toBe("4.2초");
    expect(formatWorkingElapsed(12_400, { precise: true })).toBe("12.4초");
    expect(formatWorkingElapsed(60_000)).toBe("1:00");
    expect(formatWorkingElapsed(72_000)).toBe("1:12");
  });
});

describe("WorkingCard", () => {
  it("renders bot header with knockout-eye character vs plain header without avatar or name", () => {
    const onStop = vi.fn();
    const { rerender } = render(
      <WorkingCard
        bot={{ id: "bot-content", name: "Content Studio" }}
        stage="running_command"
        elapsedMs={9_000}
        onStop={onStop}
        testId="wk-bot"
      />,
    );

    const botCard = screen.getByTestId("wk-bot");
    const botHeader = botCard.querySelector(".wk-hd");
    expect(botHeader?.hasAttribute("data-plain")).toBe(false);
    expect(botCard.querySelector('[data-slot="bot-character"]')).not.toBeNull();
    expect(botCard.querySelector(".who")?.textContent).toBe("Content Studio");
    expect(botCard.querySelector(".el")?.textContent).toBe("9초");
    expect(botCard.querySelector(".st")?.textContent).toBe("작업 중");

    fireEvent.click(within(botCard).getByRole("button", { name: "멈추기" }));
    expect(onStop).toHaveBeenCalledTimes(1);

    rerender(
      <WorkingCard stage="running_command" elapsedMs={9_000} onStop={onStop} testId="wk-plain" />,
    );
    const plainCard = screen.getByTestId("wk-plain");
    const plainHeader = plainCard.querySelector(".wk-hd");
    expect(plainHeader?.hasAttribute("data-plain")).toBe(true);
    expect(plainCard.querySelector('[data-slot="bot-character"]')).toBeNull();
    expect(plainCard.querySelector(".who")).toBeNull();
    expect(plainCard.querySelector(".el")?.textContent).toBe("9초");
  });

  it("renders all 5 working stages accurately", () => {
    const { rerender } = render(
      <WorkingCard
        bot={{ id: "bot-1", name: "Content Studio" }}
        stage="thinking"
        elapsedMs={1_000}
        testId="wk-stage"
      />,
    );
    expect(screen.getByTestId("wk-stage").querySelector(".wk-live")?.textContent).toContain(
      "생각 중…",
    );
    expect(screen.getByTestId("wk-stage").textContent).toContain("무엇을 할지 고르는 중");

    rerender(
      <WorkingCard
        bot={{ id: "bot-1", name: "Content Studio" }}
        stage="reading"
        elapsedMs={4_000}
        testId="wk-stage"
      />,
    );
    expect(screen.getByTestId("wk-stage").querySelector(".wk-live")?.textContent).toContain(
      "파일 읽는 중…",
    );

    rerender(
      <WorkingCard
        bot={{ id: "bot-1", name: "Content Studio" }}
        stage="running_command"
        elapsedMs={9_000}
        steps={[
          { id: "s1", label: "무엇을 할지 고르는 중", status: "done", icon: "think" },
          {
            id: "s2",
            label: "파일 3개 읽음",
            detail: "src/auth/login.tsx · +2",
            status: "done",
            icon: "file",
          },
          {
            id: "s3",
            label: "명령 1개 실행 중",
            detail: "pnpm test",
            status: "running",
            icon: "command",
          },
        ]}
        testId="wk-stage"
      />,
    );
    expect(screen.getByTestId("wk-stage").querySelector(".wk-live")?.textContent).toContain(
      "작업 중…",
    );
    expect(screen.getByTestId("wk-stage").querySelector(".wk-step[data-run]")).not.toBeNull();
    expect(screen.getByTestId("wk-stage").querySelectorAll(".wk-step .ok")).toHaveLength(2);

    rerender(
      <WorkingCard
        bot={{ id: "bot-1", name: "Content Studio" }}
        stage="writing"
        elapsedMs={14_000}
        streamingText="비밀번호 보기 버튼이 안 먹는 원인을 찾았습니다."
        testId="wk-stage"
      />,
    );
    expect(screen.getByTestId("wk-stage").querySelector(".wk-say")?.textContent).toContain(
      "비밀번호 보기 버튼이 안 먹는 원인을 찾았습니다.",
    );
    expect(screen.getByTestId("wk-stage").querySelector(".wk-car")).not.toBeNull();
    expect(screen.getByTestId("wk-stage").querySelector(".wk-live")?.textContent).toContain(
      "쓰는 중…",
    );

    rerender(
      <WorkingCard
        bot={{ id: "bot-1", name: "Content Studio" }}
        stage="done"
        elapsedMs={4_200}
        steps={[{ id: "s1", label: "명령 1개 실행함", status: "done", icon: "command" }]}
        details={{
          commands: ["pnpm test"],
          files: [
            { path: "src/auth/login.tsx", meta: "142줄" },
            { path: "src/auth/usePassword.ts", meta: "38줄" },
            { path: "src/ui/Input.tsx", meta: "96줄" },
          ],
        }}
        testId="wk-stage"
      />,
    );
    const doneCard = screen.getByTestId("wk-stage");
    expect(doneCard.hasAttribute("data-done")).toBe(true);
    expect(doneCard.querySelector('[data-slot="bot-character"]')?.getAttribute("data-state")).toBe(
      "IDLE",
    );
    expect(doneCard.querySelector(".el")?.textContent).toBe("4.2초");
    expect(doneCard.querySelector(".st")?.textContent).toBe("완료 · 명령 1개 · 파일 3개");
    expect(doneCard.querySelector(".wk-steps")).toBeNull();
    expect(doneCard.querySelector(".wk-live")).toBeNull();
  });

  it("ticks elapsed seconds live and transitions to late after 20s of silence", () => {
    vi.useFakeTimers();
    try {
      const start = new Date("2026-11-27T06:00:00.000Z").getTime();
      vi.setSystemTime(start);

      render(
        <WorkingCard
          stage="running_command"
          startedAt={start}
          lastActivityAt={start}
          onStop={() => {}}
          testId="wk-live-timer"
        />,
      );

      expect(screen.getByTestId("wk-live-timer").querySelector(".el")?.textContent).toBe("0초");

      act(() => {
        vi.advanceTimersByTime(5_000);
      });
      expect(screen.getByTestId("wk-live-timer").querySelector(".el")?.textContent).toBe("5초");
      expect(screen.getByTestId("wk-live-timer").hasAttribute("data-late")).toBe(false);

      act(() => {
        vi.advanceTimersByTime(16_000);
      });
      const card = screen.getByTestId("wk-live-timer");
      expect(card.hasAttribute("data-late")).toBe(true);
      expect(card.querySelector(".el")?.textContent).toBe("21초");
      expect(card.querySelector(".st")?.textContent).toBe("응답이 늦습니다");
      expect(within(card).getByRole("button", { name: "멈추기" }).className).toContain("danger");
      expect(card.querySelector('.wk-note[data-k="warn"]')?.textContent).toContain(
        "20초째 아무 소식이 없습니다.",
      );
      expect(card.querySelector(".wk-live")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("renders late, stopped, and failed visual states with notes and retry actions", () => {
    const onRetry = vi.fn();
    const stopSteps: WorkingStep[] = [
      {
        id: "f",
        label: "파일 3개 읽음",
        detail: "src/auth/login.tsx · +2",
        status: "done",
        icon: "file",
      },
      {
        id: "c",
        label: "명령 1개 실행 중",
        detail: "af run check",
        status: "skipped",
        icon: "command",
      },
    ];

    const { rerender } = render(
      <WorkingCard
        bot={{ id: "b1", name: "Content Studio" }}
        status="stopped"
        elapsedMs={28_000}
        steps={stopSteps}
        note={{
          kind: "info",
          emphasis: "저장소는 그대로입니다.",
          text: "읽기까지 끝내고 멈췄습니다.",
        }}
        onRetry={onRetry}
        testId="wk-state"
      />,
    );

    let card = screen.getByTestId("wk-state");
    expect(card.hasAttribute("data-stop")).toBe(true);
    expect(card.querySelector(".st")?.textContent).toBe("사람이 멈췄습니다");
    expect(card.querySelector(".wk-step[data-skip]")).not.toBeNull();
    expect(card.querySelector('.wk-note[data-k="info"]')).not.toBeNull();
    fireEvent.click(within(card).getByRole("button", { name: "다시 하기" }));
    expect(onRetry).toHaveBeenCalledTimes(1);

    rerender(
      <WorkingCard
        bot={{ id: "b1", name: "Content Studio" }}
        status="failed"
        elapsedMs={6_000}
        steps={[
          { id: "f", label: "파일 3개 읽음", status: "done", icon: "file" },
          {
            id: "c",
            label: "명령 1개 실패",
            detail: "종료 코드 127 · command not found",
            status: "failed",
            icon: "command",
          },
        ]}
        note={{
          kind: "bad",
          emphasis: "명령을 찾지 못했습니다.",
          text: "다시 하기를 누르면 같은 자리에서 이어서 합니다.",
        }}
        onRetry={onRetry}
        testId="wk-state"
      />,
    );

    card = screen.getByTestId("wk-state");
    expect(card.hasAttribute("data-fail")).toBe(true);
    expect(card.querySelector(".st")?.textContent).toBe("멈춤 — 명령이 실패했습니다");
    expect(card.querySelector('[data-slot="bot-character"]')?.getAttribute("data-state")).toBe(
      "BLOCKED",
    );
    expect(card.querySelector('.wk-note[data-k="bad"]')?.textContent).toContain(
      "명령을 찾지 못했습니다.",
    );
  });

  it("expands and collapses inline details drawer on 세부 보기 click", () => {
    render(
      <WorkingCard
        bot={{ id: "b1", name: "Content Studio" }}
        status="done"
        elapsedMs={4_200}
        steps={[
          { id: "s1", label: "무엇을 할지 고름", status: "done", icon: "think" },
          {
            id: "s2",
            label: "명령 1개 실행함",
            detail: "종료 코드 0",
            status: "done",
            icon: "command",
          },
        ]}
        details={{
          commands: ["af run check --all --verbose"],
          files: [
            { path: "src/auth/login.tsx", meta: "142줄" },
            { path: "src/ui/Input.tsx", meta: "96줄" },
          ],
          timeSplit: { thinkingSec: 1.1, commandSec: 1.2, writingSec: 1.9 },
        }}
        testId="wk-done"
      />,
    );

    const card = screen.getByTestId("wk-done");
    expect(screen.queryByTestId("working-card-details")).toBeNull();

    const toggle = within(card).getByRole("button", { name: "세부 보기" });
    expect(toggle.getAttribute("aria-expanded")).toBe("false");

    fireEvent.click(toggle);
    const details = screen.getByTestId("working-card-details");
    expect(details.textContent).toContain("af run check --all --verbose");
    expect(details.textContent).toContain("읽은 파일 2개");
    expect(details.textContent).toContain("src/auth/login.tsx");
    expect(details.textContent).toContain("4.2초가 어디에 쓰였나");
    expect(details.textContent).toContain("생각 1.1초");
    expect(details.textContent).toContain("명령 1.2초");
    expect(details.textContent).toContain("쓰기 1.9초");
    expect(within(details).getByRole("button", { name: "복사" })).toBeTruthy();

    fireEvent.click(within(card).getByRole("button", { name: "접기" }));
    expect(screen.queryByTestId("working-card-details")).toBeNull();
  });

  it("renders WorkingRoom with concurrent bots, fixed ask order, per-bot timers, wait state, and room stop", () => {
    const onStopAll = vi.fn();
    const items: WorkingRoomItem[] = [
      {
        id: "bot-a",
        bot: { id: "bot-a", name: "Content Studio" },
        stage: "writing",
        status: "running",
        elapsedMs: 9_000,
      },
      {
        id: "bot-b",
        bot: { id: "bot-b", name: "Coder Bridge" },
        stage: "running_command",
        status: "running",
        elapsedMs: 22_000,
      },
      {
        id: "bot-c",
        bot: { id: "bot-c", name: "Research Watch" },
        stage: "thinking",
        status: "waiting",
        elapsedMs: 0,
      },
    ];

    const { rerender } = render(
      <WorkingRoom roomName="11월 릴리스 룸" items={items} onStopAll={onStopAll} />,
    );

    const room = screen.getByTestId("working-room");
    expect(room.querySelector(".rh .nm")?.textContent).toBe("11월 릴리스 룸");
    expect(room.querySelector(".rh .ct")?.textContent).toContain("2명이 답하는 중");
    fireEvent.click(within(room).getByRole("button", { name: "둘 다 멈추기" }));
    expect(onStopAll).toHaveBeenCalledTimes(1);

    const cards = Array.from(room.querySelectorAll(".rb > .wk"));
    expect(cards).toHaveLength(3);
    expect(cards[0]?.querySelector(".who")?.textContent).toBe("Content Studio");
    expect(cards[0]?.querySelector(".el")?.textContent).toBe("9초");
    expect(cards[1]?.querySelector(".who")?.textContent).toBe("Coder Bridge");
    expect(cards[1]?.querySelector(".el")?.textContent).toBe("22초");
    expect(cards[2]?.hasAttribute("data-wait")).toBe(true);

    const [firstItem, secondItem] = items;
    if (!firstItem || !secondItem) throw new Error("expected room items");
    rerender(
      <WorkingRoom
        roomName="11월 릴리스 룸"
        items={[
          { ...firstItem, status: "done", stage: "done", elapsedMs: 12_400 },
          { ...secondItem, status: "late", elapsedMs: 48_000 },
        ]}
        onStopAll={onStopAll}
      />,
    );
    expect(room.querySelector(".rh .ct")?.textContent).toContain("1명이 답하는 중");
    expect(within(room).getByRole("button", { name: "멈추기" })).toBeTruthy();
    const updated = Array.from(room.querySelectorAll(".rb > .wk"));
    expect(updated[0]?.hasAttribute("data-done")).toBe(true);
    expect(updated[1]?.hasAttribute("data-late")).toBe(true);
  });

  it("integrates with TimelineRowView and deriveWorkingTurn without forbidden tokens or fake progressbars", () => {
    let transcript = emptyTranscript("s-1");
    transcript = applyAgentEvent(
      transcript,
      { type: "thread.started", thread: { id: "th-1" } },
      { ts: "2026-11-27T06:00:00.000Z" },
    );
    transcript = applyAgentEvent(
      transcript,
      { type: "turn.started", threadId: "th-1", turnId: "t-1" },
      { ts: "2026-11-27T06:00:00.000Z" },
    );
    transcript = applyAgentEvent(
      transcript,
      {
        type: "item.completed",
        threadId: "th-1",
        turnId: "t-1",
        item: {
          id: "read-1",
          kind: "tool_call",
          toolKind: "file_read",
          status: "completed",
          toolName: "Read",
          path: "src/auth/login.tsx",
        },
      },
      { ts: "2026-11-27T06:00:02.000Z" },
    );
    transcript = applyAgentEvent(
      transcript,
      {
        type: "item.started",
        threadId: "th-1",
        turnId: "t-1",
        item: {
          id: "cmd-1",
          kind: "tool_call",
          toolKind: "command",
          status: "in_progress",
          toolName: "Bash",
          command: "pnpm test",
        },
      },
      { ts: "2026-11-27T06:00:04.000Z" },
    );

    const turn = transcript.turns["t-1"];
    if (!turn) throw new Error("expected turn t-1");
    const derived = deriveWorkingTurn(transcript, "th-1", turn);
    expect(derived.stage).toBe("running_command");
    expect(derived.steps).toHaveLength(2);
    expect(derived.details?.commands).toEqual(["pnpm test"]);
    expect(derived.details?.files).toEqual([{ path: "src/auth/login.tsx" }]);

    const { container } = renderWithClient(
      <TimelineRowView
        row={{ key: "working:t-1", type: "working", turn }}
        sessionId="s-1"
        transcript={transcript}
        threadId="th-1"
      />,
    );

    const card = screen.getByTestId("working-turn-t-1");
    expect(card.querySelector(".wk-hd")?.hasAttribute("data-plain")).toBe(true);
    expect(within(card).queryByRole("button", { name: /멈추기|Stop/i })).toBeNull();
    expect(card.textContent).toContain("파일 읽음");
    expect(card.textContent).toContain("명령 실행 중");
    expect(container.querySelector('[role="progressbar"]')).toBeNull();
    expect(container.querySelector("progress")).toBeNull();

    const text = container.textContent ?? "";
    for (const token of FORBIDDEN_COPY_TOKENS) {
      expect(text).not.toContain(token);
    }
  });

  it("hides hook_run rows from TimelineRowView, WorkGroup, and Transcript while keeping tool calls", () => {
    const hookRun = {
      id: "hk-1",
      kind: "hook_run" as const,
      status: "completed" as const,
      event: "PreToolUse",
      label: "lint-check",
      outcome: "succeeded" as const,
    };
    const failedHook = {
      id: "hk-2",
      kind: "hook_run" as const,
      status: "failed" as const,
      event: "PostToolUse",
      label: "guard-hook",
      outcome: "failed" as const,
    };
    const cmdCall = {
      id: "cmd-1",
      kind: "tool_call" as const,
      toolKind: "command" as const,
      status: "completed" as const,
      toolName: "Bash",
      command: "pnpm test",
    };
    const readCall = {
      id: "read-1",
      kind: "tool_call" as const,
      toolKind: "file_read" as const,
      status: "completed" as const,
      toolName: "Read",
      path: "src/index.ts",
    };

    const { container: hookRowContainer } = renderWithClient(
      <TimelineRowView row={{ key: "hk-2", type: "hook", item: failedHook }} sessionId="s-1" />,
    );
    expect(hookRowContainer.innerHTML).toBe("");

    const { container: hookOnlyGroup } = renderWithClient(
      <WorkGroup sessionId="s-1" entries={[hookRun, failedHook]} live={false} />,
    );
    expect(hookOnlyGroup.innerHTML).toBe("");

    const { container: singleToolWithHooks } = renderWithClient(
      <WorkGroup sessionId="s-1" entries={[hookRun, cmdCall]} live={false} />,
    );
    expect(singleToolWithHooks.textContent).toContain("pnpm test");
    expect(singleToolWithHooks.textContent).not.toContain("lint-check");

    renderWithClient(
      <WorkGroup sessionId="s-1" entries={[hookRun, cmdCall, readCall]} live={false} />,
    );
    const groupBtn = screen.getByRole("button", { name: /Ran 1 command and read 1 file/ });
    expect(groupBtn.textContent).toContain("2 steps");
    expect(groupBtn.textContent).not.toContain("hook");
    fireEvent.click(groupBtn);
    expect(screen.getByText("src/index.ts")).toBeTruthy();
    expect(screen.queryByText("lint-check")).toBeNull();

    let transcript = emptyTranscript("s-hook");
    transcript = applyAgentEvent(
      transcript,
      { type: "thread.started", thread: { id: "th-hook" } },
      { ts: "2026-11-27T06:00:00.000Z" },
    );
    transcript = applyAgentEvent(
      transcript,
      { type: "turn.started", threadId: "th-hook", turnId: "t-hook" },
      { ts: "2026-11-27T06:00:00.000Z" },
    );
    transcript = applyAgentEvent(
      transcript,
      {
        type: "item.completed",
        threadId: "th-hook",
        turnId: "t-hook",
        item: hookRun,
      },
      { ts: "2026-11-27T06:00:01.000Z" },
    );
    transcript = applyAgentEvent(
      transcript,
      {
        type: "item.completed",
        threadId: "th-hook",
        turnId: "t-hook",
        item: failedHook,
      },
      { ts: "2026-11-27T06:00:02.000Z" },
    );
    transcript = applyAgentEvent(
      transcript,
      {
        type: "item.completed",
        threadId: "th-hook",
        turnId: "t-hook",
        item: {
          id: "msg-1",
          kind: "assistant_message",
          status: "completed",
          text: "완료했습니다.",
        },
      },
      { ts: "2026-11-27T06:00:03.000Z" },
    );
    transcript = applyAgentEvent(
      transcript,
      { type: "turn.completed", threadId: "th-hook", turnId: "t-hook" },
      { ts: "2026-11-27T06:00:04.000Z" },
    );

    const { container: transcriptEl } = renderWithClient(
      <Transcript transcript={transcript} threadId="th-hook" sessionId="s-hook" />,
    );
    expect(transcriptEl.textContent).not.toContain("lint-check");
    expect(transcriptEl.textContent).not.toContain("guard-hook");
  });

  it("hides internal orchestration MCP calls in WorkGroup and Transcript, keeps WorkingCard <=3 deduplicated steps, and places Stop only in the composer", async () => {
    const mcpPmCall = {
      id: "mcp-1",
      kind: "tool_call" as const,
      toolKind: "mcp" as const,
      status: "completed" as const,
      toolName: "mcp__agentflow__message_pm",
      server: "agentflow",
      tool: "message_pm",
    };
    const mcpStatusCall = {
      id: "mcp-2",
      kind: "tool_call" as const,
      toolKind: "mcp" as const,
      status: "completed" as const,
      toolName: "get_all_status",
      server: "codeden",
      tool: "get_all_status",
    };
    const cmdCall1 = {
      id: "cmd-1",
      kind: "tool_call" as const,
      toolKind: "command" as const,
      status: "completed" as const,
      toolName: "Bash",
      command: "git status --short && git diff --stat",
    };
    const cmdCall2 = {
      id: "cmd-2",
      kind: "tool_call" as const,
      toolKind: "command" as const,
      status: "completed" as const,
      toolName: "Bash",
      command: "pnpm test",
    };
    const readCall = {
      id: "read-1",
      kind: "tool_call" as const,
      toolKind: "file_read" as const,
      status: "completed" as const,
      toolName: "Read",
      path: "src/app.ts",
    };
    const editCall = {
      id: "edit-1",
      kind: "tool_call" as const,
      toolKind: "file_edit" as const,
      status: "in_progress" as const,
      toolName: "Edit",
      changes: [{ path: "src/app.ts", change: "modify" as const }],
    };

    const { container: mcpOnlyGroup } = renderWithClient(
      <WorkGroup sessionId="s-1" entries={[mcpPmCall, mcpStatusCall]} live={false} />,
    );
    expect(mcpOnlyGroup.innerHTML).toBe("");

    let transcript = emptyTranscript("s-orch");
    transcript = applyAgentEvent(
      transcript,
      { type: "thread.started", thread: { id: "th-orch" } },
      { ts: "2026-11-27T06:00:00.000Z" },
    );
    transcript = applyAgentEvent(
      transcript,
      { type: "turn.started", threadId: "th-orch", turnId: "t-orch" },
      { ts: "2026-11-27T06:00:00.000Z" },
    );
    for (const [idx, item] of [
      mcpStatusCall,
      mcpPmCall,
      cmdCall1,
      cmdCall2,
      readCall,
      editCall,
    ].entries()) {
      transcript = applyAgentEvent(
        transcript,
        {
          type: item.status === "in_progress" ? "item.started" : "item.completed",
          threadId: "th-orch",
          turnId: "t-orch",
          item,
        },
        { ts: `2026-11-27T06:00:0${idx + 1}.000Z` },
      );
    }

    const turn = transcript.turns["t-orch"];
    if (!turn) throw new Error("expected turn t-orch");
    const derived = deriveWorkingTurn(transcript, "th-orch", turn);
    expect(derived.steps.length).toBeLessThanOrEqual(3);
    expect(derived.steps.map((s) => s.label)).toEqual([
      "명령 실행함",
      "파일 읽음",
      "파일 고치는 중",
    ]);
    for (const step of derived.steps) {
      expect(step.label).not.toContain("mcp__agentflow__");
      expect(step.detail ?? "").not.toContain("git status --short");
    }

    const interrupt = vi.fn(async () => undefined);
    const runningSession = makeSession({
      id: "s-orch",
      projectId: "p-storefront",
      role: "orchestrator",
      status: "running",
      provider: "claude",
      purpose: "Orchestrate task",
      workKey: "role:orchestrator",
    });
    renderWithClient(
      <>
        <TimelineRowView
          row={{ key: "working:t-orch", type: "working", turn }}
          sessionId="s-orch"
          transcript={transcript}
          threadId="th-orch"
        />
        <SessionComposer session={runningSession} running />
      </>,
      { ...createMockClient(), interrupt },
    );
    const card = screen.getByTestId("working-turn-t-orch");
    expect(within(card).queryByRole("button", { name: /멈추기|Stop/i })).toBeNull();
    const stopButtons = screen.getAllByRole("button", { name: /멈추기|Stop/i });
    expect(stopButtons).toHaveLength(1);
    expect(stopButtons[0]?.getAttribute("aria-label")).toBe("답변 멈추기");
    fireEvent.click(stopButtons[0] as HTMLElement);
    await waitFor(() => expect(interrupt).toHaveBeenCalledWith("s-orch"));

    render(<FirstMessage input={{ text: "초기 메시지", attachments: [] }} status="starting" />);
    const firstMsgWorking = screen.getByTestId("first-message-working");
    expect(within(firstMsgWorking).queryByRole("button", { name: /멈추기|Stop/i })).toBeNull();

    const { container: transcriptEl } = renderWithClient(
      <Transcript transcript={transcript} threadId="th-orch" sessionId="s-orch" />,
    );
    expect(transcriptEl.textContent).not.toContain("mcp__agentflow__message_pm");
    expect(transcriptEl.textContent).not.toContain("get_all_status");
  });

  it("synchronizes snapshot inbox state immediately when approving an inline ApprovalCard", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const respond = vi.fn(async () => undefined);
    const openApprovalItem = {
      id: "inbox-app-1",
      kind: "approval" as const,
      status: "open" as const,
      priority: "high" as const,
      notify: "needs_you" as const,
      title: "Run check",
      body: null,
      projectId: "p-1",
      sessionId: "sess-1",
      threadId: "th-1",
      itemId: "item-1",
      requestId: "req-sync-1",
      issue: null,
      pr: null,
      automationRunId: null,
      createdAt: "2026-11-27T06:00:00Z",
      updatedAt: "2026-11-27T06:00:00Z",
      resolvedAt: null,
      resolution: null,
    };

    const client = {
      ...baseClient,
      respond,
      getSnapshot: async (): Promise<Snapshot> => ({
        ...baseSnap,
        inbox: [openApprovalItem],
      }),
    };

    const { queryClient } = renderWithClient(
      <ApprovalCard
        sessionId="sess-1"
        item={{
          id: "item-1",
          kind: "approval_request",
          status: "in_progress",
          requestId: "req-sync-1",
          action: "command",
          title: "Run check",
          options: ["allow_once", "deny"],
        }}
      />,
      client,
    );
    queryClient.setQueryData<Snapshot>(snapshotKey, {
      ...baseSnap,
      inbox: [openApprovalItem],
    });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    fireEvent.click(screen.getByRole("button", { name: /Approve/i }));

    await waitFor(() => {
      expect(respond).toHaveBeenCalledWith("sess-1", "req-sync-1", {
        kind: "approval",
        decision: "allow_once",
      });
    });
    await waitFor(() => {
      const updated = queryClient.getQueryData<Snapshot>(snapshotKey);
      expect(updated?.inbox.find((i) => i.id === "inbox-app-1")?.status).toBe("resolved");
    });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: snapshotKey });
  });

  it("forces Transcript to scroll to bottom and re-enables bottom-stickiness when scrollToBottomSignal increments", async () => {
    let transcript = emptyTranscript("s-scroll");
    transcript = applyAgentEvent(
      transcript,
      { type: "thread.started", thread: { id: "th-scroll" } },
      { ts: "2026-11-27T06:00:00.000Z" },
    );
    transcript = applyAgentEvent(
      transcript,
      { type: "turn.started", threadId: "th-scroll", turnId: "t-scroll-1" },
      { ts: "2026-11-27T06:00:00.000Z" },
    );
    transcript = applyAgentEvent(
      transcript,
      {
        type: "item.completed",
        threadId: "th-scroll",
        turnId: "t-scroll-1",
        item: {
          id: "u-1",
          kind: "user_message",
          status: "completed",
          input: { text: "첫 질문", attachments: [] },
        },
      },
      { ts: "2026-11-27T06:00:01.000Z" },
    );

    const { rerender, client, queryClient } = renderWithClient(
      <Transcript
        transcript={transcript}
        threadId="th-scroll"
        sessionId="s-scroll"
        scrollToBottomSignal={0}
      />,
    );

    const scroller = screen.getByTestId("transcript-scroll") as HTMLDivElement;
    const scrollToMock = vi.fn();
    scroller.scrollTo = scrollToMock;
    Object.defineProperty(scroller, "scrollHeight", { value: 1200, configurable: true });
    Object.defineProperty(scroller, "clientHeight", { value: 300, configurable: true });
    Object.defineProperty(scroller, "scrollTop", {
      value: 100,
      writable: true,
      configurable: true,
    });

    fireEvent.scroll(scroller);
    expect(screen.getByRole("button", { name: /Latest/i })).toBeTruthy();

    scrollToMock.mockClear();
    const { ClientProvider } = await import("@/lib/api");
    const { QueryClientProvider } = await import("@tanstack/react-query");
    const { TooltipProvider } = await import("@/components/ui/tooltip");
    rerender(
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider>
            <Transcript
              transcript={transcript}
              threadId="th-scroll"
              sessionId="s-scroll"
              scrollToBottomSignal={1}
            />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    await waitFor(() => {
      expect(scrollToMock).toHaveBeenCalledWith({ top: 1200, behavior: "auto" });
    });
    expect(screen.queryByRole("button", { name: /Latest/i })).toBeNull();
  });

  it("renders failed steps with failed indicator and never a green checkmark", () => {
    render(
      <WorkingCard
        stage="running_command"
        status="failed"
        elapsedMs={3_000}
        steps={[
          { id: "s-ok", label: "파일 읽음", status: "done", icon: "file" },
          { id: "s-fail", label: "명령 실패", status: "failed", icon: "command" },
        ]}
        testId="wk-step-fail"
      />,
    );
    const card = screen.getByTestId("wk-step-fail");
    const stepRows = card.querySelectorAll(".wk-step");
    expect(stepRows).toHaveLength(2);
    expect(stepRows[0]?.querySelector(".ok")).not.toBeNull();
    expect(stepRows[1]?.hasAttribute("data-fail")).toBe(true);
    expect(stepRows[1]?.querySelector(".ok")).toBeNull();
    expect(stepRows[1]?.querySelector(".fail")).not.toBeNull();
  });

  it("renders exactly one Stop button in ThreadView (composer only) with zero Stop buttons in subagent-wait-strip, queued-messages, or WorkingCard", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const session = makeSession({
      id: "s-unify-thread",
      projectId: "p-storefront",
      role: "agent",
      status: "running",
      provider: "claude",
      purpose: "Verify single composer stop",
      workKey: "issue:unify",
      rootThreadId: "th-unify",
    });
    const interrupt = vi.fn(async () => undefined);
    const client = {
      ...baseClient,
      interrupt,
      getSnapshot: async (): Promise<Snapshot> => ({
        ...baseSnap,
        sessions: [session, ...baseSnap.sessions],
      }),
      getSessionSnapshot: async () => ({
        session,
        seq: 3,
        threads: [
          {
            id: "th-unify",
            sessionId: session.id,
            parentThreadId: null,
            parentItemId: null,
            title: null,
            agentType: null,
            createdAt: "2026-11-27T06:00:00.000Z",
          },
        ],
        turns: [
          {
            id: "t-unify-1",
            threadId: "th-unify",
            sessionId: session.id,
            status: "running" as const,
            kind: "work" as const,
            startedAt: "2026-11-27T06:00:01.000Z",
            completedAt: null,
            error: null,
          },
        ],
        items: [
          {
            sessionId: session.id,
            threadId: "th-unify",
            turnId: "t-unify-1",
            position: 0,
            createdAt: "2026-11-27T06:00:02.000Z",
            updatedAt: "2026-11-27T06:00:02.000Z",
            item: {
              id: "sub-1",
              kind: "subagent" as const,
              status: "in_progress" as const,
              childThreadId: "th-child-1",
              agentType: "explore",
              description: "Inspecting workspace",
            },
          },
        ],
        earlierTurns: 0,
        hasMoreTurns: false,
      }),
      queue: {
        ...baseClient.queue,
        list: async () => [
          {
            id: "q-unify-1",
            sessionId: session.id,
            from: "user" as const,
            input: { text: "Next follow-up", attachments: [] },
            createdAt: "2026-11-27T06:00:03.000Z",
          },
        ],
      },
    };

    renderWithClient(<ThreadView sessionId={session.id} />, client, { withRouter: true });

    const subagentStrip = await screen.findByTestId("subagent-wait-strip");
    expect(within(subagentStrip).queryByRole("button", { name: /Stop|멈추기/i })).toBeNull();

    const queuedTray = await screen.findByTestId("queued-messages");
    expect(within(queuedTray).queryByRole("button", { name: /Stop|멈추기/i })).toBeNull();

    const stopButtons = await screen.findAllByRole("button", { name: /Stop|멈추기/i });
    expect(stopButtons).toHaveLength(1);
    expect(stopButtons[0]?.getAttribute("aria-label")).toBe("답변 멈추기");
    fireEvent.click(stopButtons[0] as HTMLElement);
    await waitFor(() => expect(interrupt).toHaveBeenCalledWith(session.id));
  });
});
