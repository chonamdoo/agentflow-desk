import { ListChecks, PenLine } from "lucide-react";
import { useHomeProjectRequestController } from "@/components/orchestration/home-project-request-controller";
import { RoleChat, roleDraftKey, useRoleSession } from "@/components/orchestration/role-chat";
import { MaterialDraftBanner, ProjectMaterialsPanel } from "@/components/project-materials-panel";
import { SuggestionGrid } from "@/components/suggestion-grid";
import { useSnapshot } from "@/lib/queries";

export const TODO_DRAFT = "할 일을 정리해 주세요.\n마감일도 함께 적어 주세요.";

export function OrchestratorChat() {
  const session = useRoleSession("orchestrator", null);
  const controller = useHomeProjectRequestController(
    session?.id ?? roleDraftKey("orchestrator", null),
  );
  const { data: snapshot } = useSnapshot();
  const project = snapshot?.projects.find((entry) => entry.id === controller.selectedProjectId);
  return (
    <RoleChat
      kind="orchestrator"
      projectId={null}
      homeController={controller}
      pinnedBanner={
        controller.selectedMaterial || controller.materialBlocked ? (
          <MaterialDraftBanner
            lang="ko"
            material={controller.selectedMaterial}
            blocked={controller.materialBlocked}
            busy={controller.isBusy}
            refreshing={controller.refreshingMaterial}
            onUnlink={controller.unlinkMaterial}
            onRefresh={() => void controller.refreshMaterial()}
            testIdPrefix="home-material"
          />
        ) : undefined
      }
      empty={(draftKey, isComposing) => (
        <>
          {project && (
            <ProjectMaterialsPanel
              project={project}
              draftKey={draftKey}
              lang="ko"
              isComposing={isComposing}
              selectedMaterial={controller.selectedMaterial}
              onSelectMaterial={controller.setSelectedMaterial}
              testIdPrefix="home-materials"
            />
          )}
          <SuggestionGrid
            draftKey={draftKey}
            isComposing={isComposing}
            items={[
              { icon: PenLine, text: "글 다듬기", testId: "starter-writing" },
              { icon: ListChecks, text: "할 일 정리", draft: TODO_DRAFT, testId: "starter-todo" },
            ]}
          />
        </>
      )}
    />
  );
}
