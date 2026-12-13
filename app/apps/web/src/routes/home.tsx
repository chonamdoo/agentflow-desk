import {
  Bot,
  ChevronDown,
  ChevronUp,
  Clock,
  Compass,
  FolderPlus,
  Lock,
  RotateCcw,
  ShieldCheck,
  Sparkles,
} from "lucide-react";
import { useState } from "react";
import { RoleChat } from "@/components/orchestration/role-chat";
import { RequestExample, RequestHeading } from "@/components/request-example";
import { StarterOverwriteDialog } from "@/components/starter-overwrite-dialog";
import { Button } from "@/components/ui/button";
import { Kbd } from "@/components/ui/design-system";
import { type MessageKey, useI18n } from "@/lib/i18n";
import {
  applySuggestionDraftText,
  attachmentIdsOf,
  getStarterCopy,
  hasExistingDraftContent,
  sameAttachmentIds,
} from "@/lib/new-session-starters";
import { useSnapshot } from "@/lib/queries";
import { formatCombo, shortcut } from "@/lib/shortcuts";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useUiStore } from "@/stores/ui";

interface HomeSuggestionDef {
  readonly icon: typeof Bot;
  readonly key: MessageKey;
  readonly draftKey: MessageKey;
  readonly testId: string;
}

const activeSuggestionDefs: readonly HomeSuggestionDef[] = [
  {
    icon: Clock,
    key: "home.suggestion1",
    draftKey: "home.suggestion1Draft",
    testId: "home-starter-weekly",
  },
  {
    icon: Bot,
    key: "home.suggestion2",
    draftKey: "home.suggestion2Draft",
    testId: "home-starter-bot",
  },
  {
    icon: ShieldCheck,
    key: "home.suggestion3",
    draftKey: "home.suggestion3Draft",
    testId: "home-starter-review",
  },
];

const emptySuggestionKeys: readonly { readonly icon: typeof Bot; readonly key: MessageKey }[] = [
  { icon: Sparkles, key: "home.emptySuggestion1" },
  { icon: Compass, key: "home.emptySuggestion2" },
  { icon: ShieldCheck, key: "home.emptySuggestion3" },
];

export interface SuggestionItem {
  readonly icon: typeof Bot;
  readonly text: string;
  readonly draft?: string;
  readonly testId?: string;
}

interface PendingSuggestionChoice {
  readonly prompt: string;
  readonly hasText: boolean;
  readonly existingText: string;
  readonly attachmentCount: number;
  readonly triggerEl: HTMLButtonElement | null;
}

interface SuggestionUndoSnapshot {
  readonly draftKey: string;
  readonly previousText: string;
  readonly appliedText: string;
  readonly appliedAttachmentIds: readonly string[];
}

export function SuggestionGrid({
  draftKey,
  items,
}: {
  draftKey: string;
  items: readonly SuggestionItem[];
}) {
  const { lang } = useI18n();
  const copy = getStarterCopy(lang);
  const [expanded, setExpanded] = useState(false);
  const [pendingChoice, setPendingChoice] = useState<PendingSuggestionChoice | null>(null);
  const [undoSnapshot, setUndoSnapshot] = useState<SuggestionUndoSnapshot | null>(null);
  const draft = useComposerStore((s) => getDraft(s, draftKey));

  const canUndo =
    undoSnapshot !== null &&
    undoSnapshot.draftKey === draftKey &&
    draft.text === undoSnapshot.appliedText &&
    sameAttachmentIds(draft.attachments, undoSnapshot.appliedAttachmentIds);

  const restoreTriggerFocus = (triggerEl: HTMLButtonElement | null) => {
    if (!triggerEl) return;
    requestAnimationFrame(() => {
      if (triggerEl.isConnected) triggerEl.focus();
    });
  };

  const applyDraftNow = (prompt: string, mode: "fill" | "append" | "replace") => {
    const store = useComposerStore.getState();
    const liveDraft = getDraft(store, draftKey);
    const nextText = applySuggestionDraftText(liveDraft.text, prompt, mode);
    if (mode === "append" || mode === "replace") {
      setUndoSnapshot({
        draftKey,
        previousText: liveDraft.text,
        appliedText: nextText,
        appliedAttachmentIds: attachmentIdsOf(liveDraft),
      });
    } else {
      setUndoSnapshot(null);
    }
    store.setText(draftKey, nextText);
    store.focus();
  };

  const handleSelect = (prompt: string, triggerEl: HTMLButtonElement | null) => {
    const store = useComposerStore.getState();
    const liveDraft = getDraft(store, draftKey);
    if (hasExistingDraftContent(liveDraft)) {
      setPendingChoice({
        prompt,
        hasText: liveDraft.text.length > 0,
        existingText: liveDraft.text,
        attachmentCount: liveDraft.attachments.length,
        triggerEl,
      });
      return;
    }
    applyDraftNow(prompt, "fill");
  };

  const handleConfirmPending = (mode: "append" | "replace") => {
    const choice = pendingChoice;
    setPendingChoice(null);
    if (!choice) return;
    applyDraftNow(choice.prompt, mode);
  };

  const handleCancelPending = () => {
    const triggerEl = pendingChoice?.triggerEl ?? null;
    setPendingChoice(null);
    restoreTriggerFocus(triggerEl);
  };

  const handleUndo = () => {
    const snap = undoSnapshot;
    setUndoSnapshot(null);
    if (!snap || snap.draftKey !== draftKey) return;
    const store = useComposerStore.getState();
    const liveDraft = getDraft(store, draftKey);
    if (
      liveDraft.text !== snap.appliedText ||
      !sameAttachmentIds(liveDraft.attachments, snap.appliedAttachmentIds)
    ) {
      return;
    }
    store.setText(draftKey, snap.previousText);
    store.focus();
  };

  return (
    <>
      {canUndo && (
        <div
          role="status"
          data-testid="starter-undo-banner"
          className="mb-[var(--s3u)] flex flex-wrap items-center justify-between gap-[var(--s2u)] rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s2)] px-[var(--s4u)] py-[var(--s3u)] text-left text-xs text-[var(--fg2)]"
        >
          <span>{copy.undoAppliedNotice}</span>
          <Button
            type="button"
            variant="outline"
            size="sm"
            data-testid="starter-undo-replace"
            className="h-11 min-h-11"
            onClick={handleUndo}
          >
            <RotateCcw className="size-3.5" />
            {copy.undoReplace}
          </Button>
        </div>
      )}
      <div className="request-grid">
        {items.map(({ icon, text, draft: itemDraft, testId }, index) => (
          <RequestExample
            key={testId ?? text}
            icon={icon}
            data-testid={testId}
            className={!expanded && index >= 2 && items.length === 3 ? "hidden sm:flex" : undefined}
            onClick={(event) => handleSelect(itemDraft ?? text, event.currentTarget)}
          >
            {text}
          </RequestExample>
        ))}
        {items.length === 3 && (
          <Button
            type="button"
            variant="outline"
            className="col-span-full min-h-11 sm:hidden"
            aria-expanded={expanded}
            onClick={() => setExpanded((value) => !value)}
          >
            {expanded ? <ChevronUp aria-hidden /> : <ChevronDown aria-hidden />}
            {expanded ? copy.showLessCards : copy.showMoreCards(items.length - 2)}
          </Button>
        )}
      </div>
      <StarterOverwriteDialog
        open={pendingChoice !== null}
        copy={copy}
        lang={lang}
        hasText={Boolean(pendingChoice?.hasText)}
        existingText={pendingChoice?.existingText ?? ""}
        attachmentCount={pendingChoice?.attachmentCount ?? 0}
        onOpenChange={(open) => {
          if (!open) handleCancelPending();
        }}
        onAppend={() => handleConfirmPending("append")}
        onReplace={() => handleConfirmPending("replace")}
        onKeep={handleCancelPending}
      />
    </>
  );
}

