import type { A2UiActionPayload, AssistantGenuiBlock } from "@codeden/contracts";
import { useMutation } from "@tanstack/react-query";
import { useMemo } from "react";
import {
  type GenUiBlock,
  type GenUiChoiceListBlock,
  GenUiSurface,
  normalizeServerGenUiBlock,
} from "@/components/ui/genui";
import { useClient } from "@/lib/api";

const INLINE_FENCE = /```(?:a2ui|genui)(?![\w-])[^\n]*\n[\s\S]*?```/gi;
const CHOICE_SUBMIT = "choice.submit";

export function stripRenderedA2UiFences(
  text: string,
  blocks: readonly AssistantGenuiBlock[] | undefined,
): string {
  if (!blocks || blocks.length === 0) return text;
  const rendered = new Set(blocks.map((block) => block.fenceIndex));
  let index = 0;
  return text
    .replace(INLINE_FENCE, (fence) => (rendered.has(index++) ? "" : fence))
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

function toGenUiBlock(entry: AssistantGenuiBlock): GenUiBlock {
  const content = entry.block.content;
  if (entry.a2ui) {
    return normalizeServerGenUiBlock({ ...entry.a2ui, blockId: entry.blockId, content });
  }
  return normalizeServerGenUiBlock({
    ...entry.block,
    blockId: entry.blockId,
    ...(content && typeof content === "object" ? content : {}),
  });
}

function selectedReplyText(block: GenUiBlock, selected: unknown): string | null {
  if (typeof selected !== "string" || selected.length === 0) return null;
  const choice = block as GenUiChoiceListBlock;
  const item = (choice.items ?? choice.options ?? []).find(
    (candidate) => candidate.id === selected,
  );
  return item?.label ?? item?.title ?? selected;
}

export function SessionDecisionSurfaces({
  sessionId,
  blocks,
}: {
  sessionId: string;
  blocks: readonly AssistantGenuiBlock[];
}) {
  const client = useClient();
  const reply = useMutation({
    mutationFn: (text: string) => client.sendMessage(sessionId, { text }, "send"),
  });
  const surfaces = useMemo(
    () => blocks.map((entry) => ({ entry, block: toGenUiBlock(entry) })),
    [blocks],
  );
  return (
    <div
      data-testid="session-inline-decision"
      className="my-2 flex min-w-0 max-w-full flex-col gap-2.5"
    >
      {surfaces.map(({ entry, block }) => (
        <GenUiSurface
          key={entry.blockId}
          agentName="에이전트"
          block={block}
          className="min-w-0 max-w-full"
          onA2UiAction={({ action }: { readonly action: A2UiActionPayload }) => {
            const name = action.event?.name ?? action.name;
            if (name !== CHOICE_SUBMIT) return;
            const text = selectedReplyText(block, action.event?.context?.selected);
            if (text) reply.mutate(text);
          }}
        />
      ))}
    </div>
  );
}
