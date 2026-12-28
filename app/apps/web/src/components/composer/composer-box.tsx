import type { Session, UserInputInit } from "@codeden/contracts";
import {
  type ClipboardEvent,
  type ComponentProps,
  type DragEvent,
  type KeyboardEvent,
  type ReactNode,
  type Ref,
  type RefObject,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { toast } from "sonner";
import { hasOpenModalDialog, isSafelyFocusable } from "@/lib/focus-safety";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { matchesCombo } from "@/lib/shortcuts";
import { useComposerBounds } from "@/lib/toast-placement";
import { cn } from "@/lib/utils";
import { useResponsiveSnapshot, useWindowWidth } from "@/lib/viewport";
import type { SpeechToText } from "@/lib/voice/engines";
import { type ComposerAttachment, type Draft, getDraft, useComposerStore } from "@/stores/composer";
import {
  getComposerDraftAuthEpoch,
  useComposerDraftAuthEpoch,
} from "@/stores/composer-draft-storage";
import {
  consumeReloadFocus,
  forgetComposerFocus,
  reloadFocusPending,
  rememberComposerFocus,
} from "@/stores/composer-reload-focus";
import { draftsLocked, useConnectionStore } from "@/stores/connection";
import {
  AttachmentStrip,
  filesToAttachments,
  MAX_ATTACHMENT_MB,
  toInputAttachments,
} from "./attachments";
import {
  ComposerFrame,
  ComposerToolbar,
  ComposerToolsMenu,
  type ComposerToolsOverflow,
} from "./composer-frame";
import { ComposerContextToolsButton } from "./context-window";
import { DictationToolbar } from "./dictation-strip";
import { type Dictation, useDictation } from "./use-dictation";
import { VoiceButton } from "./voice-button";

export const composerPlaceholderKeys: Record<Session["role"], MessageKey> = {
  orchestrator: "composer.placeholder.orchestrator",
  pm: "composer.placeholder.pm",
  agent: "composer.placeholder.agent",
  worker: "composer.placeholder.agent",
};

/** A draft can be sent with text, attachments or both. */
export const canSendDraft = (draft: Draft) =>
  draft.text.trim().length > 0 || draft.attachments.length > 0;

/** What sending the draft sends. */
export const draftInput = (draft: Draft): UserInputInit => ({
  text: draft.text.trim(),
  attachments: toInputAttachments(draft.attachments),
});

/** Enter sends; Shift+Enter and IME composition keep typing. */
export const isSendKey = (e: KeyboardEvent<HTMLTextAreaElement>) =>
  e.key === "Enter" &&
  !e.shiftKey &&
  ((!e.ctrlKey && !e.metaKey && !e.altKey) || matchesCombo(e.nativeEvent, "mod+enter")) &&
  !e.nativeEvent.isComposing &&
  e.keyCode !== 229 &&
  e.nativeEvent.keyCode !== 229;

const isCoarsePointer = () =>
  typeof window !== "undefined" && (window.matchMedia?.("(pointer: coarse)").matches ?? false);

export interface ControlledComposerBoxProps {
  field: ReactNode;
  tools: ReactNode;
  children: ReactNode;
  label: string;
  legend?: string;
  frameRef?: Ref<HTMLFieldSetElement>;
  frameTestId?: string;
  disabled?: boolean;
  dragging?: boolean;
  dragHandlers?: Pick<ComponentProps<"fieldset">, "onDragOver" | "onDragLeave" | "onDrop">;
  attachments?: readonly ComposerAttachment[];
  onRemoveAttachment?: (id: string) => void;
  menu?: ReactNode;
  pinnedBanner?: ReactNode;
  notice?: ReactNode;
  suggestionRow?: ReactNode;
  recording?: boolean;
  voiceToolbar?: ReactNode;
  voiceButton?: ReactNode;
  expanded?: boolean;
  options?: ReactNode;
  actions?: ReactNode;
  footer?: ReactNode;
}

function ComposerBoxLayout({
  field,
  tools,
  children,
  label,
  legend,
  frameRef,
  frameTestId,
  disabled,
  dragging = false,
  dragHandlers,
  attachments = [],
  onRemoveAttachment,
  menu,
  pinnedBanner,
  notice,
  suggestionRow,
  recording = false,
  voiceToolbar,
  voiceButton,
  expanded,
  options,
  actions,
  footer,
}: ControlledComposerBoxProps) {
  return (
    <div className="message-dock voice-composer">
      <div className="relative">
        {!recording && menu}
        {pinnedBanner ? (
          <div data-testid="composer-pinned-banner" className="composer-banner">
            {pinnedBanner}
          </div>
        ) : null}
        <ComposerFrame
          ref={frameRef}
          disabled={disabled}
          aria-label={label}
          data-testid={frameTestId}
          data-dragging={dragging ? "true" : undefined}
          {...dragHandlers}
          className={cn(pinnedBanner && "rounded-t-none")}
        >
          {legend ? <legend className="sr-only">{legend}</legend> : null}
          <AttachmentStrip items={attachments} onRemove={(id) => onRemoveAttachment?.(id)} />
          {notice}
          {!recording && suggestionRow}
          {field}
          {voiceToolbar}
          <ComposerToolbar
            style={recording ? { display: "none" } : undefined}
            className="message-responsive"
            data-expanded={expanded}
          >
            {tools}
            {options}
            <div className="message-send">
              {actions && <div className="message-actions">{actions}</div>}
              {voiceButton}
              {children}
            </div>
          </ComposerToolbar>
        </ComposerFrame>
        {footer && <div className="message-footer">{footer}</div>}
      </div>
    </div>
  );
}

export function ComposerVoiceButton({
  dictation,
  disabled,
}: {
  dictation: Dictation;
  disabled?: boolean;
}) {
  return (
    <div
      className="message-voice"
      data-active={dictation.phase === "listening" || dictation.phase === "finishing"}
    >
      <VoiceButton dictation={dictation} disabled={disabled} />
    </div>
  );
}

export interface DraftComposerBoxProps {
  draftKey: string;
  placeholder: string;
  onKeyDown: (e: KeyboardEvent<HTMLTextAreaElement>) => void;
  onCaret?: (caret: number) => void;
  onOpenSuggestions?: () => void;
  onPrefetchSuggestions?: () => void;
  textareaRef?: RefObject<HTMLTextAreaElement | null>;
  focusOnMount?: boolean;
  newConversation?: boolean;
  combobox?: { listId: string; open: boolean; activeId?: string };
  menu?: ReactNode;
  pinnedBanner?: ReactNode;
  suggestionRow?: ReactNode;
  hasOverflow?: boolean;
  contextSession?: Session;
  toolItems?: ReactNode;
  options?: ReactNode;
  actions?: ReactNode;
  footer?: ReactNode;
  children: ReactNode;
  dictationEngine?: SpeechToText;
  voiceSend?: () => void;
  voiceBusy?: boolean;
  voiceStop?: () => void;
  voiceStopping?: boolean;
}

export type ComposerBoxProps = DraftComposerBoxProps | ControlledComposerBoxProps;

export function ComposerBox(props: ComposerBoxProps) {
  return "field" in props ? <ComposerBoxLayout {...props} /> : <DraftComposerBox {...props} />;
}

function DraftComposerBox({
  draftKey,
  placeholder,
  onKeyDown,
  onCaret,
  onOpenSuggestions,
  onPrefetchSuggestions,
  textareaRef,
  focusOnMount,
  newConversation = false,
  combobox,
  menu,
  pinnedBanner,
  suggestionRow,
  hasOverflow = false,
  contextSession,
  toolItems,
  options,
  actions,
  footer,
  children,
  dictationEngine,
  voiceSend,
  voiceBusy,
  voiceStop,
  voiceStopping,
}: DraftComposerBoxProps) {
  const { lang, t } = useI18n();
  const draft = useComposerStore((s) => getDraft(s, draftKey));
  const focusToken = useComposerStore((s) => s.focusToken);
  const pendingFocus = useComposerStore((s) =>
    s.pendingFocus?.draftKey === draftKey ? s.pendingFocus : null,
  );
  const storageWarning = useComposerStore((s) => s.storageWarning);
  const locked = useConnectionStore(draftsLocked);
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const epoch = useComposerDraftAuthEpoch();
  const { setText, addAttachments, removeAttachment, clearPendingFocus } =
    useComposerStore.getState();
  const dictationLanguage = useSnapshotData((s) => s.settings.voice.dictation.language, null);
  const dictation = useDictation({
    baseText: draft.text,
    draftKey,
    epoch,
    enabled: !locked,
    onText: (text, previous) => {
      if (
        getComposerDraftAuthEpoch() !== epoch ||
        draftsLocked(useConnectionStore.getState()) ||
        getDraft(useComposerStore.getState(), draftKey).text !== previous
      )
        return false;
      setText(draftKey, text);
      return true;
    },
    language: dictationLanguage,
    engine: dictationEngine,
  });
  const activeVoice = dictation.phase !== "idle";
  const requested = useRef<{
    draftKey: string;
    epoch: number;
    text: string;
    attachments: Draft["attachments"];
  } | null>(null);
  useLayoutEffect(() => {
    const request = requested.current;
    if (!request || activeVoice) return;
    requested.current = null;
    if (
      voiceBusy ||
      locked ||
      request.epoch !== epoch ||
      request.draftKey !== draftKey ||
      request.attachments !== draft.attachments ||
      request.text !== draft.text ||
      getComposerDraftAuthEpoch() !== epoch ||
      getDraft(useComposerStore.getState(), draftKey) !== draft
    )
      return;
    voiceSend?.();
  }, [activeVoice, draft, draftKey, epoch, locked, voiceBusy, voiceSend]);
  const ownRef = useRef<HTMLTextAreaElement>(null);
  const ref = textareaRef ?? ownRef;
  const initialFocusDoneRef = useRef(false);
  const autoFocusingRef = useRef(false);
  const composingRef = useRef(false);
  const bindTextareaRef = useCallback(
    (node: HTMLTextAreaElement | null) => {
      ref.current = node;
      if (!node || locked || initialFocusDoneRef.current) return;
      const blockTouchAutoFocus = newConversation && isCoarsePointer();
      const reloadFocus = reloadFocusPending(draftKey);
      const canRestoreReloadFocus = !blockTouchAutoFocus && reloadFocus;
      if (reloadFocus && !canRestoreReloadFocus) {
        consumeReloadFocus();
      }
      const canFocusOnMount = Boolean(focusOnMount) && !blockTouchAutoFocus;
      if (!canFocusOnMount && !canRestoreReloadFocus) {
        initialFocusDoneRef.current = true;
        return;
      }
      if (!isSafelyFocusable(node)) {
        return;
      }
      if (composingRef.current) return;
      if (canRestoreReloadFocus) consumeReloadFocus();
      const active = document.activeElement;
      if (active && active !== document.body && active !== document.documentElement) {
        initialFocusDoneRef.current = true;
        return;
      }
      if (hasOpenModalDialog()) {
        initialFocusDoneRef.current = true;
        return;
      }
      initialFocusDoneRef.current = true;
      autoFocusingRef.current = true;
      try {
        node.focus({ preventScroll: true });
      } finally {
        autoFocusingRef.current = false;
      }
    },
    [draftKey, focusOnMount, locked, newConversation, ref],
  );
  const fileInput = useRef<HTMLInputElement>(null);
  const box = useRef<HTMLFieldSetElement>(null);
  const responsive = useResponsiveSnapshot();
  const windowWidth = useWindowWidth();
  const phoneLandscape = responsive.isShortHeight && windowWidth < 1024;
  const [expandedDraft, setExpandedDraft] = useState<string | null>(null);
  const [narrow, setNarrow] = useState(false);
  const compactTools = narrow || phoneLandscape;
  const more = hasOverflow && compactTools && expandedDraft === draftKey;
  const bindBoxRef = useCallback((node: HTMLFieldSetElement | null) => {
    box.current = node;
    if (!node || typeof ResizeObserver === "undefined") return;
    const dock = node.closest<HTMLElement>(".message-dock") ?? node;
    const measureContentWidth = (el: HTMLElement) => {
      const rectWidth = el.getBoundingClientRect().width;
      if (rectWidth <= 0) return 0;
      const style = window.getComputedStyle(el);
      const horizontal =
        (Number.parseFloat(style.paddingLeft) || 0) +
        (Number.parseFloat(style.paddingRight) || 0) +
        (Number.parseFloat(style.borderLeftWidth) || 0) +
        (Number.parseFloat(style.borderRightWidth) || 0);
      return Math.max(0, rectWidth - horizontal);
    };
    const update = (width: number) => {
      const next = width > 0 && width <= 556;
      setNarrow(next);
      if (!next && !node.closest('[data-e810-shell="true"][data-phone-landscape="true"]')) {
        setExpandedDraft(null);
      }
    };
    const observer = new ResizeObserver((entries) => {
      const width = entries[0]?.contentRect.width ?? measureContentWidth(dock);
      update(width);
    });
    observer.observe(dock);
    update(measureContentWidth(dock));
    return () => {
      observer.disconnect();
      if (box.current === node) box.current = null;
    };
  }, []);
  const [dragging, setDragging] = useState(false);
  // Toasts are lifted clear of the box (its Send, Stop and pickers) wherever they would cover it.
  useComposerBounds(box);

  const lastFocusToken = useRef(focusToken);
  useEffect(() => {
    const changed = lastFocusToken.current !== focusToken;
    lastFocusToken.current = focusToken;
    let shouldFocus = focusToken > 0 && changed;
    if (pendingFocus) {
      const valid =
        !locked &&
        pendingFocus.epoch === epoch &&
        pendingFocus.epoch === getComposerDraftAuthEpoch();
      clearPendingFocus(pendingFocus.token);
      if (valid) shouldFocus = true;
    }
    if (!shouldFocus) return;
    const field = ref.current;
    if (!isSafelyFocusable(field) || hasOpenModalDialog(field)) return;
    field.focus();
    const end = field.value.length;
    field.setSelectionRange(end, end);
  }, [clearPendingFocus, epoch, focusToken, locked, pendingFocus, ref]);

  const attach = async (files: File[]) => {
    const connection = useConnectionStore.getState();
    if (files.length === 0 || draftsLocked(connection)) return;
    const { draftScope } = connection;
    const current = getDraft(useComposerStore.getState(), draftKey).attachments;
    const { attachments, tooLarge, issues } = await filesToAttachments(files, current);
    if (epoch !== getComposerDraftAuthEpoch()) return;
    if (attachments.length > 0) addAttachments(draftKey, attachments, draftScope);
    if (tooLarge.length > 0) {
      toast.error(t("composer.tooLargeTitle", { maxMb: MAX_ATTACHMENT_MB }), {
        description: tooLarge.join(", "),
      });
    }
    for (const issue of issues) {
      if (issue.code !== "too_large") toast.error(issue.message);
    }
  };
  const onPaste = (e: ClipboardEvent) => {
    const files = Array.from(e.clipboardData.files);
    if (files.length === 0) return;
    e.preventDefault();
    void attach(files);
  };
  const onDrop = (e: DragEvent) => {
    e.preventDefault();
    setDragging(false);
    void attach(Array.from(e.dataTransfer.files));
  };

  const overflow: ComposerToolsOverflow | undefined =
    hasOverflow && compactTools
      ? {
          expanded: more,
          onExpandedChange: (checked) => setExpandedDraft(checked ? draftKey : null),
        }
      : undefined;
  return (
    <ComposerBoxLayout
      frameRef={bindBoxRef}
      disabled={locked}
      label={t("composer.boxAria")}
      dragging={dragging}
      dragHandlers={{
        onDragOver: (e) => {
          e.preventDefault();
          setDragging(true);
        },
        onDragLeave: () => setDragging(false),
        onDrop,
      }}
      attachments={draft.attachments}
      onRemoveAttachment={(id) => removeAttachment(draftKey, id)}
      menu={menu}
      pinnedBanner={pinnedBanner}
      suggestionRow={suggestionRow}
      recording={activeVoice}
      expanded={more}
      options={options}
      actions={actions}
      footer={footer}
      notice={
        storageWarning && (draft.text || draft.attachments.length > 0) ? (
          <div
            role="status"
            data-testid="composer-draft-storage-warning"
            data-warning-kind={storageWarning}
            className="mb-[var(--s2u)] rounded-[var(--r-md)] bg-status-waiting/10 px-3 py-1.5 text-2xs text-status-waiting"
          >
            {storageWarning === "cap_exceeded"
              ? lang === "ko"
                ? "저장 한도를 넘은 첨부 파일은 새로고침하면 사라집니다. 새로고침 전에 전송해 주세요."
                : "Attachments over the storage limit won't survive a reload. Send before reloading."
              : lang === "ko"
                ? "임시 저장 공간을 사용할 수 없어 최근 변경사항은 새로고침하면 사라집니다."
                : "Temporary storage is unavailable. Your latest changes won't survive a reload."}
          </div>
        ) : null
      }
      field={
        <textarea
          ref={bindTextareaRef}
          value={draft.text}
          rows={1}
          onPointerDown={() => {
            if (!locked && !viewOnly) onPrefetchSuggestions?.();
          }}
          onClick={() => {
            if (!locked && !viewOnly) onPrefetchSuggestions?.();
          }}
          onFocus={() => {
            if (newConversation && isCoarsePointer()) {
              forgetComposerFocus(draftKey);
            } else {
              rememberComposerFocus(draftKey);
            }
            if (!autoFocusingRef.current && !locked && !viewOnly) {
              onPrefetchSuggestions?.();
            }
          }}
          onBlur={() => forgetComposerFocus(draftKey)}
          onCompositionStart={() => {
            composingRef.current = true;
          }}
          onCompositionEnd={() => {
            composingRef.current = false;
          }}
          onChange={(e) => {
            onOpenSuggestions?.();
            setText(draftKey, e.target.value);
            onCaret?.(e.target.selectionStart);
          }}
          onSelect={(e) => onCaret?.(e.currentTarget.selectionStart)}
          readOnly={activeVoice}
          onKeyDown={
            activeVoice
              ? (e) => {
                  if (e.key === "Enter") e.preventDefault();
                }
              : onKeyDown
          }
          onPaste={onPaste}
          placeholder={placeholder}
          aria-label={t("composer.messageAria")}
          {...(combobox
            ? {
                role: "combobox" as const,
                "aria-autocomplete": "list" as const,
                "aria-expanded": !activeVoice && combobox.open,
                "aria-controls": !activeVoice && combobox.open ? combobox.listId : undefined,
                "aria-activedescendant":
                  !activeVoice && combobox.open ? combobox.activeId : undefined,
              }
            : {})}
          className="message-body keep"
        />
      }
      voiceToolbar={
        <DictationToolbar
          dictation={dictation}
          busy={voiceBusy}
          stopWork={voiceStop}
          stopping={voiceStopping}
          send={
            voiceSend && !voiceBusy
              ? () =>
                  dictation.stop((text) => {
                    requested.current = { draftKey, epoch, text, attachments: draft.attachments };
                  })
              : undefined
          }
        />
      }
      voiceButton={<ComposerVoiceButton dictation={dictation} />}
      tools={
        <>
          <input
            ref={fileInput}
            type="file"
            multiple
            hidden
            onChange={(e) => {
              const picked = Array.from(e.target.files ?? []);
              e.currentTarget.value = "";
              void attach(picked);
            }}
          />
          {contextSession ? (
            <ComposerContextToolsButton
              source={{ session: contextSession }}
              recording={activeVoice}
              onAttach={() => fileInput.current?.click()}
              items={toolItems}
              overflow={overflow}
            />
          ) : (
            <ComposerToolsMenu
              onAttach={() => fileInput.current?.click()}
              items={toolItems}
              overflow={activeVoice ? undefined : overflow}
            />
          )}
        </>
      }
    >
      {children}
    </ComposerBoxLayout>
  );
}
