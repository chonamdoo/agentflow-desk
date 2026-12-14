import type { Session, UserInputInit } from "@codeden/contracts";
import { Paperclip } from "lucide-react";
import {
  type ClipboardEvent,
  type DragEvent,
  type KeyboardEvent,
  type ReactNode,
  type RefObject,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { useComposerBounds } from "@/lib/toast-placement";
import { cn } from "@/lib/utils";
import type { SpeechToText } from "@/lib/voice/engines";
import { type Draft, getDraft, useComposerStore } from "@/stores/composer";
import {
  getComposerDraftAuthEpoch,
  useComposerDraftAuthEpoch,
} from "@/stores/composer-draft-storage";
import { draftsLocked, useConnectionStore } from "@/stores/connection";
import {
  AttachmentStrip,
  filesToAttachments,
  MAX_ATTACHMENT_MB,
  toInputAttachments,
} from "./attachments";
import { DictationStrip } from "./dictation-strip";
import { detectTrigger } from "./trigger";
import { useDictation } from "./use-dictation";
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
  !e.nativeEvent.isComposing &&
  e.keyCode !== 229 &&
  e.nativeEvent.keyCode !== 229;

/**
 * The composer's input box (§13), shared by session composers and the composer of a role
 * session that does not exist yet: text, image and file paste, drag-and-drop and the attach
 * button, the attachment strip and dictation (button and shortcuts, in the dictation language
 * from Settings, with what it hears shown live under the text). The draft lives in the
 * composer store under `draftKey`; callers add their own controls and handle keys, including
 * Enter to send.
 */
export function ComposerBox({
  draftKey,
  placeholder,
  onKeyDown,
  onCaret,
  onOpenSuggestions,
  textareaRef,
  focusOnMount,
  combobox,
  shortcuts,
  menu,
  pinnedBanner,
  options,
  actions,
  footer,
  children,
  dictationEngine,
}: {
  draftKey: string;
  placeholder: string;
  onKeyDown: (e: KeyboardEvent<HTMLTextAreaElement>) => void;
  onCaret?: (caret: number) => void;
  onOpenSuggestions?: () => void;
  textareaRef?: RefObject<HTMLTextAreaElement | null>;
  focusOnMount?: boolean;
  combobox?: { listId: string; open: boolean; activeId?: string };
  shortcuts?: "all" | "commands" | "mentions";
  menu?: ReactNode;
  pinnedBanner?: ReactNode;
  options?: ReactNode;
  actions?: ReactNode;
  footer?: ReactNode;
  children: ReactNode;
  dictationEngine?: SpeechToText;
}) {
  const { lang, t } = useI18n();
  const draft = useComposerStore((s) => getDraft(s, draftKey));
  const focusToken = useComposerStore((s) => s.focusToken);
  const storageWarning = useComposerStore((s) => s.storageWarning);
  const locked = useConnectionStore(draftsLocked);
  const epoch = useComposerDraftAuthEpoch();
  const { setText, addAttachments, removeAttachment } = useComposerStore.getState();
  const dictationLanguage = useSnapshotData((s) => s.settings.voice.dictation.language, null);
  const dictation = useDictation({
    baseText: draft.text,
    onText: (t) => {
      if (getComposerDraftAuthEpoch() === epoch) setText(draftKey, t);
    },
    language: dictationLanguage,
    engine: dictationEngine,
  });
  const ownRef = useRef<HTMLTextAreaElement>(null);
  const ref = textareaRef ?? ownRef;
  const initialFocusDoneRef = useRef(false);
  const composingRef = useRef(false);
  const bindTextareaRef = useCallback(
    (node: HTMLTextAreaElement | null) => {
      ref.current = node;
      if (!node || !focusOnMount || locked || initialFocusDoneRef.current) return;
      if (
        node.disabled ||
        node.matches(":disabled") ||
        node.closest('[inert], [aria-hidden="true"]')
      ) {
        return;
      }
      if (composingRef.current) return;
      const active = document.activeElement;
      if (active && active !== document.body && active !== document.documentElement) {
        initialFocusDoneRef.current = true;
        return;
      }
      if (document.querySelector('[role="dialog"], [role="alertdialog"], [aria-modal="true"]')) {
        initialFocusDoneRef.current = true;
        return;
      }
      initialFocusDoneRef.current = true;
      node.focus({ preventScroll: true });
    },
    [focusOnMount, locked, ref],
  );
  const fileInput = useRef<HTMLInputElement>(null);
  const box = useRef<HTMLFieldSetElement>(null);
  const [dragging, setDragging] = useState(false);
  // Toasts are lifted clear of the box (its Send, Stop and pickers) wherever they would cover it.
  useComposerBounds(box);

  useEffect(() => {
    if (focusToken > 0) {
      ref.current?.focus();
      const end = ref.current?.value.length ?? 0;
      ref.current?.setSelectionRange(end, end);
    }
  }, [focusToken, ref]);

  const openSuggestions = (prefix: "@" | "/") => {
    const field = ref.current;
    if (!field) return;
    const start = prefix === "/" ? 0 : field.selectionStart;
    const before = draft.text.slice(0, start);
    const token = start && !/\s$/.test(before) ? " @" : prefix;
    const command = prefix === "/" ? /^\/[\w:.-]*/.exec(draft.text)?.[0] : undefined;
    const separator = prefix === "/" && /^\S/.test(draft.text) ? " " : "";
    const mention = prefix === "@" && detectTrigger(draft.text, start)?.kind === "mention";
    const text =
      command || mention ? draft.text : before + token + separator + draft.text.slice(start);
    const caret = mention ? start : (command?.length ?? start + token.length);
    field.focus();
    setText(draftKey, text);
    requestAnimationFrame(() => {
      if (field.value !== text || !field.isConnected) return;
      field.setSelectionRange(caret, caret);
      onCaret?.(caret);
      onOpenSuggestions?.();
    });
  };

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

  return (
    <div className="message-dock">
      <div className="relative">
        {menu}
        {pinnedBanner ? (
          <div
            data-testid="composer-pinned-banner"
            className="overflow-hidden rounded-t-[var(--r-composer)] border border-[var(--line-2,var(--border))] border-b-[var(--line,var(--border))] bg-[var(--s2,var(--muted))] text-[var(--fg,var(--foreground))]"
          >
            {pinnedBanner}
          </div>
        ) : null}
        <fieldset
          ref={box}
          disabled={locked}
          aria-label={t("composer.boxAria")}
          onDragOver={(e) => {
            e.preventDefault();
            setDragging(true);
          }}
          onDragLeave={() => setDragging(false)}
          onDrop={onDrop}
          className={cn(
            "message-box",
            pinnedBanner && "rounded-t-none border-t-0",
            dragging &&
              "border-dashed border-[color-mix(in_oklch,var(--ember,var(--primary))_60%,transparent)] bg-[color-mix(in_oklch,var(--ember,var(--primary))_4%,var(--s1,var(--card)))]",
          )}
        >
          <AttachmentStrip
            items={draft.attachments}
            onRemove={(id) => removeAttachment(draftKey, id)}
          />
          {storageWarning && (draft.text || draft.attachments.length > 0) && (
            <div
              role="status"
              data-testid="composer-draft-storage-warning"
              data-warning-kind={storageWarning}
              className="mx-3 mt-2 rounded-lg border border-status-waiting/35 bg-status-waiting/10 px-3 py-1.5 text-2xs text-status-waiting"
            >
              {storageWarning === "cap_exceeded"
                ? lang === "ko"
                  ? "저장 한도를 넘은 첨부 파일은 새로고침하면 사라집니다. 새로고침 전에 전송해 주세요."
                  : "Attachments over the storage limit won't survive a reload. Send before reloading."
                : lang === "ko"
                  ? "임시 저장 공간을 사용할 수 없어 최근 변경사항은 새로고침하면 사라집니다."
                  : "Temporary storage is unavailable. Your latest changes won't survive a reload."}
            </div>
          )}
          <textarea
            ref={bindTextareaRef}
            value={draft.text}
            rows={1}
            onCompositionStart={() => {
              composingRef.current = true;
            }}
            onCompositionEnd={() => {
              composingRef.current = false;
            }}
            onChange={(e) => {
              setText(draftKey, e.target.value);
              onCaret?.(e.target.selectionStart);
            }}
            onSelect={(e) => onCaret?.(e.currentTarget.selectionStart)}
            onKeyDown={onKeyDown}
            onPaste={onPaste}
            placeholder={placeholder}
            aria-label={t("composer.messageAria")}
            {...(combobox
              ? {
                  role: "combobox" as const,
                  "aria-autocomplete": "list" as const,
                  "aria-expanded": combobox.open,
                  "aria-controls": combobox.open ? combobox.listId : undefined,
                  "aria-activedescendant": combobox.open ? combobox.activeId : undefined,
                }
              : {})}
            className="message-body keep"
          />
          <DictationStrip dictation={dictation} />
          <div className="message-tools">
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
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant="ghost"
                  size="icon-sm"
                  className="text-muted-foreground"
                  onClick={() => fileInput.current?.click()}
                  aria-label={t("composer.attachAria")}
                >
                  <Paperclip />
                </Button>
              </TooltipTrigger>
              <TooltipContent>{t("composer.attachTooltip")}</TooltipContent>
            </Tooltip>
            {shortcuts && shortcuts !== "commands" && (
              <Button type="button" variant="ghost" size="sm" onClick={() => openSuggestions("@")}>
                @ {t("composer.mention")}
              </Button>
            )}
            {shortcuts && shortcuts !== "mentions" && (
              <Button type="button" variant="ghost" size="sm" onClick={() => openSuggestions("/")}>
                / {t("composer.skillsGroup")}
              </Button>
            )}
            {options}
            <div className="message-send">
              {actions}
              <VoiceButton dictation={dictation} />
              {children}
            </div>
          </div>
          {footer && (
            <div className="message-footer flex flex-wrap items-center gap-1.5 border-t border-[var(--line,var(--border))] bg-[var(--sunk,var(--muted))]/40 px-3 py-1.5 text-3xs text-[var(--fg3,var(--muted-foreground))]">
              {footer}
            </div>
          )}
        </fieldset>
      </div>
    </div>
  );
}
