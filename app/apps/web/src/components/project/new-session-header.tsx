import type { Project } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { KeyRound, MoreHorizontal, X } from "lucide-react";
import { MobileNavButton } from "@/components/shell/mobile-nav";
import { ProjectTitleMenu } from "@/components/shell/project-title-menu";
import { ProjectTile } from "@/components/shell/sidebar/project-group";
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
      className="ph @container h-13 shrink-0 bg-[var(--bg)] px-3 sm:px-6"
    >
      <MobileNavButton />
      <span className="pi shrink-0">
        <ProjectTile project={project} />
      </span>
      <div className="flex min-w-0 flex-1 items-baseline gap-1.5 overflow-hidden">
        {phone ? (
          <ProjectTitleMenu project={project} className="max-w-[60%]" />
        ) : (
          <Link
            to="/projects/$projectId"
            params={{ projectId: project.id }}
            data-testid="new-session-project-name"
            data-project-id={project.id}
            className="inline-flex min-w-0 max-w-[60%] items-baseline gap-1 truncate text-[length:var(--t-ui)] font-medium text-[var(--fg)] hover:underline sm:max-w-none sm:shrink-0"
          >
            <span className="truncate">{project.name}</span>
            <span aria-hidden className="shrink-0 text-[var(--fg4)]">
              /
            </span>
          </Link>
        )}
        <h1 className="t min-w-0 shrink-0 truncate text-[var(--fg2)] @max-[24rem]:sr-only">
          {t("newSession.title")}
        </h1>
        <span className="m hidden shrink-0 @[30rem]:inline">{t("role.notStarted")}</span>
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
