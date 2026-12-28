import { Link, Navigate } from "@tanstack/react-router";
import { FolderPlus } from "lucide-react";
import { EmptyState } from "@/components/common/bits";
import { PanelLoading } from "@/components/common/lazy-component";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { lastConversationTarget } from "@/lib/last-conversation";
import { useSnapshot } from "@/lib/queries";
import { isSetupCompleted } from "@/lib/setup-compat";
import { useLayoutStore } from "@/stores/layout";
import { useUiStore } from "@/stores/ui";
import { PageHeader } from "./page-header";

export function LastConversationPage() {
  const { data } = useSnapshot();
  const { t } = useI18n();
  const last = useLayoutStore((s) => s.lastConversation);
  const addProject = useUiStore((s) => s.setAddProjectOpen);
  if (!data || !isSetupCompleted(data.settings)) return <PanelLoading />;
  const target = lastConversationTarget(data, last);
  if (target?.kind === "session") {
    return <Navigate to="/sessions/$sessionId" params={{ sessionId: target.sessionId }} replace />;
  }
  if (target) {
    return <Navigate to="/projects/$projectId" params={{ projectId: target.projectId }} replace />;
  }
  return (
    <div className="flex min-h-0 flex-1 flex-col" data-testid="first-project">
      <PageHeader title={t("nav.projects")} />
      <EmptyState
        icon={<FolderPlus />}
        title={t("firstProject.title")}
        className="flex-1"
        action={
          <div className="flex flex-wrap items-center justify-center gap-2">
            <Button size="lg" onClick={() => addProject(true)}>
              {t("nav.addProject")}
            </Button>
            <Button size="lg" variant="secondary" asChild>
              <Link to="/new" data-testid="first-project-new-chat">
                {t("firstProject.startChat")}
              </Link>
            </Button>
          </div>
        }
      >
        {t("firstProject.body")}
      </EmptyState>
    </div>
  );
}
