import { type AssistantGenuiBlock, isActiveSession } from "@codeden/contracts";
import { useMutation } from "@tanstack/react-query";
import { useRef, useState } from "react";
import { CoreChoiceSurface, hasChoiceOptions } from "@/components/ui/core-choice-surface";
import {
  type GenUiBlock,
  GenUiSurface,
  isRenderableGenUiBlock,
  normalizeServerGenUiBlock,
} from "@/components/ui/genui";
import { stripA2UiFencesByIndex } from "@/lib/a2ui-fences";
import { useClient } from "@/lib/api";
import { useProjectArchived, useSession } from "@/lib/queries";

export interface RenderedDecisionEntry {
  readonly entry: AssistantGenuiBlock;
  readonly generic: GenUiBlock | null;
}

function isChoiceList(entry: AssistantGenuiBlock): boolean {
  const kind = entry.block.kind;
  return typeof kind === "string" && kind.trim().toLowerCase() === "choice_list";
}

export function renderableDecisionEntries(
  blocks: readonly AssistantGenuiBlock[] | undefined,
): RenderedDecisionEntry[] {
  const rendered: RenderedDecisionEntry[] = [];
  for (const entry of blocks ?? []) {
    if (isChoiceList(entry)) {
      if (hasChoiceOptions(entry.block)) rendered.push({ entry, generic: null });
      continue;
    }
    const generic = normalizeServerGenUiBlock({
      ...entry.block,
      ...(entry.a2ui !== undefined && entry.block.a2ui === undefined ? { a2ui: entry.a2ui } : {}),
      blockId: entry.blockId,
    });
    if (isRenderableGenUiBlock(generic)) rendered.push({ entry, generic });
  }
  return rendered;
}

export function stripRenderedA2UiFences(
  text: string,
  rendered: readonly RenderedDecisionEntry[],
): string {
  return stripA2UiFencesByIndex(text, new Set(rendered.map(({ entry }) => entry.fenceIndex)));
}

export function SessionDecisionSurfaces({
  sessionId,
  rendered,
  current,
}: {
  sessionId: string;
  rendered: readonly RenderedDecisionEntry[];
  current: boolean;
}) {
  const client = useClient();
  const session = useSession(sessionId);
  const projectArchived = useProjectArchived(session?.projectId);
  const [submitted, setSubmitted] = useState<ReadonlySet<string>>(new Set());
  const [failedBlock, setFailedBlock] = useState<string | null>(null);
  const inFlight = useRef(false);
  const reply = useMutation({
    mutationFn: ({ text }: { blockId: string; text: string }) =>
      client.sendMessage(sessionId, { text }, "send"),
    onMutate: () => setFailedBlock(null),
    onSuccess: (_data, { blockId }) => setSubmitted((prev) => new Set(prev).add(blockId)),
    onError: (_error, { blockId }) => setFailedBlock(blockId),
    onSettled: () => {
      inFlight.current = false;
    },
  });
  const selectable =
    current && !session?.archivedAt && !projectArchived && !(session && isActiveSession(session));
  return (
    <div
      data-testid="session-inline-decision"
      className="my-2 flex min-w-0 max-w-full flex-col gap-2.5"
    >
      {rendered.map(({ entry, generic }) => {
        if (generic) {
          return (
            <GenUiSurface
              key={entry.blockId}
              agentName="에이전트"
              block={generic}
              readOnly={!selectable}
              className="min-w-0 max-w-full"
            />
          );
        }
        return (
          <CoreChoiceSurface
            key={entry.blockId}
            block={entry.block}
            surface={entry.a2ui}
            selectable={selectable}
            pending={reply.isPending}
            submitted={submitted.has(entry.blockId)}
            error={failedBlock === entry.blockId}
            onConfirm={(text) => {
              if (inFlight.current || submitted.has(entry.blockId)) return;
              inFlight.current = true;
              reply.mutate({ blockId: entry.blockId, text });
            }}
          />
        );
      })}
    </div>
  );
}
