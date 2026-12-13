import type { UiLanguage } from "@codeden/contracts";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import type { StarterCopy } from "@/lib/new-session-starters";

export interface StarterOverwriteDialogProps {
  readonly open: boolean;
  readonly copy: StarterCopy;
  readonly lang: UiLanguage;
  readonly hasText: boolean;
  readonly existingText: string;
  readonly attachmentCount: number;
  readonly onOpenChange: (open: boolean) => void;
  readonly onCloseAutoFocus?: (event: Event) => void;
  readonly onAppend: () => void;
  readonly onReplace: () => void;
  readonly onKeep: () => void;
}

export function StarterOverwriteDialog({
  open,
  copy,
  lang,
  hasText,
  existingText,
  attachmentCount,
  onOpenChange,
  onCloseAutoFocus,
  onAppend,
  onReplace,
  onKeep,
}: StarterOverwriteDialogProps) {
  const previewText = existingText.length > 140 ? `${existingText.slice(0, 140)}…` : existingText;
  const attachmentNotice =
    attachmentCount > 0
      ? lang === "ko"
        ? `기존 첨부 파일 ${attachmentCount}개는 그대로 유지돼요.`
        : `${attachmentCount} attached file(s) will be preserved.`
      : null;

  return (
    <AlertDialog open={open} onOpenChange={onOpenChange}>
      <AlertDialogContent
        data-testid="starter-overwrite-dialog"
        onCloseAutoFocus={onCloseAutoFocus}
      >
        <AlertDialogHeader>
          <AlertDialogTitle>{copy.overwriteTitle}</AlertDialogTitle>
          <AlertDialogDescription>
            {hasText ? copy.overwriteDescriptionText : copy.overwriteDescriptionAttachments}
          </AlertDialogDescription>
        </AlertDialogHeader>
        {(previewText.length > 0 || attachmentNotice !== null) && (
          <div className="flex flex-col gap-[var(--s2u)] rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s2)] p-[var(--s3u)] text-left text-xs text-[var(--fg2)]">
            {previewText.length > 0 && (
              <p
                data-testid="starter-overwrite-preview"
                className="max-h-32 overflow-y-auto whitespace-pre-wrap break-words"
              >
                {previewText}
              </p>
            )}
            {attachmentNotice !== null && (
              <p data-testid="starter-overwrite-attachments" className="text-[var(--fg3)]">
                {attachmentNotice}
              </p>
            )}
          </div>
        )}
        <AlertDialogFooter className="flex-col gap-[var(--s2u)] sm:flex-col">
          {hasText && (
            <AlertDialogAction
              type="button"
              variant="outline"
              data-testid="starter-overwrite-append"
              className="h-11 min-h-11 w-full"
              onClick={onAppend}
            >
              {copy.overwriteAppend}
            </AlertDialogAction>
          )}
          <AlertDialogAction
            type="button"
            data-testid="starter-overwrite-replace"
            className="h-11 min-h-11 w-full"
            onClick={onReplace}
          >
            {copy.overwriteReplace}
          </AlertDialogAction>
          <AlertDialogCancel
            type="button"
            data-testid="starter-overwrite-keep"
            className="h-11 min-h-11 w-full"
            onClick={onKeep}
          >
            {copy.overwriteKeep}
          </AlertDialogCancel>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
