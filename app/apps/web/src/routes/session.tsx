import { type ForkOrigin, isEverydaySession } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import {
  ArrowRightLeft,
  GitFork,
  MessageSquareDashed,
  MessageSquareText,
  ScanSearch,
} from "lucide-react";
import { type ReactNode, useEffect } from "react";
import { EmptyState } from "@/components/common/bits";
import { useHomeProjectRequestController } from "@/components/orchestration/home-project-request-controller";
import {
  useWorkTaskSessionState,
  WorkTaskSessionBar,
  WorkTaskSessionDock,
} from "@/components/orchestration/pm-work-task-session";
import { RoleChat, roleDraftKey, useRoleSession } from "@/components/orchestration/role-chat";
import {
  PmSessionAboveComposer,
  usePmHasProposedSwarm,
} from "@/components/orchestration/swarm-approval";
import { MaterialDraftBanner, ProjectMaterialsPanel } from "@/components/project-materials-panel";
import { ThreadView } from "@/components/thread/thread-view";
import { forkOriginText, isHandoff, isReview, isSideChat } from "@/lib/fork-origin";
import { useI18n } from "@/lib/i18n";
import { pmWorkTasksKeys } from "@/lib/pm-work-tasks";
import { useFocusedTranscript, useSession, useSnapshot } from "@/lib/queries";
import { useLayoutStore } from "@/stores/layout";
import { useTranscriptsStore } from "@/stores/transcripts";

export const ORCHESTRATOR_TODO_DRAFT = "할 일을 정리해 주세요.\n마감일도 함께 적어 주세요.";

export function OrchestratorChatView({
  sessionId,
  focusItemId,
  headerEnd,
  hideHeader = false,
}: {
  sessionId?: string;
  focusItemId?: string;
  headerEnd?: ReactNode;
  hideHeader?: boolean;
}) {
  const { lang } = useI18n();
  const session = useRoleSession("orchestrator", null);
  const effectiveSessionId = sessionId ?? session?.id;
  const controller = useHomeProjectRequestController(
    effectiveSessionId ?? roleDraftKey("orchestrator", null),
  );
  const { data: snapshot } = useSnapshot();
  const project = snapshot?.projects.find((entry) => entry.id === controller.selectedProjectId);
  return (
    <RoleChat
      key={effectiveSessionId ?? "orchestrator-new"}
      kind="orchestrator"
      projectId={null}
      hideHeader={hideHeader}
      headerEnd={headerEnd}
      focusItemId={focusItemId}
      homeController={controller}
      pinnedBanner={
        controller.selectedMaterial || controller.materialBlocked ? (
          <MaterialDraftBanner
            lang={lang}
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
              lang={lang}
              isComposing={isComposing}
              selectedMaterial={controller.selectedMaterial}
              onSelectMaterial={controller.setSelectedMaterial}
              testIdPrefix="home-materials"
            />
          )}
        </>
      )}
    />
  );
}

function ForkedEmpty({ origin }: { origin: ForkOrigin }) {
  const sourceId = origin.sessionId;
  const source = useSession(sourceId);
  const { upTo } = forkOriginText(origin);
  if (isSideChat(origin)) {
    return (
      <EmptyState icon={<MessageSquareText />} title="곁대화" className="my-auto shrink-0">
        <Link
          to="/sessions/$sessionId"
          params={{ sessionId: sourceId }}
          className="font-medium text-foreground underline-offset-2 hover:underline"
        >
          {source ? (source.title ?? source.purpose) : "다른 대화"}
        </Link>
        에서 이어진 읽기 전용 곁대화예요. 원래 대화나 작업 공간을 바꾸지 않고 가볍게 물어볼 수
        있어요.
      </EmptyState>
    );
  }
  if (isReview(origin)) {
    return (
      <EmptyState icon={<ScanSearch />} title="검토 대화" className="my-auto shrink-0">
        <Link
          to="/sessions/$sessionId"
          params={{ sessionId: sourceId }}
          className="font-medium text-foreground underline-offset-2 hover:underline"
        >
          {source ? (source.title ?? source.purpose) : "다른 대화"}
        </Link>
        의 변경 사항을 별도 워크트리에서 읽기 전용으로 검토해요. 워크트리가 준비되면 Nara가 첫
        메시지로 검토 요약을 보내요. 원래 대화는 바뀌지 않아요.
      </EmptyState>
    );
  }
  if (isHandoff(origin)) {
    return (
      <EmptyState icon={<ArrowRightLeft />} title="이어받은 대화" className="my-auto shrink-0">
        <Link
          to="/sessions/$sessionId"
          params={{ sessionId: sourceId }}
          className="font-medium text-foreground underline-offset-2 hover:underline"
        >
          {source ? (source.title ?? source.purpose) : "다른 대화"}
        </Link>
        의 지금까지 코드를 별도 워크트리와 브랜치에서 이어가요. 워크트리가 준비되면 Nara가 첫
        메시지로 작업 요약을 보내요. 원래 대화는 바뀌지 않아요.
      </EmptyState>
    );
  }
  return (
    <EmptyState icon={<GitFork />} title="갈래 대화" className="my-auto shrink-0">
      <Link
        to="/sessions/$sessionId"
        params={{ sessionId: sourceId }}
        className="font-medium text-foreground underline-offset-2 hover:underline"
      >
        {source ? (source.title ?? source.purpose) : "다른 대화"}
      </Link>
      에서 갈라져 나왔어요. 에이전트가 {upTo} 대화와 코드를 별도 워크트리와 브랜치에 갖고 있어요.
      메시지를 보내 이어가세요. 원래 대화는 바뀌지 않아요.
    </EmptyState>
  );
}

