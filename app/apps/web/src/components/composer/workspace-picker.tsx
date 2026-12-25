import { Check, FolderOpen } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { useI18n } from "@/lib/i18n";
import { TRIGGER_CLASS } from "./model-picker/trigger";

export function WorkspacePicker({ path }: { path: string }) {
  const { t } = useI18n();
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          variant="ghost"
          size="sm"
          className={TRIGGER_CLASS}
          aria-label={t("composer.workspaceFallback")}
        >
          <FolderOpen className="size-3.5" />
          <span className="sr-only">{t("newSession.projectFolder")}</span>
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="w-80" data-testid="workspace-menu">
        <DropdownMenuLabel className="text-2xs">{t("newSession.workspaceTitle")}</DropdownMenuLabel>
        <DropdownMenuItem className="items-start py-1.5">
          <FolderOpen className="mt-0.5 size-4" />
          <span className="min-w-0 flex-1">
            <span className="block text-[length:var(--t-ui)]">{t("newSession.projectFolder")}</span>
            <span className="block break-all text-2xs text-muted-foreground">{path}</span>
          </span>
          <Check className="mt-0.5 size-3.5" />
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
