import {
  MAX_COCKPIT_VISIBLE_FILES,
  MAX_WALKTHROUGH_VISIBLE_NODES,
  type WorktreeCockpitSnapshot,
} from "@codeden/contracts/bots";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { WalkthroughSvgGraph } from "../src/components/bots/p45-worktrees/WalkthroughSvgGraph";
import { WorktreeCockpitPanel } from "../src/components/bots/p45-worktrees/WorktreeCockpitPanel";
import { BotsPage } from "../src/routes/bots";
import { useLocaleStore } from "../src/stores/locale";
import { renderWithClient } from "./utils";

function makeSnapshot(nodeCount: number, fileCount: number): WorktreeCockpitSnapshot {
  const nodes = Array.from(
    { length: Math.min(nodeCount, MAX_WALKTHROUGH_VISIBLE_NODES) },
    (_, i) => ({
      nodeId: `node_${i}`,
      label: `Module ${i}`,
      layer: i % 3,
      kind: (i === 0 ? "entry" : i % 2 === 0 ? "guard" : "module") as "entry" | "guard" | "module",
      filePaths: [`src/file_${i}.ts`],
      summary: `Summary for module ${i}`,
    }),
  );
  const files = Array.from({ length: fileCount }, (_, i) => ({
    filePath: `src/file_${i}.ts`,
    status: (i === 1 ? "conflicted" : "modified") as "conflicted" | "modified",
    additions: i + 1,
    deletions: 1,
    summary: `modified (${i + 1}+ / 1-)`,
  }));
  const hunks = [
    {
      hunkId: "hunk_0",
      filePath: "src/file_0.ts",
      header: "@@ -1,2 +1,3 @@",
      additions: 1,
      deletions: 0,
      snippet: "+export const entry = true;",
    },
    {
      hunkId: "hunk_1",
      filePath: "src/file_1.ts",
      header: "@@ -10,2 +10,4 @@",
      additions: 2,
      deletions: 0,
      snippet: "+export const guard = true;",
    },
  ];
  return {
    worktree: {
      worktreeId: "wt_1",
      botId: "bot_1",
      runId: "run_1",
      repoId: "repo_1",
      slug: "wt_cockpit_1",
      canonicalPath: "/desk/bots/bot_1/inspection-checkouts/wt_cockpit_1",
      mirrorRepoPath: "/desk/bots/bot_1/inspection-repos/repo_1.git",
      commitSha: "a".repeat(40),
      status: "ACTIVE",
      lockReason: "inspect",
      createdAt: 1000,
      updatedAt: 1000,
    },
    afCompletionStatus: "run_done_verified",
    afRunId: "af_run_9",
    afRunDoneEventSha256: "b".repeat(64),
    deskPreviewStatus: "conflict_preview",
    conflictPreview: {
      baseCommitSha: "a".repeat(40),
      headCommitSha: "c".repeat(40),
      hasConflicts: true,
      treeSha: "d".repeat(40),
      conflictingPaths: ["src/file_1.ts"],
      files,
      hunks,
    },
    graph: {
      nodes,
      edges: [{ from: "node_0", to: "node_1", relation: "calls" }],
      totalNodeCount: nodeCount,
    },
    followUps: [
      {
        followUpId: "fu_1",
        worktreeId: "wt_1",
        botId: "bot_1",
        repoId: "repo_1",
        rawTask: "Add unit tests for guard",
        rawAcceptance: "pnpm test",
        briefSha256: "e".repeat(64),
        taint: 1,
        approvalId: "appr_1",
        status: "queued",
        delegatedRequestId: null,
        createdAt: 1000,
        dispatchedAt: null,
      },
    ],
    activeCodingSessionId: "sess_live_1",
    ptyViewer: {
      viewerToken: "ptyv_0123456789abcdef",
      sessionId: "sess_live_1",
      generation: 1,
      mode: "read_only",
      issuedAt: 1000,
      expiresAt: 9_999_999,
      detached: false,
    },
  };
}

