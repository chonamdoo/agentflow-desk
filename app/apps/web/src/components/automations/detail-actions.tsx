import type { AutomationListItem } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { Bot, Copy, FileCode2, Import, Trash2 } from "lucide-react";
import { toast } from "sonner";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useClient } from "@/lib/api";
import { automationKeys } from "@/lib/automations";
import { useI18n } from "@/lib/i18n";
import { TriageReportDialog } from "./triage-report-dialog";

export function OriginBadges({ item }: { item: AutomationListItem }) {
  const by = item.automation.createdBy;
  return (
    <>
      {item.readOnly && (
        <Tooltip>
          <TooltipTrigger asChild>
            <span className="chip t-3xs py-0.5 px-2" data-testid="from-file-badge">
              <FileCode2 className="size-3" /> From file
            </span>
          </TooltipTrigger>
          <TooltipContent className="font-mono">
            {item.path ?? "Built in"} · edit the file, or duplicate it to edit here
          </TooltipContent>
        </Tooltip>
      )}
      {by === "pm" && (
        <span className="chip t-3xs py-0.5 px-2">
          <Bot className="size-3" /> Created by the PM
        </span>
      )}
      {by === "import" && (
        <span className="chip t-3xs py-0.5 px-2">
          <Import className="size-3" /> Imported
        </span>
      )}
    </>
  );
}

/** Duplicate (or, for file automations, "Duplicate to edit") and delete. */
export function DetailActions({
  item,
  projectId,
}: {
  item: AutomationListItem;
  projectId: string;
}) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const a = item.automation;
  const open = (automationId: string) =>
    void navigate({
      to: "/projects/$projectId/automations/$automationId",
      params: { projectId, automationId },
    });
  const duplicate = useMutation({
    mutationFn: () =>
      client.automations.duplicate(a.id, a.target.type === "project" ? { projectId } : {}),
    onSuccess: (copy) => {
      void queryClient.invalidateQueries({ queryKey: automationKeys.all });
      toast.success(`${copy.automation.name} created, off`);
      open(copy.automation.id);
    },
    onError: (e) => toast.error("Couldn't duplicate", { description: e.message }),
  });
  const remove = useMutation({
    mutationFn: () => client.automations.remove(a.id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: automationKeys.all });
      toast.success(`${a.name} deleted`);
      void navigate({ to: "/projects/$projectId/automations", params: { projectId } });
    },
    onError: (e) => toast.error("Couldn't delete", { description: e.message }),
  });
  return (
    <>
      <TriageReportDialog projectId={projectId} />
      <Button
        size="sm"
        variant={item.readOnly ? "action" : "ghost"}
        className={item.readOnly ? "btn action sm" : "btn ghost sm"}
        onClick={() => duplicate.mutate()}
        disabled={duplicate.isPending}
      >
        <Copy /> {item.readOnly ? "Duplicate to edit" : "Duplicate"}
      </Button>
      {!item.readOnly && (
        <AlertDialog>
          <AlertDialogTrigger asChild>
            <Button size="icon-sm" variant="ghost" aria-label={`Delete ${a.name}`}>
              <Trash2 />
            </Button>
          </AlertDialogTrigger>
          <AlertDialogContent>
            <AlertDialogHeader>
              <AlertDialogTitle>Delete {a.name}?</AlertDialogTitle>
              <AlertDialogDescription>
                It stops running and disappears from every project. Its past runs and their sessions
                stay. Export it first if you may want it back.
              </AlertDialogDescription>
            </AlertDialogHeader>
            <AlertDialogFooter>
              <AlertDialogCancel>{t("ambient.cancel")}</AlertDialogCancel>
              <AlertDialogAction variant="destructive" onClick={() => remove.mutate()}>
                {t("common.delete")}
              </AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        </AlertDialog>
      )}
    </>
  );
}
