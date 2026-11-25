import type { ProjectSource } from "@codeden/contracts";
import { useMutation, useQuery } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { FolderOpen, GitBranch, Info } from "lucide-react";
import { useEffect, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { useClient } from "@/lib/api";
import { platform } from "@/lib/platform";
import { snapshotQuery } from "@/lib/snapshot-query";
import { useUiStore } from "@/stores/ui";
import { FolderBrowser } from "./folder-browser";
import { NativeFolderField } from "./native-folder-field";

/** Pick a local folder (server-side picker) or clone a GitHub repo. Shared by setup and the sidebar. */
export function ProjectSourcePicker({
  onCreated,
  submitLabel = "Add project",
}: {
  onCreated: (projectId: string) => void;
  submitLabel?: string;
}) {
  const client = useClient();
  const [source, setSource] = useState<"folder" | "clone">("folder");
  const [folder, setFolder] = useState<string | null>(null);
  const [url, setUrl] = useState("");
  const [pendingProjectId, setPendingProjectId] = useState<string | null>(null);
  const { data: projectedProjectId } = useQuery({
    ...snapshotQuery(client),
    enabled: pendingProjectId !== null,
    refetchInterval: pendingProjectId !== null ? 500 : false,
    select: (snapshot) =>
      pendingProjectId &&
      snapshot.projects.some((project) => project.id === pendingProjectId) &&
      snapshot.af?.projects.some((project) => project.id === pendingProjectId)
        ? pendingProjectId
        : null,
  });
  const create = useMutation({
    mutationFn: async (input: ProjectSource) => {
      const path =
        input.type === "local" ? input.path : (await client.cloneProject({ url: input.url })).path;
      const { registration } = await client.afOp("project-add", { path });
      if (!registration) throw new Error("AgentFlow did not return project registration");
      if (registration.kit.action === "blocked") {
        throw new Error("Kit upgrade is blocked: unresolved runs exist");
      }
      return registration;
    },
    onSuccess: ({ project, kit }) => {
      const name = project.path.split(/[/\\]/).filter(Boolean).at(-1) ?? project.id;
      toast.success(`Added ${name}`);
      toast.info(`Kit: ${kit.action}`);
      setPendingProjectId(project.id);
    },
    onError: (e) => toast.error("Couldn't add the project", { description: e.message }),
  });
  useEffect(() => {
    if (!projectedProjectId) return;
    setPendingProjectId(null);
    onCreated(projectedProjectId);
  }, [projectedProjectId, onCreated]);
  const valid =
    source === "folder"
      ? Boolean(folder)
      : /^((https:\/\/|git@)github\.com[:/].+\/.+|[\w.-]+\/[\w.-]+)$/.test(url.trim());

  return (
    <div className="space-y-4">
      <div className="grid grid-cols-2 gap-3.5">
        {(
          [
            ["folder", FolderOpen, "Local folder", "Choose a repository on this machine."],
            [
              "clone",
              GitBranch,
              "Clone from GitHub",
              "Paste a repository URL and AgentFlow clones it.",
            ],
          ] as const
        ).map(([id, Icon, title, desc]) => (
          <button
            key={id}
            type="button"
            aria-pressed={source === id}
            onClick={() => setSource(id)}
            className="pick transition-colors hover:bg-[var(--s2)]"
          >
            <Icon className="ic size-5" aria-hidden="true" />
            <div className="t-ui mt-3 font-semibold text-foreground">{title}</div>
            <div className="t-2xs ink3 mt-1 leading-snug">{desc}</div>
          </button>
        ))}
      </div>
      {source === "folder" ? (
        platform.capabilities.folderPicker ? (
          <NativeFolderField value={folder} onChange={setFolder} />
        ) : (
          <FolderBrowser value={folder} onChange={setFolder} />
        )
      ) : (
        <Input
          value={url}
          onChange={(e) => setUrl(e.target.value)}
          placeholder="https://github.com/owner/repo"
          className="font-mono text-[13px]"
          autoFocus
        />
      )}
      {valid && (
        <div className="card flex items-start gap-2.5 p-3.5">
          <Info className="mt-0.5 size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
          <p className="t-2xs ink3 leading-relaxed">
            Adding a project does not start a run. It only registers the repository; work starts
            when you send your first message.
          </p>
        </div>
      )}
      <div className="flex items-center justify-end gap-3">
        {pendingProjectId ? (
          <p role="status" className="text-sm text-muted-foreground">
            Waiting for the project list to refresh…
          </p>
        ) : null}
        <Button
          disabled={!valid || create.isPending || pendingProjectId !== null}
          data-testid="add-project-submit"
          onClick={() =>
            create.mutate(
              source === "folder"
                ? { type: "local", path: folder ?? "" }
                : { type: "clone", url: url.trim() },
            )
          }
        >
          {create.isPending ? (source === "clone" ? "Cloning…" : "Adding…") : submitLabel}
        </Button>
      </div>
    </div>
  );
}

export function AddProjectDialog() {
  const open = useUiStore((s) => s.addProjectOpen);
  const setOpen = useUiStore((s) => s.setAddProjectOpen);
  const navigate = useNavigate();
  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <DialogContent className="sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>Add a project</DialogTitle>
          <DialogDescription>
            GitHub repos get issues, PRs and evidence. Local folders work too.
          </DialogDescription>
        </DialogHeader>
        {open ? (
          <ProjectSourcePicker
            onCreated={(projectId) => {
              if (!useUiStore.getState().addProjectOpen) return;
              setOpen(false);
              // A new project's next step is a session: open its New session view.
              void navigate({ to: "/projects/$projectId/new", params: { projectId } });
            }}
          />
        ) : null}
        <DialogFooter className="hidden" />
      </DialogContent>
    </Dialog>
  );
}
