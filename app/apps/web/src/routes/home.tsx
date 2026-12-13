import { capabilityState } from "@codeden/contracts";
import {
  type Bot,
  ChevronDown,
  ChevronUp,
  ClipboardCheck,
  Compass,
  FolderPlus,
  GitPullRequest,
  Lock,
  ShieldCheck,
  Sparkles,
} from "lucide-react";
import { useState } from "react";
import { RoleChat } from "@/components/orchestration/role-chat";
import { RequestExample, RequestHeading } from "@/components/request-example";
import { Button } from "@/components/ui/button";
import { Kbd } from "@/components/ui/design-system";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { getStarterCopy } from "@/lib/new-session-starters";
import { useSnapshotData } from "@/lib/queries";
import { formatCombo, shortcut } from "@/lib/shortcuts";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useUiStore } from "@/stores/ui";

const activeSuggestionKeys: { icon: typeof Bot; key: MessageKey }[] = [
  { icon: Sparkles, key: "home.suggestion1" },
  { icon: ClipboardCheck, key: "home.suggestion3" },
];

const emptySuggestionKeys: { icon: typeof Bot; key: MessageKey }[] = [
  { icon: Sparkles, key: "home.emptySuggestion1" },
  { icon: Compass, key: "home.emptySuggestion2" },
  { icon: ShieldCheck, key: "home.emptySuggestion3" },
];

/** Suggestions that fill the composer; shared by the orchestrator and PM empty states. */
export function SuggestionGrid({
  draftKey,
  items,
}: {
  draftKey: string;
  items: { icon: typeof Bot; text: string }[];
}) {
  const { lang } = useI18n();
  const copy = getStarterCopy(lang);
  const [expanded, setExpanded] = useState(false);
  const hasText = useComposerStore((s) => getDraft(s, draftKey).text.length > 0);
  return (
    <div className="request-grid">
      {items.map(({ icon, text }, index) => (
        <RequestExample
          key={text}
          icon={icon}
          disabled={hasText}
          className={!expanded && index >= 2 && items.length === 3 ? "hidden sm:flex" : undefined}
          onClick={() => {
            const store = useComposerStore.getState();
            if (getDraft(store, draftKey).text.length > 0) return;
            store.setText(draftKey, text);
            store.focus();
          }}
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
  );
}

function OrchestratorEmpty({ draftKey }: { draftKey: string }) {
  const setAddProject = useUiStore((s) => s.setAddProjectOpen);
  const { t } = useI18n();
  const projects = useSnapshotData((s) => s.projects, []);
  const capabilities = useSnapshotData((s) => s.capabilities, undefined);
  const hasProjects = projects.length > 0;
  const githubSyncAvailable = capabilityState(capabilities, "github.sync").state === "available";
  const resolvedKeys = hasProjects
    ? [
        ...activeSuggestionKeys,
        githubSyncAvailable
          ? { icon: GitPullRequest, key: "home.suggestion4Github" as const }
          : { icon: Compass, key: "home.suggestion4" as const },
      ]
    : emptySuggestionKeys;
  const suggestions = resolvedKeys.map((s) => ({ icon: s.icon, text: t(s.key) }));
  return (
    <div className="my-auto w-full px-4 py-6 sm:px-6">
      <div className="request-guide">
        <RequestHeading title={t("home.heading")} />
        <SuggestionGrid draftKey={draftKey} items={suggestions} />
        <p className="request-hint">{t(hasProjects ? "home.subtitle" : "home.subtitleEmpty")}</p>
        {!hasProjects && (
          <button
            type="button"
            onClick={() => setAddProject(true)}
            className="mt-3 inline-flex min-h-11 items-center gap-2 rounded-[var(--r-md)] bg-[var(--s2)] px-4 text-sm font-semibold"
          >
            <FolderPlus className="size-4" /> {t("home.addProject")}
          </button>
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

/** The orchestrator chat, pinned at the top of the sidebar (§8.1). */
export function HomePage() {
  return (
    <RoleChat
      kind="orchestrator"
      projectId={null}
      empty={(draftKey) => <OrchestratorEmpty draftKey={draftKey} />}
    />
  );
}
