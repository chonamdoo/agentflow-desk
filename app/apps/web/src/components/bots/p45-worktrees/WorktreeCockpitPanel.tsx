import {
  MAX_COCKPIT_VISIBLE_FILES,
  MAX_FOLLOW_UPS_PER_WORKTREE,
  type WorktreeCockpitSnapshot,
} from "@codeden/contracts/bots";
import { useMemo, useState } from "react";
import {
  AF_BTN_ACTION,
  AF_BTN_SECONDARY,
  AF_INPUT_CLASS,
  AF_SURFACE_CARD,
  AF_SURFACE_WELL,
  type ToneKey,
  tonePillStyle,
  toneSurfaceStyle,
} from "../bot-design-tokens";
import { WalkthroughSvgGraph } from "./WalkthroughSvgGraph";

export interface WorktreeCockpitPanelProps {
  snapshot: WorktreeCockpitSnapshot;
  onHumanSteer?: (message: string) => void;
  onDetachPtyViewer?: (viewerToken: string) => void;
}

const AF_STATUS_LABELS: Record<WorktreeCockpitSnapshot["afCompletionStatus"], string> = {
  pending: "af Pending",
  running: "af Running",
  run_done_verified: "af run.done Verified",
  failed: "af Failed",
  aborted: "af Aborted",
};

const AF_STATUS_TONES: Record<WorktreeCockpitSnapshot["afCompletionStatus"], ToneKey> = {
  pending: "idle",
  running: "running",
  run_done_verified: "done",
  failed: "failed",
  aborted: "refusal",
};

const MERGE_PREVIEW_LABELS: Record<WorktreeCockpitSnapshot["deskPreviewStatus"], string> = {
  none: "Merge Preview: None",
  clean_preview: "Merge Preview: Clean Merge",
  conflict_preview: "Merge Preview: Conflicts",
  quarantined: "Merge Preview: Quarantined",
};

const MERGE_PREVIEW_TONES: Record<WorktreeCockpitSnapshot["deskPreviewStatus"], ToneKey> = {
  none: "idle",
  clean_preview: "done",
  conflict_preview: "needs",
  quarantined: "taint",
};

