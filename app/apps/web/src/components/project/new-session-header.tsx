import type { Project } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { KeyRound, MoreHorizontal, X } from "lucide-react";
import { MobileBackButton } from "@/components/shell/mobile-nav";
import { ProjectTitleMenu } from "@/components/shell/project-title-menu";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { useI18n } from "@/lib/i18n";
import { useViewport } from "@/lib/viewport";

/**
 * Top bar of the New session draft, laid out like a session's: the project, "New session", and
 * a ⋯ control for the optional work key, which is sent with the first message. A key that is set
 * shows as a chip.
 */
export function NewSessionHeader({
  project,
  workKey,
  onWorkKey,
}: {
  project: Project;
  workKey: string;
  onWorkKey: (key: string) => void;
}) {
  const key = workKey.trim();
  const { t } = useI18n();
  const { phone } = useViewport();
  return (
    <header
      data-chat-header="true"
      data-mobile-topbar="true"
      data-project-id={project.id}
      className="@container flex h-[52px] shrink-0 items-center gap-2 bg-[var(--bg)] px-2 max-md:h-12 md:pr-3 md:pl-6"
    >
      <MobileBackButton
        className="ml-0"
        fallbackTo="/projects/$projectId"
        fallbackParams={{ projectId: project.id }}
      />
      <div className="flex min-w-0 flex-1 items-baseline gap-2 overflow-hidden">
        <h1 className="min-w-0 shrink-0 truncate text-[length:var(--t-body)] font-semibold text-[var(--fg)] max-md:text-[length:var(--t-title)]">
          {t("newSession.title")}
        </h1>
        {phone ? (
          <ProjectTitleMenu project={project} className="max-w-[55%] text-[length:var(--t-ui)] text-[var(--fg4)]" />
        ) : (
          <Link
            to="/projects/$projectId"
            params={{ projectId: project.id }}
            data-testid="new-session-project-name"
            data-project-id={project.id}
            className="min-w-0 truncate text-[length:var(--t-ui)] font-normal text-[var(--fg4)] hover:text-[var(--fg2)]"
          >
            {project.name}
          </Link>
        )}
      </div>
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
      <div className="ml-auto flex shrink-0 items-center">
        <Popover>
          <PopoverTrigger asChild>
            <Button
              variant="ghost"
              size="icon-sm"
              className="text-[var(--fg3)] hover:text-[var(--fg)]"
              aria-label="Session options"
            >
              <MoreHorizontal />
            </Button>
          </PopoverTrigger>
          <PopoverContent
            align="end"
            className="w-80 space-y-2 border-[var(--line-2)] bg-[var(--s2)] shadow-[var(--lift-3)]"
          >
            <Label
              htmlFor="new-session-work-key"
              className="text-[length:var(--t-ui)] text-[var(--fg)]"
            >
              Work key <span className="font-normal text-[var(--fg4)]">(optional)</span>
            </Label>
            <div className="flex items-center gap-1">
              <Input
                id="new-session-work-key"
                value={workKey}
                onChange={(e) => onWorkKey(e.target.value)}
                placeholder="issue:151"
                className="font-mono text-[length:var(--t-ui)]"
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
              one, Nara derives it from the task.
            </p>
          </PopoverContent>
        </Popover>
      </div>
    </header>
  );
}
