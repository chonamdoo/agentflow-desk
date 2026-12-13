import { capabilityState } from "@codeden/contracts";
import {
  type Bot,
  ClipboardCheck,
  Compass,
  FolderPlus,
  GitPullRequest,
  Lock,
  ShieldCheck,
  Sparkles,
} from "lucide-react";
import { RoleChat } from "@/components/orchestration/role-chat";
import { RequestExample, RequestHeading } from "@/components/request-example";
import { Kbd } from "@/components/ui/design-system";
import { type MessageKey, useI18n } from "@/lib/i18n";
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
  const hasText = useComposerStore((s) => getDraft(s, draftKey).text.length > 0);
  return (
    <div className="request-grid">
      {items.map(({ icon, text }, index) => (
        <RequestExample
          key={text}
          icon={icon}
          disabled={hasText}
          className={index >= 2 && items.length === 3 ? "hidden sm:flex" : undefined}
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
    <div className="relative flex min-h-full flex-1 flex-col items-center justify-center px-6 pt-10 pb-12">
      <div
        aria-hidden
        className="pointer-events-none absolute inset-x-0 top-0 h-80 opacity-70"
        style={{
          background:
            "radial-gradient(45% 80% at 32% 0%, color-mix(in oklch, var(--ember, var(--primary)) 22%, transparent), transparent 72%), radial-gradient(45% 80% at 74% 8%, color-mix(in oklch, var(--running, var(--status-running)) 14%, transparent), transparent 72%)",
        }}
      />
      <div className="relative mb-5 flex size-[72px] items-center justify-center rounded-[var(--r-xl,16px)] bg-[var(--s2,var(--card))] shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),inset_0_0_0_1px_var(--line,var(--border)),var(--lift-2,0_6px_18px_-6px_oklch(0_0_0/42%))]">
        <BotCharacter
          silhouette="hex"
          state="IDLE"
          hueIndex={7}
          ground="s2"
          size={40}
          showPip={false}
        />
      </div>
      <span
        data-testid="orchestrator-readonly-badge"
        className="relative mb-3 inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-3xs font-semibold"
        style={{
          color: "var(--human, var(--status-running))",
          background: "color-mix(in oklch, var(--human, var(--status-running)) 13%, transparent)",
          boxShadow:
            "inset 0 0 0 1px color-mix(in oklch, var(--human, var(--status-running)) 28%, transparent)",
        }}
      >
        <Lock className="size-3" />
        <span>{t("home.readonlyBadge")}</span>
      </span>
      <h2 className="relative text-[27px] leading-[34px] font-bold tracking-[-0.024em] text-foreground">
        {t("home.heading")}
      </h2>
      <p className="relative mt-2.5 max-w-md text-center text-[14px] leading-[22px] text-muted-foreground">
        {t(hasProjects ? "home.subtitle" : "home.subtitleEmpty")}
      </p>
      <SuggestionGrid draftKey={draftKey} items={suggestions} />
      <ProjectsStrip />
      <div className="relative mt-6 flex flex-wrap items-center justify-center gap-x-4 gap-y-1.5 text-3xs text-[var(--fg4,var(--muted-foreground))]">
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