export function WorktreeCockpitPanel({
  snapshot,
  onHumanSteer,
  onDetachPtyViewer,
}: WorktreeCockpitPanelProps) {
  const [selectedNodeId, setSelectedNodeId] = useState<string | null>(null);
  const [pageIndex, setPageIndex] = useState(0);
  const [steerInput, setSteerInput] = useState("");

  const selectedNode = useMemo(() => {
    if (!selectedNodeId) {
      return null;
    }
    return snapshot.graph.nodes.find((n) => n.nodeId === selectedNodeId) ?? null;
  }, [selectedNodeId, snapshot.graph.nodes]);

  const filteredFiles = useMemo(() => {
    const allFiles = snapshot.conflictPreview?.files ?? [];
    if (!selectedNode) {
      return allFiles;
    }
    const allowed = new Set(selectedNode.filePaths);
    return allFiles.filter((file) => allowed.has(file.filePath));
  }, [selectedNode, snapshot.conflictPreview]);

  const filteredHunks = useMemo(() => {
    const allHunks = snapshot.conflictPreview?.hunks ?? [];
    if (!selectedNode) {
      return allHunks;
    }
    const allowed = new Set(selectedNode.filePaths);
    return allHunks.filter((hunk) => allowed.has(hunk.filePath));
  }, [selectedNode, snapshot.conflictPreview]);

  const totalPages = Math.max(1, Math.ceil(filteredFiles.length / MAX_COCKPIT_VISIBLE_FILES));
  const clampedPage = Math.min(pageIndex, totalPages - 1);
  const visibleFiles = useMemo(() => {
    const start = clampedPage * MAX_COCKPIT_VISIBLE_FILES;
    return filteredFiles.slice(start, start + MAX_COCKPIT_VISIBLE_FILES);
  }, [clampedPage, filteredFiles]);

  const visibleFollowUps = snapshot.followUps.slice(0, MAX_FOLLOW_UPS_PER_WORKTREE);
  const canSteer = Boolean(snapshot.activeCodingSessionId && onHumanSteer);

  const handleSelectNode = (nodeId: string | null) => {
    setSelectedNodeId(nodeId);
    setPageIndex(0);
  };

  return (
    <div className="flex flex-col gap-4" data-testid="worktree-cockpit-panel">
      <header
        className={`flex flex-wrap items-center justify-between gap-2 p-4 ${AF_SURFACE_CARD}`}
      >
        <div>
          <h2 className="text-[15px] font-semibold tracking-tight text-foreground">
            {snapshot.worktree.slug}
          </h2>
          <p className="font-mono text-[11px] text-muted-foreground">
            {snapshot.worktree.canonicalPath}
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2 text-xs">
          <span
            data-testid="af-completion-badge"
            style={tonePillStyle(AF_STATUS_TONES[snapshot.afCompletionStatus])}
            className="rounded-full px-2.5 py-0.5 text-[11px] font-semibold"
          >
            {AF_STATUS_LABELS[snapshot.afCompletionStatus]}
          </span>
          <span
            data-testid="desk-preview-badge"
            style={tonePillStyle(MERGE_PREVIEW_TONES[snapshot.deskPreviewStatus])}
            className="rounded-full px-2.5 py-0.5 text-[11px] font-semibold"
          >
            {MERGE_PREVIEW_LABELS[snapshot.deskPreviewStatus]}
          </span>
          {snapshot.ptyViewer && !snapshot.ptyViewer.detached ? (
            <button
              type="button"
              data-testid="detach-pty-viewer-btn"
              onClick={() => onDetachPtyViewer?.(snapshot.ptyViewer?.viewerToken ?? "")}
              className={`${AF_BTN_SECONDARY} px-2.5 py-1 text-[11px]`}
            >
              Detach Read-Only PTY
            </button>
          ) : null}
        </div>
      </header>

      <WalkthroughSvgGraph
        graph={snapshot.graph}
        selectedNodeId={selectedNodeId}
        onSelectNode={handleSelectNode}
      />

      {selectedNode ? (
        <div
          data-testid="selected-node-summary"
          style={toneSurfaceStyle("running")}
          className="rounded-[12px] p-3 text-xs text-foreground"
        >
          <span className="font-semibold">{selectedNode.label}: </span>
          <span>{selectedNode.summary}</span>
        </div>
      ) : null}

      <section aria-label="Changed files" className={`p-4 ${AF_SURFACE_CARD}`}>
        <div className="mb-2.5 flex items-center justify-between text-xs">
          <span className="font-semibold text-foreground">
            Changed Files ({visibleFiles.length} shown / {filteredFiles.length} total)
          </span>
          {totalPages > 1 ? (
            <div className="flex items-center gap-2">
              <button
                type="button"
                disabled={clampedPage === 0}
                onClick={() => setPageIndex(Math.max(0, clampedPage - 1))}
                className={`${AF_BTN_SECONDARY} px-2 py-0.5 text-[11px]`}
              >
                Prev
              </button>
              <span className="font-mono text-[11px] text-muted-foreground tabular-nums">
                {clampedPage + 1} / {totalPages}
              </span>
              <button
                type="button"
                disabled={clampedPage >= totalPages - 1}
                onClick={() => setPageIndex(Math.min(totalPages - 1, clampedPage + 1))}
                className={`${AF_BTN_SECONDARY} px-2 py-0.5 text-[11px]`}
              >
                Next
              </button>
            </div>
          ) : null}
        </div>
        <div className="overflow-x-auto">
          <ul
            data-testid="cockpit-file-list"
            className={`${AF_SURFACE_WELL} divide-y divide-[var(--line,var(--border))] px-3 text-xs`}
          >
            {visibleFiles.map((file) => (
              <li
                key={file.filePath}
                data-testid="cockpit-file-row"
                className="flex flex-wrap items-center justify-between gap-2 py-2"
              >
                <span className="min-w-0 font-mono break-all text-foreground">{file.filePath}</span>
                <span className="shrink-0 font-mono text-[11px] text-muted-foreground">
                  {file.summary}
                </span>
              </li>
            ))}
          </ul>
        </div>
      </section>

      <section aria-label="Diff hunks" className={`p-4 ${AF_SURFACE_CARD}`}>
        <div className="mb-2.5 flex items-center justify-between text-xs">
          <h3 className="font-semibold text-foreground">
            Diff Hunks ({Math.min(filteredHunks.length, MAX_COCKPIT_VISIBLE_FILES)} shown /{" "}
            {filteredHunks.length} total)
          </h3>
          <div className="flex items-center gap-2">
            {snapshot.conflictPreview?.truncatedFiles ? (
              <span
                data-testid="file-overflow-badge"
                style={tonePillStyle("needs")}
                className="rounded-full px-2.5 py-0.5 text-[11px] font-semibold"
              >
                File list truncated
              </span>
            ) : null}
            {filteredHunks.length > MAX_COCKPIT_VISIBLE_FILES ||
            snapshot.conflictPreview?.truncatedHunks ? (
              <span
                data-testid="hunk-overflow-badge"
                style={tonePillStyle("needs")}
                className="rounded-full px-2.5 py-0.5 text-[11px] font-semibold"
              >
                {filteredHunks.length > MAX_COCKPIT_VISIBLE_FILES
                  ? `+${filteredHunks.length - MAX_COCKPIT_VISIBLE_FILES} more hunks`
                  : "Additional hunks truncated"}
              </span>
            ) : null}
          </div>
        </div>
        <div data-testid="cockpit-hunk-list" className="flex flex-col gap-2.5">
          {filteredHunks.slice(0, MAX_COCKPIT_VISIBLE_FILES).map((hunk) => (
            <article
              key={hunk.hunkId}
              data-testid="cockpit-hunk-card"
              className="overflow-hidden rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))]"
            >
              <div className="flex items-center justify-between border-b border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-3 py-2 font-mono text-[11px]">
                <span className="font-semibold text-foreground">{hunk.filePath}</span>
                <span className="text-muted-foreground">{hunk.header}</span>
              </div>
              <pre className="overflow-x-auto px-3 py-2 font-mono text-[11px] leading-[1.7] text-foreground">
                {hunk.snippet}
              </pre>
            </article>
          ))}
        </div>
      </section>

      <section aria-label="Queued follow-ups" className={`p-4 ${AF_SURFACE_CARD}`}>
        <h3 className="mb-2.5 text-xs font-semibold text-foreground">
          Follow-Up Queue ({visibleFollowUps.length} / {MAX_FOLLOW_UPS_PER_WORKTREE})
        </h3>
        <ul
          data-testid="followup-queue-list"
          className={`${AF_SURFACE_WELL} divide-y divide-[var(--line,var(--border))] px-3 text-xs`}
        >
          {visibleFollowUps.map((item) => (
            <li key={item.followUpId} className="flex items-center justify-between gap-2 py-2">
              <span className="text-foreground">{item.rawTask}</span>
              <span
                style={tonePillStyle(item.taint === 1 ? "taint" : "done")}
                className="shrink-0 rounded-full px-2.5 py-0.5 font-mono text-[10.5px] font-semibold"
              >
                {item.taint === 1 ? "tainted" : "clean"} · {item.status}
              </span>
            </li>
          ))}
        </ul>
      </section>

      <form
        aria-label="Human-only active session steer"
        className={`flex items-center gap-2 p-3 ${AF_SURFACE_CARD}`}
        onSubmit={(e) => {
          e.preventDefault();
          const trimmed = steerInput.trim();
          if (!canSteer || trimmed.length === 0) {
            return;
          }
          onHumanSteer?.(trimmed);
          setSteerInput("");
        }}
      >
        <input
          type="text"
          aria-label="Human steer message"
          value={steerInput}
          onChange={(e) => setSteerInput(e.target.value)}
          disabled={!canSteer}
          placeholder="Human-only steer active coding session..."
          className={`${AF_INPUT_CLASS} flex-1`}
        />
        <button
          type="submit"
          disabled={!canSteer || steerInput.trim().length === 0}
          className={AF_BTN_ACTION}
        >
          Steer Active Session
        </button>
      </form>
    </div>
  );
}
