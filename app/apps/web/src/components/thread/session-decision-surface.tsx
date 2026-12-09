import type { AssistantGenuiBlock } from "@codeden/contracts";
import { useMutation } from "@tanstack/react-query";
import { useMemo, useRef, useState } from "react";
import { CoreChoiceSurface } from "@/components/ui/core-choice-surface";
import { GenUiSurface, normalizeServerGenUiBlock } from "@/components/ui/genui";
import { stripA2UiFencesByIndex } from "@/lib/a2ui-fences";
import { useClient } from "@/lib/api";
import { useProjectArchived, useSession } from "@/lib/queries";

export function stripRenderedA2UiFences(
  text: string,
  blocks: readonly AssistantGenuiBlock[] | undefined,
): string {
  if (!blocks || blocks.length === 0) return text;
  return stripA2UiFencesByIndex(text, new Set(blocks.map((block) => block.fenceIndex)))
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

function isChoiceList(entry: AssistantGenuiBlock): boolean {
  const kind = entry.block.kind;
  return typeof kind === "string" && kind.toLowerCase() === "choice_list";
}

export function SessionDecisionSurfaces({
  sessionId,
  blocks,
  current,
}: {
  sessionId: string;
  blocks: readonly AssistantGenuiBlock[];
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
  const selectable = current && !session?.archivedAt && !projectArchived;
  const surfaces = useMemo(
    () =>
      blocks.map((entry) =>
        isChoiceList(entry)
          ? null
          : normalizeServerGenUiBlock({ ...entry.block, blockId: entry.blockId }),
      ),
    [blocks],
  );
  return (
    <div
      data-testid="session-inline-decision"
      className="my-2 flex min-w-0 max-w-full flex-col gap-2.5"
    >
      {blocks.map((entry, index) => {
        const generic = surfaces[index];
        if (generic) {
          return (
            <GenUiSurface
              key={entry.blockId}
              agentName="에이전트"
              block={generic}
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