describe("P4.5-2 WorktreeCockpitPanel & WalkthroughSvgGraph", () => {
  it("caps visible graph nodes and file rows at <= 50, distinguishes af run.done vs Desk preview, filters hunks on node click, and handles human steer + PTY detach", () => {
    const onHumanSteer = vi.fn();
    const onDetachPtyViewer = vi.fn();
    render(
      <WorktreeCockpitPanel
        snapshot={makeSnapshot(65, 80)}
        onHumanSteer={onHumanSteer}
        onDetachPtyViewer={onDetachPtyViewer}
      />,
    );

    expect(screen.getByTestId("af-completion-badge").textContent).toBe("af run.done Verified");
    expect(screen.getByTestId("desk-preview-badge").textContent).toBe("Merge Preview: Conflicts");
    expect(screen.getByTestId("walkthrough-overflow-badge").textContent).toContain("+15 capped");

    const renderedNodes = screen.getAllByTestId(/^walkthrough-node-/);
    expect(renderedNodes.length).toBeLessThanOrEqual(MAX_WALKTHROUGH_VISIBLE_NODES);
    expect(renderedNodes.length).toBe(MAX_WALKTHROUGH_VISIBLE_NODES);

    const renderedFileRows = screen.getAllByTestId("cockpit-file-row");
    expect(renderedFileRows.length).toBe(MAX_COCKPIT_VISIBLE_FILES);

    expect(screen.getAllByTestId("cockpit-hunk-card")).toHaveLength(2);

    fireEvent.click(screen.getByTestId("walkthrough-node-node_1"));
    expect(screen.getByTestId("selected-node-summary").textContent).toContain(
      "Summary for module 1",
    );
    expect(screen.getAllByTestId("cockpit-file-row")).toHaveLength(1);
    expect(screen.getAllByTestId("cockpit-hunk-card")).toHaveLength(1);
    expect(screen.getByTestId("cockpit-hunk-card").textContent).toContain("src/file_1.ts");

    fireEvent.click(screen.getByText("Clear Filter"));
    expect(screen.getAllByTestId("cockpit-hunk-card")).toHaveLength(2);

    expect(screen.getByTestId("followup-queue-list").textContent).toContain("tainted");

    fireEvent.click(screen.getByTestId("detach-pty-viewer-btn"));
    expect(onDetachPtyViewer).toHaveBeenCalledWith("ptyv_0123456789abcdef");

    const input = screen.getByLabelText("Human steer message");
    fireEvent.change(input, { target: { value: "Focus on conflict in file_1" } });
    fireEvent.click(screen.getByText("Steer Active Session"));
    expect(onHumanSteer).toHaveBeenCalledWith("Focus on conflict in file_1");
  });

  afterEach(() => {
    cleanup();
    useLocaleStore.getState().setLanguage("en");
    vi.restoreAllMocks();
  });

  it("localizes WalkthroughSvgGraph in Korean and collapses single-node idle view when collapsibleWhenSingleNode is set", () => {
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });

    const singleNodeGraph: WorktreeCockpitSnapshot["graph"] = {
      nodes: [
        {
          nodeId: "bot:bot-cc",
          label: "Coding Coordinator Bot",
          layer: 0,
          kind: "entry",
          filePaths: ["bots/bot-cc/SOUL.md"],
          summary: "Bot entrypoint",
        },
      ],
      edges: [],
      totalNodeCount: 1,
    };

    const onSelectNode = vi.fn();
    const { rerender } = render(
      <WalkthroughSvgGraph
        graph={singleNodeGraph}
        selectedNodeId={null}
        onSelectNode={onSelectNode}
        collapsibleWhenSingleNode
        showGuideAndDetail
      />,
    );

    const disclosure = screen.getByTestId("walkthrough-disclosure") as HTMLDetailsElement;
    expect(disclosure.open).toBe(false);
    expect(disclosure.textContent).toContain("봇 구조 그래프 (1 / 1 노드)");
    expect(disclosure.textContent).toContain("그래프 펼치기");
    const legend = screen.getByTestId("walkthrough-stage-legend");
    expect(legend.textContent).toContain("본체");
    expect(legend.textContent).toContain("1개 활성");
    expect(legend.textContent).toContain("가드");
    expect(legend.textContent).toContain("권한 탭에서 설정");
    expect(legend.textContent).toContain("실행");
    expect(legend.textContent).toContain("작업 실행 시 생성");
    expect(legend.textContent).toContain("산출물");
    expect(legend.textContent).toContain("페이지");
    expect(screen.getByTestId("walkthrough-node-bot:bot-cc").textContent).toContain(
      "Coding Coordinator Bot",
    );
    expect(screen.getByTestId("walkthrough-node-bot:bot-cc").textContent).toContain("본체 (1)");
    expect(screen.getByTestId("walkthrough-node-bot:bot-cc").textContent).toContain("자동");

    rerender(
      <WalkthroughSvgGraph
        graph={singleNodeGraph}
        selectedNodeId="bot:bot-cc"
        onSelectNode={onSelectNode}
        collapsibleWhenSingleNode
        showGuideAndDetail
      />,
    );

    const detail = screen.getByTestId("walkthrough-selected-detail");
    expect(detail.textContent).toContain("Coding Coordinator Bot");
    expect(detail.textContent).toContain("자동 실행 단계");
    expect(detail.textContent).toContain("bots/bot-cc/SOUL.md");

    rerender(
      <WalkthroughSvgGraph
        graph={makeSnapshot(3, 1).graph}
        selectedNodeId={null}
        onSelectNode={onSelectNode}
        collapsibleWhenSingleNode
        showGuideAndDetail
      />,
    );

    expect(screen.queryByTestId("walkthrough-disclosure")).toBeNull();
    expect(screen.getByText("봇 구조 그래프 (3 / 3 노드)")).toBeTruthy();
  });

  it("wires BotsPage WorktreeCockpitPanel human steer to POST /api/sessions/:id/messages with whenBusy=steer (D-07)", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (url) => {
      const target = String(url);
      if (target.endsWith("/api/sessions/sess_live_1/messages")) {
        return new Response(JSON.stringify({ status: "steered" }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      if (target.endsWith("/api/bots/status")) {
        return new Response(
          JSON.stringify({ estop: false, runDriverRunning: true, classBEnabled: false }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return new Response(JSON.stringify({ bots: [] }), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });
    const onHumanSteer = vi.fn();

    renderWithClient(<BotsPage initialWorktree={makeSnapshot(3, 2)} onHumanSteer={onHumanSteer} />);

    const input = screen.getByLabelText("Human steer message");
    fireEvent.change(input, { target: { value: "Check test failure before commit" } });
    fireEvent.click(screen.getByText("Steer Active Session"));

    await waitFor(() => {
      expect(onHumanSteer).toHaveBeenCalledWith("sess_live_1", "Check test failure before commit");
    });
    const steerCall = fetchSpy.mock.calls.find(([url]) =>
      String(url).endsWith("/api/sessions/sess_live_1/messages"),
    );
    expect(steerCall).toBeDefined();
    expect(steerCall?.[1]?.method).toBe("POST");
    expect(JSON.parse(String(steerCall?.[1]?.body))).toEqual({
      input: { text: "Check test failure before commit" },
      whenBusy: "steer",
    });
  });
});
