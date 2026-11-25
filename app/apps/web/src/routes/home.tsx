import { Link } from "@tanstack/react-router";
import {
  type Bot,
  FolderPlus,
  GitPullRequest,
  ListChecks,
  Lock,
  ShieldAlert,
  Sparkles,
} from "lucide-react";
import { RoleChat } from "@/components/orchestration/role-chat";
import { ProjectTile } from "@/components/shell/sidebar/project-group";
import { BotCharacter, Kbd } from "@/components/ui/design-system";
import { useSnapshotData } from "@/lib/queries";
import { useComposerStore } from "@/stores/composer";
import { useUiStore } from "@/stores/ui";

const suggestions = [
  { icon: Sparkles, text: "What's going on across my projects?" },
  { icon: ListChecks, text: "Triage the open issues in my main project" },
  { icon: ShieldAlert, text: "Run a security audit across all projects" },
  { icon: GitPullRequest, text: "Which pull requests are waiting on me?" },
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
  const projects = useSnapshotData((s) => s.projects, []);
  const setAddProject = useUiStore((s) => s.setAddProjectOpen);
  return (
    <div className="relative mt-6 flex max-w-2xl flex-wrap items-center justify-center gap-2">
      {projects.map((p) => (
        <Link
          key={p.id}
          to="/projects/$projectId"
          params={{ projectId: p.id }}
          className="inline-flex h-8 items-center gap-1.5 rounded-full bg-[var(--s2,var(--secondary))] px-3 text-2xs font-medium text-foreground/85 shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),inset_0_0_0_1px_var(--line,var(--border))] transition-colors hover:bg-[var(--s3,var(--accent))] hover:text-foreground"
        >
          <ProjectTile project={p} /> {p.name}
        </Link>
      ))}
      <button
        type="button"
        onClick={() => setAddProject(true)}
        className="inline-flex h-8 items-center gap-1.5 rounded-[var(--r-md,9px)] bg-[var(--s2,var(--secondary))] px-3 text-2xs font-semibold text-foreground shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),inset_0_0_0_1px_var(--line-2,var(--border))] transition-colors hover:bg-[var(--s3,var(--accent))]"
      >
        <FolderPlus className="size-3.5 text-muted-foreground" /> Add project
      </button>
    </div>
  );
}

function OrchestratorEmpty({ draftKey }: { draftKey: string }) {
  return (
    <div className="relative flex flex-1 flex-col items-center justify-center overflow-hidden px-6 py-10">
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
        <span>Read-only orchestrator</span>
      </span>
      <h2 className="relative text-[27px] leading-[34px] font-bold tracking-[-0.024em] text-foreground">
        What should we build?
      </h2>
      <p className="relative mt-2.5 max-w-md text-center text-[14px] leading-[22px] text-muted-foreground">
        Talk to the orchestrator. It knows what's running in every project, hands work to project
        managers and keeps every step visible in GitHub.
      </p>
      <SuggestionGrid draftKey={draftKey} items={suggestions} />
      <ProjectsStrip />
      <div className="relative mt-6 flex flex-wrap items-center justify-center gap-x-4 gap-y-1.5 text-3xs text-[var(--fg4,var(--muted-foreground))]">
        <span className="inline-flex items-center gap-1.5">
          <Kbd>⌘K</Kbd>
          <span>Command palette</span>
        </span>
        <span className="inline-flex items-center gap-1.5">
          <Kbd>/</Kbd>
          <span>Commands & skills</span>
        </span>
        <span className="inline-flex items-center gap-1.5">
          <Kbd>Ctrl J</Kbd>
          <span>Terminal</span>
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
