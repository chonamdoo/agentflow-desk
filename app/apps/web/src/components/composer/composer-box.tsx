import type { Session, UserInputInit } from "@codeden/contracts";
import { Paperclip } from "lucide-react";
import {
  type ClipboardEvent,
  type DragEvent,
  type KeyboardEvent,
  type ReactNode,
  type RefObject,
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
  AttachmentStrip,
  filesToAttachments,
  MAX_ATTACHMENT_MB,
  toInputAttachments,
} from "./attachments";
import { DictationStrip } from "./dictation-strip";
import { useDictation } from "./use-dictation";
import { VoiceButton } from "./voice-button";

export const composerPlaceholderKeys: Record<Session["role"], MessageKey> = {
  orchestrator: "composer.placeholder.orchestrator",
  pm: "composer.placeholder.pm",
  agent: "composer.placeholder.agent",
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
  textareaRef,
  combobox,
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
  textareaRef?: RefObject<HTMLTextAreaElement | null>;
  combobox?: { listId: string; open: boolean; activeId?: string };
  menu?: ReactNode;
  pinnedBanner?: ReactNode;
  options?: ReactNode;
  actions?: ReactNode;
  footer?: ReactNode;
  children: ReactNode;
  dictationEngine?: SpeechToText;
}) {
  const { t } = useI18n();
  const draft = useComposerStore((s) => getDraft(s, draftKey));
  const focusToken = useComposerStore((s) => s.focusToken);
  const { setText, addAttachments, removeAttachment } = useComposerStore.getState();
  const dictationLanguage = useSnapshotData((s) => s.settings.voice.dictation.language, null);
  const dictation = useDictation({
    baseText: draft.text,
    onText: (t) => setText(draftKey, t),
    language: dictationLanguage,
    engine: dictationEngine,
  });
  const ownRef = useRef<HTMLTextAreaElement>(null);
  const ref = textareaRef ?? ownRef;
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

  const attach = async (files: File[]) => {
    if (files.length === 0) return;
    const current = getDraft(useComposerStore.getState(), draftKey).attachments;
    const { attachments, tooLarge, issues } = await filesToAttachments(files, current);
    if (attachments.length > 0) addAttachments(draftKey, attachments);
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
    <div className="mx-auto w-full max-w-[780px] px-[var(--s3u)] pb-[max(var(--s4u),env(safe-area-inset-bottom))] sm:px-[var(--s6u)] sm:pb-[var(--s6u)]">
      <div className="relative">
        {menu}
        {pinnedBanner}
        <fieldset
          ref={box}
          data-testid="composer-box"
          aria-label={t("composer.boxAria")}
          onDragOver={(e) => {
            e.preventDefault();
            setDragging(true);
          }}
          onDragLeave={() => setDragging(false)}
          onDrop={onDrop}
          className={cn(
            "m-0 flex min-w-0 flex-col gap-[var(--s2u)] border border-[var(--line-2,var(--border))] bg-[var(--s1,var(--card))] pt-[var(--s3u)] pb-0 shadow-[var(--lift-2,inset_0_1px_0_oklch(1_0_0/9%),0_4px_12px_-2px_oklch(0_0_0/36%))] transition-[border-color,box-shadow,outline-color] duration-[var(--dur-2)] ease-[var(--e-spring)] focus-within:border-[var(--sealed,var(--ring))] has-[textarea:focus-visible]:outline-solid has-[textarea:focus-visible]:outline-2 has-[textarea:focus-visible]:outline-offset-1 has-[textarea:focus-visible]:outline-[var(--sealed,var(--ring))]",
            pinnedBanner ? "rounded-b-[19px] border-t-0" : "rounded-[19px]",
            !footer && "pb-[var(--s3u)]",
            dragging &&
              "border-dashed border-[color-mix(in_oklch,var(--ember,var(--primary))_60%,transparent)] bg-[color-mix(in_oklch,var(--ember,var(--primary))_4%,var(--s1,var(--card)))]",
          )}
        >
          <textarea
            ref={ref}
            value={draft.text}
            rows={1}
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
            className="keep block max-h-64 min-h-[76px] w-full resize-none border-0 bg-transparent px-[var(--s5u)] py-[2px] text-[16px] leading-[24px] tracking-normal shadow-none outline-none [field-sizing:content] placeholder:text-muted-foreground/70 focus:border-0 focus:outline-none focus-visible:border-0 focus-visible:ring-0 focus-visible:outline-none"
          />
          <AttachmentStrip
            items={draft.attachments}
            onRemove={(id) => removeAttachment(draftKey, id)}
          />
          <DictationStrip dictation={dictation} />
          <div className="flex flex-wrap items-center gap-[var(--s1u)] gap-y-[var(--s1u)] pr-[var(--s3u)] pl-[6px]">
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
                  data-testid="composer-attach-btn"
                  className="size-[44px] border-0 text-muted-foreground focus-visible:ring-0 focus-visible:outline-solid focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--sealed,var(--ring))]"
                  onClick={() => fileInput.current?.click()}
                  aria-label={t("composer.attachAria")}
                >
                  <Paperclip className="size-4" />
                </Button>
              </TooltipTrigger>
              <TooltipContent>{t("composer.attachTooltip")}</TooltipContent>
            </Tooltip>
            {options}
            <div className="ml-auto flex items-center gap-[var(--s2u)]">
              {actions}
              <VoiceButton dictation={dictation} />
              {children}
            </div>
          </div>
          {footer && (
            <div className="flex flex-wrap items-center gap-[var(--s2u)] rounded-b-[18px] border-t border-[var(--line,var(--border))] bg-[var(--sunk,var(--muted))]/40 px-[var(--s5u)] py-[var(--s2u)] text-3xs text-[var(--fg3,var(--muted-foreground))]">
              {footer}
            </div>
          )}
        </fieldset>
      </div>
    </div>
  );
}