/**
 * Any agent or PM session; `focusItemId` opens the transcript at that item, and `focusThread`
 * (a search hit inside a subagent's thread) also opens that thread beside it at the item.
 */
export function SessionPage({
  sessionId,
  focusItemId,
  focusThread,
}: {
  sessionId: string;
  focusItemId?: string;
  focusThread?: { threadId: string; itemId: string };
}) {
  const { t } = useI18n();
  const queryClient = useQueryClient();
  const session = useSession(sessionId);
  const workTaskState = useWorkTaskSessionState(session);
  const forkedFrom = session?.forkedFrom;
  const everyday = session ? isEverydaySession(session) : false;
  const openChildThread = useLayoutStore((s) => s.openChildThread);
  const setActiveSession = useTranscriptsStore((s) => s.setActiveSession);
  const focused = useFocusedTranscript(sessionId, focusThread ? undefined : focusItemId);
  const liveChildThreadId = useTranscriptsStore((s) => {
    if (focusThread || !focusItemId) return undefined;
    const transcript = s.byId[sessionId];
    const threadId = transcript?.items[focusItemId]?.threadId;
    return threadId !== transcript?.rootThreadId ? threadId : undefined;
  });
  const focusedThreadId = focusItemId ? focused?.items[focusItemId]?.threadId : undefined;
  const childThreadId =
    focusThread?.threadId ??
    (focusedThreadId !== focused?.rootThreadId ? focusedThreadId : undefined) ??
    liveChildThreadId;
  const childItemId = focusThread?.itemId ?? focusItemId;
  useEffect(() => {
    setActiveSession(sessionId);
    if (childThreadId && childItemId) openChildThread(sessionId, childThreadId, childItemId);
  }, [sessionId, childThreadId, childItemId, openChildThread, setActiveSession]);
  const orchestrator = useRoleSession("orchestrator", null);
  const hasProposedSwarm = usePmHasProposedSwarm(session);
  const empty = forkedFrom ? (
    <ForkedEmpty origin={forkedFrom} />
  ) : (
    <EmptyState
      icon={<MessageSquareDashed />}
      title={t("session.empty.title")}
      className="my-auto shrink-0"
    >
      {t(everyday ? "session.empty.everyday" : "session.empty.agent")}
    </EmptyState>
  );
  if (session?.role === "orchestrator" && orchestrator?.id === sessionId) {
    return <OrchestratorChatView key={sessionId} sessionId={sessionId} focusItemId={focusItemId} />;
  }
  const workTaskAccess = workTaskState.access;
  const workTaskParentId = workTaskState.parentSessionId;
  return (
    <ThreadView
      key={sessionId}
      sessionId={sessionId}
      focusItemId={focusItemId}
      suppressFollowups={hasProposedSwarm}
      belowHeader={
        workTaskState.isWorkTask && session ? (
          <WorkTaskSessionBar session={session} state={workTaskState} />
        ) : undefined
      }
      aboveComposer={
        workTaskState.isWorkTask && session ? (
          <WorkTaskSessionDock session={session} state={workTaskState} />
        ) : session?.role === "pm" ? (
          <PmSessionAboveComposer session={session} />
        ) : undefined
      }
      composerReadOnlyNotice={workTaskState.isWorkTask ? workTaskAccess?.readOnlyNotice : undefined}
      composerPlaceholder={
        workTaskState.isWorkTask && workTaskAccess?.verifiedTask
          ? `${workTaskAccess.verifiedTask.title} 담당에게 메시지`
          : undefined
      }
      checkInterceptSend={
        workTaskState.isWorkTask
          ? (input) => {
              if (!workTaskAccess?.canSend) {
                return {
                  kind: "blocked",
                  targetLabel: "작업 세션",
                  content: input.text ?? "",
                  message:
                    workTaskAccess?.inlineBlockMessage ??
                    "작업 상태를 확인하는 중이에요. 잠시 후 다시 보내 주세요.",
                };
              }
              return { kind: "none" };
            }
          : undefined
      }
      onSendSuccess={
        workTaskState.isWorkTask && workTaskParentId
          ? () => {
              void queryClient.invalidateQueries({
                queryKey: pmWorkTasksKeys.all(workTaskParentId),
              });
            }
          : undefined
      }
      empty={empty}
    />
  );
}
