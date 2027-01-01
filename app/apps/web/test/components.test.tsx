import type { ItemOf } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ConflictCard } from "@/components/project/conflict-card";
import { ApprovalCard } from "@/components/thread/cards/approval-card";
import { QuestionCard } from "@/components/thread/cards/question-card";
import { SubagentCard } from "@/components/thread/cards/subagent-card";
import { usageKeys } from "@/components/usage/api";
import { mockUsageApi } from "@/components/usage/mock-data";
import { createMockClient } from "@/lib/api/mock";
import { conflicts } from "@/lib/api/mock/fixtures/sessions";
import { renderWithClient } from "./utils";

const approval: ItemOf<"approval_request"> = {
  id: "ap",
  kind: "approval_request",
  status: "in_progress",
  requestId: "req-1",
  action: "git_destructive",
  title: "Force push to main",
  reason: "Rewrites history",
  command: "git push --force",
  options: ["allow_once", "allow_session", "deny"],
};

describe("ApprovalCard", () => {
  it("sends the chosen decision", async () => {
    const client = createMockClient();
    const respond = vi.spyOn(client, "respond").mockResolvedValue();
    renderWithClient(<ApprovalCard item={approval} sessionId="s1" />, client);
    expect(screen.getByText("Force push to main")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Always allow this session/ }));
    await waitFor(() =>
      expect(respond).toHaveBeenCalledWith("s1", "req-1", {
        kind: "approval",
        decision: "allow_session",
      }),
    );
  });

  it("shows the decision once resolved", () => {
    renderWithClient(
      <ApprovalCard item={{ ...approval, status: "declined", decision: "deny" }} sessionId="s1" />,
    );
    expect(screen.getByText("Denied")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Approve/ })).toBeNull();
  });
});

describe("ApprovalCard for a plan", () => {
  const planApproval: ItemOf<"approval_request"> = {
    id: "ap-plan",
    kind: "approval_request",
    status: "in_progress",
    requestId: "req-plan",
    action: "plan",
    title: "Approve the plan and start implementing",
    options: ["allow_once", "deny"],
  };

  it("approves the plan", async () => {
    const client = createMockClient();
    const respond = vi.spyOn(client, "respond").mockResolvedValue();
    renderWithClient(<ApprovalCard item={planApproval} sessionId="s1" />, client);
    expect(screen.getByText("계획 준비됨")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Always allow/ })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /계획 승인/ }));
    await waitFor(() =>
      expect(respond).toHaveBeenCalledWith("s1", "req-plan", {
        kind: "approval",
        decision: "allow_once",
      }),
    );
  });

  it("keeps planning with feedback", async () => {
    const client = createMockClient();
    const respond = vi.spyOn(client, "respond").mockResolvedValue();
    renderWithClient(<ApprovalCard item={planApproval} sessionId="s1" />, client);
    fireEvent.click(screen.getByRole("button", { name: /계속 계획하기/ }));
    fireEvent.change(screen.getByLabelText("계획에 대한 의견"), {
      target: { value: "Split step 2" },
    });
    fireEvent.click(screen.getByRole("button", { name: /계속 계획하기/ }));
    await waitFor(() =>
      expect(respond).toHaveBeenCalledWith("s1", "req-plan", {
        kind: "approval",
        decision: "deny",
        message: "Split step 2",
      }),
    );
  });
});

