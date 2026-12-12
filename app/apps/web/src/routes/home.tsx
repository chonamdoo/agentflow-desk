import { capabilityState } from "@codeden/contracts";
import { Link, useNavigate } from "@tanstack/react-router";
import {
  type Bot,
  ClipboardCheck,
  Compass,
  FolderPlus,
  GitPullRequest,
  ListChecks,
  Lock,
  ShieldCheck,
  Sparkles,
} from "lucide-react";
import { RoleChat } from "@/components/orchestration/role-chat";
import { ProjectTile } from "@/components/shell/sidebar/project-group";
import { BotCharacter, Button, Kbd, ProjectChooser } from "@/components/ui/design-system";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { formatCombo, shortcut } from "@/lib/shortcuts";
import { useComposerStore } from "@/stores/composer";
import { useUiStore } from "@/stores/ui";

const activeSuggestionKeys: { icon: typeof Bot; key: MessageKey }[] = [
  { icon: Sparkles, key: "home.suggestion1" },
  { icon: ListChecks, key: "home.suggestion2" },
  { icon: ClipboardCheck, key: "home.suggestion3" },
];

const emptySuggestionKeys: { icon: typeof Bot; key: MessageKey }[] = [
  { icon: Sparkles, key: "home.emptySuggestion1" },
  { icon: Compass, key: "home.emptySuggestion2" },
  { icon: ShieldCheck, key: "home.emptySuggestion3" },
  { icon: ListChecks, key: "home.emptySuggestion4" },
];

/** Suggestions that fill the composer; shared by the orchestrator and PM empty states. */
export function SuggestionGrid({
  draftKey,
  items,
}: {
  draftKey: string;
  items: { icon: typeof Bot; text: string }[];
}) {
  const setText = useComposerStore((s) => s.setText);
  const focus = useComposerStore((s) => s.focus);
  return (
    <div className="relative mt-8 grid w-full max-w-2xl grid-cols-1 gap-2.5 sm:grid-cols-2">
      {items.map((s) => (
        <button
          key={s.text}
          type="button"
          onClick={() => {
            setText(draftKey, s.text);
            focus();
          }}
          className="flex items-center gap-3 rounded-[var(--r-lg,12px)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-4 py-3.5 text-left text-[12.5px] font-medium text-foreground/90 shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),var(--lift-1,0_1px_2px_oklch(0_0_0/22%))] transition-[background-color,transform,box-shadow] hover:-translate-y-px hover:bg-[var(--s2,var(--accent))] hover:text-foreground"
        >
          <s.icon className="size-4 shrink-0 text-[var(--fg3,var(--muted-foreground))]" />
          <span>{s.text}</span>
        </button>
      ))}
    </div>
  );
}

function ProjectsStrip() {
  const projects = useSnapshotData((s) => s.projects, []).filter((p) => !p.archivedAt);
  const sessions = useSnapshotData((s) => s.sessions, []);
  const setAddProject = useUiStore((s) => s.setAddProjectOpen);
  const navigate = useNavigate();
  const { t } = useI18n();
  const latest = new Map<string, number>();
  for (const session of sessions) {
    if (!session.projectId || session.archivedAt || session.role !== "agent") continue;
    const time = Date.parse(session.updatedAt);
    if (time > (latest.get(session.projectId) ?? 0)) latest.set(session.projectId, time);
  }
  const recent = projects
    .filter((p) => !p.pinned && latest.has(p.id))
    .sort((a, b) => (latest.get(b.id) ?? 0) - (latest.get(a.id) ?? 0));
  const groups = [
    { label: t("nav.pinned"), items: projects.filter((p) => p.pinned) },
    { label: t("home.recent"), items: recent },
  ];
  return (
    <div className="relative mt-6 w-full max-w-2xl space-y-2">
      {groups.map(({ label, items }) =>
        items.length ? (
          <section key={label} aria-label={label} className="flex flex-wrap items-center gap-2">
            <h3 className="text-xs font-medium text-muted-foreground">{label}</h3>
            {items.slice(0, 4).map((p) => (
              <Link
                key={p.id}
                to="/projects/$projectId"
                params={{ projectId: p.id }}
                title={p.name}
                className="inline-flex min-h-9 min-w-0 max-w-full items-center gap-2 rounded-full bg-secondary px-3 text-xs hover:bg-accent pointer-coarse:min-h-11"
              >
                <ProjectTile project={p} />
                <span className="truncate">{p.name}</span>
              </Link>
            ))}
          </section>
        ) : null,
      )}
      <div className="flex flex-wrap justify-center gap-2">
        {projects.length > 0 && (
          <ProjectChooser
            projects={projects}
            title={t("home.switchProject")}
            onSelect={(projectId) => void navigate({ to: "/projects/$projectId", params: { projectId } })}
          >
            <Button type="button" variant="outline" className="pointer-coarse:min-h-11">
              {t("home.switchProject")} · {projects.length}
            </Button>
          </ProjectChooser>
        )}
        <Button type="button" variant="outline" onClick={() => setAddProject(true)} className="pointer-coarse:min-h-11">
          <FolderPlus className="size-4" /> {t("home.addProject")}
        </Button>
      </div>
    </div>
  );
}

function OrchestratorEmpty({ draftKey }: { draftKey: string }) {
  const { t } = useI18n();
  const projects = useSnapshotData((s) => s.projects, []);
  const capabilities = useSnapshotData((s) => s.capabilities, undefined);
  const hasProjects = projects.some((p) => !p.archivedAt);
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
