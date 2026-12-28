import { type AssistantGenuiBlock, isActiveSession } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useRef, useState } from "react";
import { reportAccountUnavailable } from "@/components/composer/account-unavailable";
import { CoreChoiceSurface, hasChoiceOptions } from "@/components/ui/core-choice-surface";
import {
  type GenUiBlock,
  type GenUiFormBlock,
  GenUiSurface,
  isRenderableGenUiBlock,
  normalizeServerGenUiBlock,
  resolveFieldKey,
} from "@/components/ui/genui";
import { stripA2UiFencesByIndex } from "@/lib/a2ui-fences";
import { useClient } from "@/lib/api";
import {
  createClientMessageId,
  shouldPreserveClientMessageIdOnError,
} from "@/lib/client-message-id";
import { useProjectArchived, useSession } from "@/lib/queries";
import { useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useUiStore } from "@/stores/ui";

export interface RenderedDecisionEntry {
  readonly entry: AssistantGenuiBlock;
  readonly generic: GenUiBlock | null;
}

function isChoiceList(entry: AssistantGenuiBlock): boolean {
  const kind = entry.block.kind;
  return typeof kind === "string" && kind.trim().toLowerCase() === "choice_list";
}

function formatSessionFormReply(
  block: GenUiFormBlock,
  values: Readonly<Record<string, string>>,
): string | null {
  const lines: string[] = [];
  for (const [index, field] of block.fields.entries()) {
    const key = resolveFieldKey(field, index);
    const label = field.label.trim() || key;
    if (field.control === "checkbox") {
      lines.push(`${label}: ${values[key] === "true" ? "예" : "아니요"}`);
      continue;
    }
    const raw = (values[key] ?? field.value ?? field.defaultValue ?? "").trim();
    if (raw.length > 0) {
      lines.push(`${label}: ${raw}`);
    }
  }
  if (lines.length === 0) return null;
  const trimmedTitle = (block.title ?? "").trim();
  return trimmedTitle ? `${trimmedTitle}\n${lines.join("\n")}` : lines.join("\n");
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
  hiddenBlockIds,
}: {
  sessionId: string;
  rendered: readonly RenderedDecisionEntry[];
  current: boolean;
  hiddenBlockIds?: ReadonlySet<string>;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const session = useSession(sessionId);
  const projectArchived = useProjectArchived(session?.projectId);
  const disconnected = useConnectionStore((s) => s.disconnected);
  const unauthorized = useConnectionStore((s) => s.auth === "unauthorized");
  const [submitted, setSubmitted] = useState<ReadonlySet<string>>(new Set());
  const [failedBlock, setFailedBlock] = useState<string | null>(null);
  const inFlight = useRef(false);
  const failedIdsRef = useRef<
    Map<string, { sessionId: string; text: string; clientMessageId: string }>
  >(new Map());
  const reply = useMutation({
    mutationFn: ({
      text,
      clientMessageId,
    }: {
      blockId: string;
      text: string;
      clientMessageId: string;
    }) => client.sendMessage(sessionId, { text }, "send", { clientMessageId }),
    onMutate: () => setFailedBlock(null),
    onSuccess: (_data, { blockId }) => {
      failedIdsRef.current.delete(blockId);
      useUiStore.getState().setAccountBlocked(sessionId, undefined);
      setSubmitted((prev) => new Set(prev).add(blockId));
    },
    onError: (error, { blockId, text, clientMessageId }) => {
      if (shouldPreserveClientMessageIdOnError(error)) {
        failedIdsRef.current.set(blockId, { sessionId, text, clientMessageId });
      } else {
        failedIdsRef.current.delete(blockId);
      }
      if (reportAccountUnavailable(queryClient, sessionId, session?.accountId ?? null, error))
        return;
      setFailedBlock(blockId);
    },
    onSettled: () => {
      inFlight.current = false;
    },
  });
  const selectable =
    current &&
    !unauthorized &&
    !disconnected &&
    !session?.archivedAt &&
    !projectArchived &&
    !(session && isActiveSession(session));

  const writeOwn = () =>
    useComposerStore.getState().requestPendingFocus(sessionId, "choice_write_own");

  const submitReply = (blockId: string, text: string) => {
    const trimmed = text.trim();
    if (!selectable || !trimmed || inFlight.current || submitted.has(blockId)) return;
    const previous = failedIdsRef.current.get(blockId);
    const clientMessageId =
      previous && previous.sessionId === sessionId && previous.text === trimmed
        ? previous.clientMessageId
        : createClientMessageId();
    failedIdsRef.current.delete(blockId);
    inFlight.current = true;
    reply.mutate({ blockId, text: trimmed, clientMessageId });
  };

  const visibleRendered = hiddenBlockIds
    ? rendered.filter(({ entry }) => !hiddenBlockIds.has(entry.blockId))
    : rendered;
  if (visibleRendered.length === 0) return null;

  return (
    <div
      data-testid="session-inline-decision"
      className="my-2 flex min-w-0 max-w-full flex-col gap-2.5"
    >
      {visibleRendered.map(({ entry, generic }, position) => {
        const blockKey = `${entry.blockId}:${entry.fenceIndex}:${position}`;
        if (generic) {
          const isToggleOnly = generic.kind === "toggle_group";
          const isInteractiveSubmitKind =
            generic.kind === "choice_list" ||
            generic.kind === "form" ||
            generic.kind === "composable_card";
          const surfaceReadOnly = isToggleOnly || !selectable;
          const blockSubmitted = submitted.has(entry.blockId);
          const blockFailed = failedBlock === entry.blockId;
          return (
            <GenUiSurface
              key={blockKey}
              agentName="에이전트"
              block={generic}
              readOnly={surfaceReadOnly}
              confirmChoice={generic.kind === "choice_list"}
              pending={isInteractiveSubmitKind && reply.isPending}
              submitted={isInteractiveSubmitKind && blockSubmitted}
              submitError={isInteractiveSubmitKind && blockFailed}
              submitNote={generic.kind === "form" ? "보내면 대화 메시지로 전송됩니다" : undefined}
              onConfirmChoice={
                generic.kind === "choice_list"
                  ? ({ label }) => submitReply(entry.blockId, label)
                  : undefined
              }
              onWriteOwn={generic.kind === "choice_list" ? writeOwn : undefined}
              onCardReply={({ text }) => submitReply(entry.blockId, text)}
              onSubmitReview={
                generic.kind === "form" && "fields" in generic
                  ? ({ values }) => {
                      const replyText = formatSessionFormReply(generic, values);
                      if (replyText) submitReply(entry.blockId, replyText);
                    }
                  : undefined
              }
              data-block-id={entry.blockId}
              data-fence-index={entry.fenceIndex}
              className="min-w-0 max-w-full"
            />
          );
        }
        return (
          <CoreChoiceSurface
            key={blockKey}
            block={entry.block}
            surface={entry.a2ui}
            selectable={selectable}
            pending={reply.isPending}
            submitted={submitted.has(entry.blockId)}
            error={failedBlock === entry.blockId}
            onConfirm={(text) => submitReply(entry.blockId, text)}
            onWriteOwn={writeOwn}
          />
        );
      })}
    </div>
  );
}