describe("QuestionCard", () => {
  it("collects options and free text, then answers", async () => {
    const client = createMockClient();
    const respond = vi.spyOn(client, "respond").mockResolvedValue();
    const item: ItemOf<"user_question"> = {
      id: "q",
      kind: "user_question",
      status: "in_progress",
      requestId: "req-q",
      questions: [
        {
          id: "a",
          question: "Strategy?",
          options: [{ label: "Backoff" }, { label: "Fixed" }],
          multiSelect: false,
          allowFreeText: false,
        },
        { id: "b", question: "Then?", options: [], multiSelect: false, allowFreeText: true },
      ],
    };
    renderWithClient(<QuestionCard item={item} sessionId="s1" />, client);
    const next = screen.getByRole("button", { name: "다음" }) as HTMLButtonElement;
    expect(next.disabled).toBe(true);
    expect(screen.queryByRole("button", { name: "닫기" })).toBeNull();
    fireEvent.click(screen.getByRole("radio", { name: /Backoff/ }));
    expect(next.disabled).toBe(false);
    fireEvent.click(next);
    const send = screen.getByRole("button", { name: "답변 보내기" }) as HTMLButtonElement;
    expect(send.disabled).toBe(true);
    fireEvent.change(screen.getByPlaceholderText("기타 답변"), {
      target: { value: "Dead-letter it" },
    });
    expect(send.disabled).toBe(false);
    fireEvent.click(send);
    await waitFor(() =>
      expect(respond).toHaveBeenCalledWith("s1", "req-q", {
        kind: "answer",
        answers: { a: ["Backoff"], b: ["Dead-letter it"] },
      }),
    );
  });

  it("lets the user dismiss an MCP server's form without filling it in", async () => {
    const client = createMockClient();
    const respond = vi.spyOn(client, "respond").mockResolvedValue();
    const item: ItemOf<"user_question"> = {
      id: "q",
      kind: "user_question",
      status: "in_progress",
      requestId: "req-form",
      mcpServer: "deploy",
      questions: [
        {
          id: "environment",
          header: "Environment",
          question: "deploy asks: Where should I deploy?",
          options: [{ label: "Staging" }, { label: "Production" }],
          multiSelect: false,
          allowFreeText: false,
        },
        {
          id: "token",
          question: "Deploy token",
          options: [],
          multiSelect: false,
          allowFreeText: true,
        },
      ],
    };
    renderWithClient(<QuestionCard item={item} sessionId="s1" />, client);
    expect(screen.getByText(/답변은 deploy로 전달돼요/)).toBeTruthy();
    const next = screen.getByRole("button", { name: "다음" }) as HTMLButtonElement;
    expect(next.disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "닫기" }));
    await waitFor(() => expect(respond).toHaveBeenCalledWith("s1", "req-form", { kind: "cancel" }));
    expect(respond).toHaveBeenCalledTimes(1);
  });

  /** Classes on `el` or its ancestors (up to the rendered card) that stop text from wrapping. */

  afterEach(() => vi.restoreAllMocks());
});

/** A subagent card whose item the test can replace (`bind` hands out the setter). */
function LiveSubagentCard({
  initial,
  bind,
}: {
  initial: ItemOf<"subagent">;
  bind: (replace: (item: ItemOf<"subagent">) => void) => void;
}) {
  const [item, setItem] = useState(initial);
  bind(setItem);
  return <SubagentCard item={item} sessionId="s1" />;
}

