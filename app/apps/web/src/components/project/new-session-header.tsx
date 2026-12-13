import type { Project } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { KeyRound, MoreHorizontal, X } from "lucide-react";
import { MobileNavButton } from "@/components/shell/mobile-nav";
import { ProjectTile } from "@/components/shell/sidebar/project-group";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { useI18n } from "@/lib/i18n";

export function NewSessionHeader({ project }: { project: Project }) {
  const { t } = useI18n();
  return (
    <header className="ph @container h-14 shrink-0 bg-[var(--bg)] px-4 md:hidden">
      <MobileNavButton />
      <span className="pi shrink-0">
        <ProjectTile project={project} />
      </span>
      <div className="flex min-w-0 shrink items-baseline gap-2 overflow-hidden">
        <Link
          to="/projects/$projectId"
          params={{ projectId: project.id }}
          className="min-w-0 truncate text-[15px] font-semibold text-[var(--fg)] hover:text-[var(--e810-accent)]"
        >
          {project.name}
        </Link>
        <h1 className="shrink-0 text-sm text-[var(--fg3)]">{t("newSession.title")}</h1>
      </div>
    </header>
  );
}

export function NewSessionOptions({
  workKey,
  onWorkKey,
}: {
  workKey: string;
  onWorkKey: (key: string) => void;
}) {
  const key = workKey.trim();
  return (
    <>
      {key && (
        <span
          title="Work key: sessions with the same key are flagged as duplicates"
          className="chip t-3xs ml-1 max-w-44 py-0.5 font-mono [&_svg]:size-3"
          data-testid="work-key-chip"
        >
          <KeyRound />
          <span className="truncate">{key}</span>
        </span>
      )}
      <div className="flex shrink-0 items-center">
        <Popover>
          <PopoverTrigger asChild>
            <Button
              variant="ghost"
              size="icon-lg"
              className="size-11 text-[var(--fg3)] hover:text-[var(--fg)]"
              aria-label="Session options"
            >
              <MoreHorizontal />
            </Button>
          </PopoverTrigger>
          <PopoverContent
            align="end"
            className="w-80 space-y-2 border-[var(--line-2)] bg-[var(--s2)] shadow-[var(--lift-3)]"
          >
            <Label htmlFor="new-session-work-key" className="text-[13px] text-[var(--fg)]">
              Work key <span className="font-normal text-[var(--fg4)]">(optional)</span>
            </Label>
            <div className="flex items-center gap-1">
              <Input
                id="new-session-work-key"
                value={workKey}
                onChange={(e) => onWorkKey(e.target.value)}
                placeholder="issue:151"
                className="font-mono text-[13px]"
              />
              {workKey && (
                <Button
                  variant="ghost"
                  size="icon-sm"
                  className="text-[var(--fg3)]"
                  onClick={() => onWorkKey("")}
                  aria-label="Clear the work key"
                >
                  <X />
                </Button>
              )}
            </div>
            <p className="text-2xs text-[var(--fg3)]">
              Sessions with the same key are flagged as duplicates before anything starts. Without
              one, AgentFlow derives it from the task.
            </p>
          </PopoverContent>
        </Popover>
      </div>
    </>
  );
}
