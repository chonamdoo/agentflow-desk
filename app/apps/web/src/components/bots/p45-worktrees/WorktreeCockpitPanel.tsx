import { useMemo, useState } from "react";
import {
  MAX_COCKPIT_VISIBLE_FILES,
  MAX_FOLLOW_UPS_PER_WORKTREE,
  type WorktreeCockpitSnapshot,
} from "../../../../../../packages/contracts/src/p45-worktrees";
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

const DESK_PREVIEW_LABELS: Record<WorktreeCockpitSnapshot["deskPreviewStatus"], string> = {
  none: "Desk Preview: None",
  clean_preview: "Desk Preview: Clean Merge",
  conflict_preview: "Desk Preview: Conflicts",
  quarantined: "Desk Preview: Quarantined",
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
      <header className="flex flex-wrap items-center justify-between gap-2 rounded border p-3">
        <div>
          <h2 className="text-sm font-semibold">{snapshot.worktree.slug}</h2>
          <p className="text-xs text-slate-600">{snapshot.worktree.canonicalPath}</p>
        </div>
        <div className="flex flex-wrap items-center gap-2 text-xs">
          <span
            data-testid="af-completion-badge"
            className="rounded bg-emerald-100 px-2 py-0.5 font-medium text-emerald-900"
          >
            {AF_STATUS_LABELS[snapshot.afCompletionStatus]}
          </span>
          <span
            data-testid="desk-preview-badge"
            className="rounded bg-slate-100 px-2 py-0.5 font-medium text-slate-800"
          >
            {DESK_PREVIEW_LABELS[snapshot.deskPreviewStatus]}
          </span>
          {snapshot.ptyViewer && !snapshot.ptyViewer.detached ? (
            <button
              type="button"
              data-testid="detach-pty-viewer-btn"
              onClick={() => onDetachPtyViewer?.(snapshot.ptyViewer?.viewerToken ?? "")}
              className="rounded border px-2 py-0.5"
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
        <div data-testid="selected-node-summary" className="rounded border bg-blue-50 p-2 text-xs">
          <span className="font-semibold">{selectedNode.label}: </span>
          <span>{selectedNode.summary}</span>
        </div>
      ) : null}

      <section aria-label="Changed files" className="rounded border p-3">
        <div className="mb-2 flex items-center justify-between text-xs">
          <span className="font-semibold">
            Changed Files ({visibleFiles.length} shown / {filteredFiles.length} total)
          </span>
          {totalPages > 1 ? (
            <div className="flex items-center gap-2">
              <button
                type="button"
                disabled={clampedPage === 0}
                onClick={() => setPageIndex(Math.max(0, clampedPage - 1))}
                className="rounded border px-2 py-0.5"
              >
                Prev
              </button>
              <span>
                {clampedPage + 1} / {totalPages}
              </span>
              <button
                type="button"
                disabled={clampedPage >= totalPages - 1}
                onClick={() => setPageIndex(Math.min(totalPages - 1, clampedPage + 1))}
                className="rounded border px-2 py-0.5"
              >
                Next
              </button>
            </div>
          ) : null}
        </div>
        <ul data-testid="cockpit-file-list" className="divide-y text-xs">
          {visibleFiles.map((file) => (
            <li
              key={file.filePath}
              data-testid="cockpit-file-row"
              className="flex items-center justify-between py-1"
            >
              <span className="font-mono">{file.filePath}</span>
              <span className="text-slate-600">{file.summary}</span>
            </li>
          ))}
        </ul>
      </section>

      <section aria-label="Diff hunks" className="rounded border p-3">
        <div className="mb-2 flex items-center justify-between text-xs">
          <h3 className="font-semibold">
            Diff Hunks ({Math.min(filteredHunks.length, MAX_COCKPIT_VISIBLE_FILES)} shown /{" "}
            {filteredHunks.length} total)
          </h3>
          <div className="flex items-center gap-2">
            {snapshot.conflictPreview?.truncatedFiles ? (
              <span
                data-testid="file-overflow-badge"
                className="rounded bg-amber-100 px-2 py-0.5 text-amber-900"
              >
                File list truncated
              </span>
            ) : null}
            {filteredHunks.length > MAX_COCKPIT_VISIBLE_FILES ||
            snapshot.conflictPreview?.truncatedHunks ? (
              <span
                data-testid="hunk-overflow-badge"
                className="rounded bg-amber-100 px-2 py-0.5 text-amber-900"
              >
                {filteredHunks.length > MAX_COCKPIT_VISIBLE_FILES
                  ? `+${filteredHunks.length - MAX_COCKPIT_VISIBLE_FILES} more hunks`
                  : "Additional hunks truncated"}
              </span>
            ) : null}
          </div>
        </div>
        <div data-testid="cockpit-hunk-list" className="flex flex-col gap-2">
          {filteredHunks.slice(0, MAX_COCKPIT_VISIBLE_FILES).map((hunk) => (
            <article
              key={hunk.hunkId}
              data-testid="cockpit-hunk-card"
              className="rounded border p-2"
            >
              <div className="mb-1 flex items-center justify-between text-xs font-mono">
                <span>{hunk.filePath}</span>
                <span>{hunk.header}</span>
              </div>
              <pre className="overflow-x-auto text-xs">{hunk.snippet}</pre>
            </article>
          ))}
        </div>
      </section>

      <section aria-label="Queued follow-ups" className="rounded border p-3">
        <h3 className="mb-2 text-xs font-semibold">
          Follow-Up Queue ({visibleFollowUps.length} / {MAX_FOLLOW_UPS_PER_WORKTREE})
        </h3>
        <ul data-testid="followup-queue-list" className="divide-y text-xs">
          {visibleFollowUps.map((item) => (
            <li key={item.followUpId} className="flex items-center justify-between py-1">
              <span>{item.rawTask}</span>
              <span className="rounded bg-slate-100 px-1.5 py-0.5">
                {item.taint === 1 ? "tainted" : "clean"} · {item.status}
              </span>
            </li>
          ))}
        </ul>
      </section>

      <form
        aria-label="Human-only active session steer"
        className="flex items-center gap-2 rounded border p-3"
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
          className="flex-1 rounded border px-2 py-1 text-xs"
        />
        <button
          type="submit"
          disabled={!canSteer || steerInput.trim().length === 0}
          className="rounded border px-3 py-1 text-xs font-medium"
        >
          Steer Active Session
        </button>
      </form>
    </div>
  );
}