describe("SubagentCard", () => {
  const sub: ItemOf<"subagent"> = {
    id: "sa",
    kind: "subagent",
    status: "completed",
    childThreadId: "s1:thread-sa",
    agentType: "Explore",
    description: "Find the flaky test",
    summary: "Found it in useCart.test.ts",
  };

  describe("cost", () => {
    const usage = [
      {
        model: "claude-haiku-5-5",
        inputTokens: 1_200,
        outputTokens: 300,
        cacheReadTokens: 40_000,
        cacheWriteTokens: 15_000,
      },
    ];
    const stats = { totalTokens: 48_213, toolUses: 23, durationMs: 72_000, usage };
    const priced = (costUsd: number, model = usage[0]) => ({
      sessionId: "s1",
      totals: {
        inputTokens: 0,
        outputTokens: 0,
        cacheReadTokens: 0,
        cacheWriteTokens: 0,
        reasoningTokens: 0,
        displayOutputTokens: 0,
        totalTokens: 0,
        unknownTokenTurns: 0,
        costUsd: 0,
        estimatedCostUsd: 0,
        unpricedTurns: 0,
        turns: 0,
        sessions: 1,
        cacheHitRate: null,
      },
      billing: "subscription" as const,
      turns: [],
      subagents: [
        {
          itemId: "sa",
          costUsd,
          costSource: "estimated" as const,
          models: [
            {
              ...(model as (typeof usage)[number]),
              label: "Haiku 5.5",
              reasoningTokens: 0,
              costUsd,
              costSource: "estimated" as const,
            },
          ],
        },
      ],
    });
    afterEach(() => vi.restoreAllMocks());

    /** The card with an item the test replaces, as live events replace it. */
    function liveCard(initial: ItemOf<"subagent">) {
      let replace: (item: ItemOf<"subagent">) => void = () => {};
      const rendered = renderWithClient(
        <LiveSubagentCard
          initial={initial}
          bind={(set) => {
            replace = set;
          }}
        />,
      );
      return { ...rendered, update: (item: ItemOf<"subagent">) => act(() => replace(item)) };
    }
    const withUsage = (over: Partial<(typeof usage)[number]>) => {
      const entry = { ...(usage[0] as (typeof usage)[number]), ...over };
      return { item: { ...sub, stats: { ...stats, usage: [entry] } }, entry };
    };

    it("prices final figures that arrive while an older request is still running", async () => {
      const early = withUsage({ outputTokens: 1 });
      const final = withUsage({ outputTokens: 77 });
      let release: (value: ReturnType<typeof priced>) => void = () => {};
      const running = new Promise<ReturnType<typeof priced>>((resolve) => {
        release = resolve;
      });
      const session = vi
        .spyOn(mockUsageApi, "session")
        .mockResolvedValueOnce(priced(0.01, early.entry))
        .mockImplementationOnce(() => running)
        .mockResolvedValue(priced(0.02, final.entry));
      const { update, queryClient } = liveCard(early.item);
      expect(await screen.findByText(/≈ \$0\.010 · 48\.2k tokens/)).toBeTruthy();

      // Something else (the session header) fetches the session's usage again...
      void queryClient.invalidateQueries({ queryKey: usageKeys.session("s1") });
      await waitFor(() => expect(session).toHaveBeenCalledTimes(2));
      // ...and the run's final figures arrive before that request returns the old prices.
      update(final.item);
      release(priced(0.01, early.entry));

      expect(await screen.findByText(/≈ \$0\.020 · 48\.2k tokens/)).toBeTruthy();
      expect(session).toHaveBeenCalledTimes(3);
    });

    it("shows no cost while running, nor when nothing could be priced", async () => {
      const base = priced(0);
      const [cost] = base.subagents;
      if (!cost) throw new Error("fixture missing");
      const session = vi.spyOn(mockUsageApi, "session").mockResolvedValue({
        ...base,
        subagents: [
          {
            ...cost,
            costSource: "unpriced",
            models: cost.models.map((m) => ({ ...m, costSource: "unpriced" as const })),
          },
        ],
      });
      const running = { ...sub, status: "in_progress" as const, stats };
      const { unmount } = renderWithClient(<SubagentCard item={running} sessionId="s1" />);
      expect(screen.queryByText(/\$/)).toBeNull();
      expect(session).not.toHaveBeenCalled();
      unmount();
      renderWithClient(<SubagentCard item={{ ...sub, stats }} sessionId="s1" />);
      const figures = screen.getByText("· 48.2k tokens · 23 tool calls · 1m 12s");
      await waitFor(() =>
        expect(figures.getAttribute("title")).toMatch(
          /Not priced: no price for claude-haiku-5-5|미집계: claude-haiku-5-5 가격 없음/,
        ),
      );
      expect(figures.textContent).not.toContain("$");
    });
  });
});

describe("ConflictCard", () => {
  it("offers wait, join, skip and force", async () => {
    const client = createMockClient();
    const conflict = conflicts[0];
    if (!conflict) throw new Error("fixture missing");
    const resolve = vi
      .spyOn(client, "resolveConflict")
      .mockResolvedValue({ conflict, result: { status: "skipped" } });
    renderWithClient(<ConflictCard conflict={conflict} />, client, { withRouter: true });
    fireEvent.click(await screen.findByRole("button", { name: /Join/ }));
    await waitFor(() =>
      expect(resolve).toHaveBeenCalledWith("cf-audit", {
        resolution: "join",
        sessionId: "s-audit",
      }),
    );
    fireEvent.click(screen.getByRole("button", { name: /Force/ }));
    const start = screen.getByRole("button", { name: "Start anyway" }) as HTMLButtonElement;
    expect(start.disabled).toBe(true);
  });
});