function OrchestratorEmpty({ draftKey }: { draftKey: string }) {
  const setAddProject = useUiStore((s) => s.setAddProjectOpen);
  const { t } = useI18n();
  const { data: snapshot } = useSnapshot();
  const isLoading = snapshot === undefined;
  const hasProjects = (snapshot?.projects.length ?? 0) > 0;
  const suggestions: SuggestionItem[] = hasProjects
    ? activeSuggestionDefs.map((s) => ({
        icon: s.icon,
        text: t(s.key),
        draft: t(s.draftKey),
        testId: s.testId,
      }))
    : emptySuggestionKeys.map((s) => ({ icon: s.icon, text: t(s.key) }));
  return (
    <div className="my-auto w-full px-4 py-6 sm:px-6">
      <div className="request-guide">
        <RequestHeading title={t("home.heading")} />
        {isLoading ? (
          <div
            role="status"
            aria-busy="true"
            data-testid="home-starters-loading"
            className="request-grid"
          >
            <div className="h-[68px] animate-pulse rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s1)]" />
            <div className="h-[68px] animate-pulse rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s1)]" />
            <div className="hidden h-[68px] animate-pulse rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s1)] sm:block" />
          </div>
        ) : (
          <>
            <SuggestionGrid draftKey={draftKey} items={suggestions} />
            <p className="request-hint">
              {t(hasProjects ? "home.subtitle" : "home.subtitleEmpty")}
            </p>
            {!hasProjects && (
              <button
                type="button"
                onClick={() => setAddProject(true)}
                className="mt-3 inline-flex min-h-11 items-center gap-2 rounded-[var(--r-md)] bg-[var(--s2)] px-4 text-sm font-semibold"
              >
                <FolderPlus className="size-4" /> {t("home.addProject")}
              </button>
            )}
          </>
        )}
        <div className="mt-4 flex flex-wrap items-center justify-center gap-x-4 gap-y-1.5 text-xs text-[var(--fg3)]">
          <span
            data-testid="orchestrator-readonly-badge"
            className="inline-flex items-center gap-1.5"
          >
            <Lock className="size-3" />
            <span>{t("home.readonlyBadge")}</span>
          </span>
          <span className="inline-flex items-center gap-1.5">
            <Kbd>{formatCombo(shortcut("palette").combo)}</Kbd>
            <span>{t("home.kbdPalette")}</span>
          </span>
          <span className="inline-flex items-center gap-1.5">
            <Kbd>/</Kbd>
            <span>{t("home.kbdSkills")}</span>
          </span>
        </div>
      </div>
    </div>
  );
}

export function HomePage() {
  return (
    <RoleChat
      kind="orchestrator"
      projectId={null}
      empty={(draftKey) => <OrchestratorEmpty draftKey={draftKey} />}
    />
  );
}
