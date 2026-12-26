import type {
  Project,
  PromoteSessionRequestInit,
  PromoteSessionResponse,
  Session,
} from "@codeden/contracts";
import { useMutation } from "@tanstack/react-query";
import { FileText, FolderPlus, NotebookPen, Sparkles } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { useClient } from "@/lib/api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { copyWithFeedback } from "@/lib/copy";
import { everydayLensLabel } from "@/lib/everyday";
import { useSnapshotData } from "@/lib/queries";

function EverydayPromoteDropdown({
  session,
  projects,
  onResult,
}: {
  session: Session;
  projects: ReadonlyArray<{ readonly id: string; readonly name: string }>;
  onResult: (result: PromoteSessionResponse) => void;
}) {
  const client = useClient();
  const promote = useMutation({
    mutationFn: (req: PromoteSessionRequestInit) => client.promoteSession(session.id, req),
    onSuccess: (result) => {
      onResult(result);
      if (result.target === "note") {
        toast.success(`Saved note: ${result.fileName}`, { description: result.path });
      } else if (result.target === "prd") {
        toast.success(`Saved PRD: ${result.fileName}`, { description: result.path });
      } else {
        toast.success(`Project draft ready: ${result.title}`, {
          description: result.prdPath,
          action: {
            label: "Copy PRD",
            onClick: () => void copyWithFeedback(result.prdMarkdown, "PRD copied"),
          },
        });
      }
    },
    onError: (error) => {
      toast.error("Promote failed", {
        description: error instanceof Error ? error.message : String(error),
      });
    },
  });

  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          size="xs"
          variant="outline"
          disabled={promote.isPending}
          data-testid="everyday-promote-trigger"
        >
          Promote
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-60">
        <DropdownMenuLabel>Promote thread</DropdownMenuLabel>
        <DropdownMenuItem
          data-testid="promote-to-note"
          onSelect={() => promote.mutate({ target: "note" })}
        >
          <NotebookPen /> Promote to Note
        </DropdownMenuItem>
        <DropdownMenuItem
          data-testid="promote-to-prd"
          onSelect={() => promote.mutate({ target: "prd" })}
        >
          <FileText /> Promote to PRD
        </DropdownMenuItem>
        <DropdownMenuSeparator />
        <DropdownMenuItem
          data-testid="promote-to-project-draft"
          onSelect={() => promote.mutate({ target: "project" })}
        >
          <FolderPlus /> Create Project PRD Draft
        </DropdownMenuItem>
        {projects.slice(0, 5).map((project) => (
          <DropdownMenuItem
            key={project.id}
            data-testid={`promote-to-project-${project.id}`}
            onSelect={() => promote.mutate({ target: "project", projectId: project.id })}
          >
            <FolderPlus /> Draft card in {project.name}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

const EMPTY_PROJECTS: Project[] = [];

export function EverydayPromoteMenu({ session }: { session: Session }) {
  const promoteAvailable = useSnapshotData(
    (s) => isCapabilityAvailable(s.capabilities, "sessions.promote"),
    false,
  );
  const [lastResult, setLastResult] = useState<PromoteSessionResponse | null>(null);
  const lensLabel = everydayLensLabel(session.lens);
  const projects = useSnapshotData(
    (s) => s.projects.filter((project) => !project.archivedAt),
    EMPTY_PROJECTS,
  );

  return (
    <div className="flex items-center gap-1.5" data-testid="everyday-promote-controls">
      {lensLabel && (
        <span
          data-testid="everyday-lens-badge"
          className="hidden h-6 items-center gap-1 rounded-md border border-border/80 px-2 text-2xs text-muted-foreground sm:inline-flex"
        >
          <Sparkles className="size-3" />
          <span>{lensLabel}</span>
        </span>
      )}
      {promoteAvailable && (
        <EverydayPromoteDropdown session={session} projects={projects} onResult={setLastResult} />
      )}
      {lastResult && (
        <span className="sr-only" data-testid="everyday-promote-result">
          {lastResult.target === "project" ? lastResult.prdPath : lastResult.path}
        </span>
      )}
    </div>
  );
}
