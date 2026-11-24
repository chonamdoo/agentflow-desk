import type {
  BotLibraryEntry,
  CompiledPageBundle,
  PackInstallPreview,
  WalkthroughGraph,
  WorktreeCockpitSnapshot,
} from "@codeden/contracts/bots";
import { useState } from "react";
import {
  type BotRoomSummary,
  type BotRosterItem,
  BotWorkspace,
} from "@/components/bots/bot-workspace";
import { BotLibraryPanel } from "@/components/bots/p45-pages/BotLibraryPanel";
import { BotPackInstallerModal } from "@/components/bots/p45-pages/BotPackInstallerModal";
import { BotPagesViewer } from "@/components/bots/p45-pages/BotPagesViewer";
import { WalkthroughSvgGraph } from "@/components/bots/p45-worktrees/WalkthroughSvgGraph";
import { WorktreeCockpitPanel } from "@/components/bots/p45-worktrees/WorktreeCockpitPanel";

export interface BotsPageProps {
  readonly initialBots?: BotRosterItem[];
  readonly initialRooms?: BotRoomSummary[];
  readonly initialLibrary?: readonly BotLibraryEntry[];
  readonly initialPageBundle?: CompiledPageBundle | null;
  readonly initialWorktree?: WorktreeCockpitSnapshot | null;
  readonly initialWalkthrough?: WalkthroughGraph | null;
  readonly initialInstallPreview?: PackInstallPreview | null;
}

export function BotsPage({
  initialBots = [],
  initialRooms = [],
  initialLibrary = [],
  initialPageBundle = null,
  initialWorktree = null,
  initialWalkthrough = null,
  initialInstallPreview = null,
}: BotsPageProps = {}) {
  const [selectedNodeId, setSelectedNodeId] = useState<string | null>(null);
  const [installPreview, setInstallPreview] = useState<PackInstallPreview | null>(
    initialInstallPreview,
  );
  const [activeBundle] = useState<CompiledPageBundle | null>(initialPageBundle);

  return (
    <div className="flex h-full flex-col gap-4 overflow-y-auto p-4">
      <BotWorkspace
        bots={initialBots}
        rooms={initialRooms}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
      />
      {initialLibrary.length > 0 ? <BotLibraryPanel entries={initialLibrary} /> : null}
      {activeBundle ? <BotPagesViewer bundle={activeBundle} /> : null}
      {initialWorktree ? <WorktreeCockpitPanel snapshot={initialWorktree} /> : null}
      {initialWalkthrough ? (
        <WalkthroughSvgGraph
          graph={initialWalkthrough}
          selectedNodeId={selectedNodeId}
          onSelectNode={setSelectedNodeId}
        />
      ) : null}
      {installPreview ? (
        <BotPackInstallerModal
          preview={installPreview}
          onConfirmInstall={() => setInstallPreview(null)}
          onCancel={() => setInstallPreview(null)}
        />
      ) : null}
    </div>
  );
}
