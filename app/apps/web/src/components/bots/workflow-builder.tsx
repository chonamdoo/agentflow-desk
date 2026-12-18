import { useEffect, useEffectEvent, useRef, useState } from "react";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useOptionalSnapshotData } from "@/lib/queries";
import { onLiveEvent } from "@/lib/realtime";
import {
  AF_BTN_ACTION,
  AF_BTN_DANGER,
  AF_BTN_SECONDARY,
  AF_INPUT_CLASS,
  ToneBadge,
  toneSurfaceStyle,
} from "./bot-design-tokens";
import {
  cancelBotWorkflowRun,
  completeBotWorkflowHandoff,
  createBotWorkflowDefinition,
  deleteBotWorkflowDefinition,
  getBotWorkflowRunSteps,
  listBotWorkflowDefinitions,
  listBotWorkflowRuns,
  patchBotWorkflowDefinition,
  runBotWorkflowDefinition,
  type WorkflowDefinitionRecordWeb,
  type WorkflowHandoffWeb,
  type WorkflowRunRecordWeb,
  type WorkflowStepExecutionWeb,
  type WorkflowStepWeb,
  type WorkflowTriggerWeb,
} from "./bot-templates-api";

export interface WorkflowBuilderProps {
  readonly botId: string;
  readonly estopActive?: boolean;
  readonly bootHold?: boolean;
  readonly availableSkills?: ReadonlyArray<{ readonly skillId: string; readonly name: string }>;
  readonly onDefinitionsChanged?: (workflows: readonly WorkflowDefinitionRecordWeb[]) => void;
}

const STEP_KIND_OPTIONS: ReadonlyArray<{
  readonly kind: WorkflowStepWeb["kind"];
  readonly label: string;
}> = [
  { kind: "check", label: "사전 확인 (check)" },
  { kind: "file", label: "파일 읽기/쓰기 (file)" },
  { kind: "tabular_query", label: "표 데이터 조회 (tabular_query)" },
  { kind: "connector_read", label: "커넥터 조회 (connector_read)" },
  { kind: "decide_rule", label: "분기 규칙 (decide_rule)" },
  { kind: "code", label: "코드 실행 (code)" },
  { kind: "ai", label: "AI 단계 (ai)" },
  { kind: "review", label: "검토 (review)" },
  { kind: "ask_owner", label: "사람에게 묻기 (ask_owner)" },
  { kind: "delegate_af", label: "코드 작업 맡기기 (delegate_af)" },
];

const HANDOFF_STEP_KINDS: ReadonlySet<WorkflowStepWeb["kind"]> = new Set([
  "ai",
  "review",
  "delegate_af",
]);

function createDefaultStep(kind: WorkflowStepWeb["kind"], index: number): WorkflowStepWeb {
  const stepName = `${kind}_${index + 1}`;
  switch (kind) {
    case "check":
      return {
        kind: "check",
        stepName,
        predicate: { stateKey: "ready", op: "equals", expected: true },
        outputKey: `check_${index + 1}`,
      };
    case "file":
      return {
        kind: "file",
        stepName,
        relPath: "notes/summary.md",
        mode: "read",
        outputKey: `file_${index + 1}`,
      };
    case "tabular_query":
      return {
        kind: "tabular_query",
        stepName,
        inputFormat: "csv",
        sourceStateKey: "tableData",
        sql: "SELECT COUNT(*) AS cnt FROM input",
        outputKey: `query_${index + 1}`,
      };
    case "connector_read":
      return {
        kind: "connector_read",
        stepName,
        connectorId: "github",
        operation: "list_issues",
        params: {},
        outputKey: `conn_${index + 1}`,
      };
    case "decide_rule":
      return {
        kind: "decide_rule",
        stepName,
        predicate: { stateKey: "ready", op: "equals", expected: true },
        thenNextIndex: index + 2,
        elseNextIndex: index + 2,
      };
    case "code":
      return {
        kind: "code",
        stepName,
        command: "jq",
        args: ["."],
        scratchSubdir: "scratch",
        outputKey: `code_${index + 1}`,
      };
    case "ai":
      return {
        kind: "ai",
        stepName,
        goalPrompt: "입력 자료를 요약해 주세요.",
        inputStateKeys: [],
        outputKey: `ai_${index + 1}`,
      };
    case "review":
      return {
        kind: "review",
        stepName,
        goalPrompt: "산출물이 기준에 맞는지 검토해 주세요.",
        inputStateKeys: [],
        outputKey: `review_${index + 1}`,
        approvalLabel: "승인/거절 필요",
      };
    case "ask_owner":
      return {
        kind: "ask_owner",
        stepName,
        question: "다음 단계로 진행할까요?",
        inputStateKeys: [],
        outputKey: `owner_${index + 1}`,
        approvalLabel: "승인/거절 필요",
      };
    case "delegate_af":
      return {
        kind: "delegate_af",
        stepName,
        repoId: "default-repo",
        taskSummary: "검증된 수정 사항을 코딩 작업으로 맡깁니다.",
        inputStateKeys: [],
        outputKey: `af_${index + 1}`,
        approvalLabel: "run.done 완료 검증",
      };
  }
}

const openPanels = new Set<{ readonly botId: string; readonly reload: () => Promise<void> }>();

const reloadOpenPanels = (botId: string) =>
  Promise.all([...openPanels].filter((panel) => panel.botId === botId).map((p) => p.reload()));

export function WorkflowBuilder(props: WorkflowBuilderProps) {
  return <SingleBotWorkflowBuilder key={props.botId} {...props} />;
}

function SingleBotWorkflowBuilder({
  botId,
  estopActive = false,
  bootHold = false,
  availableSkills = [],
  onDefinitionsChanged,
}: WorkflowBuilderProps) {
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const handoffStepsAvailable = isCapabilityAvailable(capabilities, "bots.workflow_handoff_steps");
  const triggersSkillsAvailable = isCapabilityAvailable(
    capabilities,
    "bots.workflow_triggers_skills",
  );
  const visibleStepKindOptions = handoffStepsAvailable
    ? STEP_KIND_OPTIONS
    : STEP_KIND_OPTIONS.filter((opt) => !HANDOFF_STEP_KINDS.has(opt.kind));
  const [definitions, setDefinitions] = useState<WorkflowDefinitionRecordWeb[]>([]);
  const [runs, setRuns] = useState<WorkflowRunRecordWeb[]>([]);
  const [creating, setCreating] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [nameDraft, setNameDraft] = useState("");
  const [descDraft, setDescDraft] = useState("");
  const [triggerType, setTriggerType] = useState<WorkflowTriggerWeb["type"]>("manual");
  const [triggerCron, setTriggerCron] = useState("0 9 * * 1-5");
  const [selectedSkills, setSelectedSkills] = useState<string[]>([]);
  const [stepsDraft, setStepsDraft] = useState<WorkflowStepWeb[]>([
    createDefaultStep("check", 0),
    createDefaultStep("ask_owner", 1),
  ]);
  const [newStepKind, setNewStepKind] = useState<WorkflowStepWeb["kind"]>(
    handoffStepsAvailable ? "ai" : "check",
  );
  const activeStepKind = visibleStepKindOptions.some((opt) => opt.kind === newStepKind)
    ? newStepKind
    : (visibleStepKindOptions[0]?.kind ?? "check");
  const [dryRunSummary, setDryRunSummary] = useState<string | null>(null);
  const [inspectedRunId, setInspectedRunId] = useState<string | null>(null);
  const [inspectedSteps, setInspectedSteps] = useState<readonly WorkflowStepExecutionWeb[]>([]);
  const [inspectedHandoffs, setInspectedHandoffs] = useState<readonly WorkflowHandoffWeb[]>([]);
  const [busy, setBusy] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const blockedByGuard = estopActive || bootHold;

  const mounted = useRef(false);
  const startedLoad = useRef(0);
  const appliedLoad = useRef(0);
  const [loadFailed, setLoadFailed] = useState(false);
  const reload = async () => {
    const load = ++startedLoad.current;
    try {
      const [defs, runList] = await Promise.all([
        listBotWorkflowDefinitions(botId),
        listBotWorkflowRuns(botId),
      ]);
      if (!mounted.current || load < appliedLoad.current) return;
      appliedLoad.current = load;
      const nextDefs = Array.isArray(defs) ? defs : [];
      const nextRuns = Array.isArray(runList) ? runList : [];
      setDefinitions(nextDefs);
      setRuns(nextRuns);
      if (load === startedLoad.current) setLoadFailed(false);
      onDefinitionsChanged?.(nextDefs);
    } catch {
      if (load === startedLoad.current) setLoadFailed(true);
    }
  };
  const loadFirst = useEffectEvent(() => {
    onDefinitionsChanged?.([]);
    void reload();
  });
  const reloadHere = useEffectEvent(() => reload());

  useEffect(() => {
    mounted.current = true;
    loadFirst();
    const panel = { botId, reload: () => reloadHere() };
    openPanels.add(panel);
    const stopListening = onLiveEvent((event) => {
      if (event.type !== "schedule.updated") return;
      if (event.payload.botId === botId && event.payload.runId) void reloadHere();
    });
    return () => {
      mounted.current = false;
      openPanels.delete(panel);
      stopListening();
    };
  }, [botId]);
  const shownError =
    errorMsg ??
    (loadFailed ? "워크플로우를 새로 불러오지 못했습니다. 패널을 다시 열어 주세요." : null);

  const openCreator = () => {
    setEditingId(null);
    setCreating(true);
    setNameDraft("");
    setDescDraft("");
    setTriggerType("manual");
    setTriggerCron("0 9 * * 1-5");
    setSelectedSkills([]);
    setStepsDraft([createDefaultStep("check", 0), createDefaultStep("ask_owner", 1)]);
    setErrorMsg(null);
  };

  const openEditor = (def: WorkflowDefinitionRecordWeb) => {
    setCreating(false);
    setEditingId(def.workflowId);
    setNameDraft(def.name);
    setDescDraft(def.description);
    setTriggerType(def.trigger.type);
    setTriggerCron(def.trigger.cron ?? "0 9 * * 1-5");
    setSelectedSkills([...def.skillIds]);
    setStepsDraft([...def.definition.steps]);
    setErrorMsg(null);
  };

  const buildTrigger = (): WorkflowTriggerWeb => {
    if (triggerType === "schedule") {
      return { type: "schedule", cron: triggerCron.trim() || "0 9 * * 1-5" };
    }
    if (triggerType === "watch") return { type: "watch", watchId: "default-watch" };
    if (triggerType === "event") return { type: "event", event: "pr.opened" };
    return { type: "manual" };
  };

  const handleSave = async () => {
    if (!nameDraft.trim()) {
      setErrorMsg("워크플로우 이름을 입력해 주세요.");
      return;
    }
    if (stepsDraft.length === 0) {
      setErrorMsg("최소 1개 이상의 단계를 추가해 주세요.");
      return;
    }
    setBusy(true);
    setErrorMsg(null);
    try {
      if (editingId) {
        await patchBotWorkflowDefinition(botId, editingId, {
          name: nameDraft.trim(),
          description: descDraft.trim(),
          trigger: buildTrigger(),
          skillIds: selectedSkills,
          steps: stepsDraft,
        });
      } else {
        await createBotWorkflowDefinition(botId, {
          name: nameDraft.trim(),
          description: descDraft.trim(),
          enabled: false,
          trigger: buildTrigger(),
          skillIds: selectedSkills,
          steps: stepsDraft,
        });
      }
      setCreating(false);
      setEditingId(null);
      await reloadOpenPanels(botId);
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : "워크플로우 저장에 실패했습니다.");
    } finally {
      setBusy(false);
    }
  };

  const handleDelete = async (workflowId: string) => {
    setBusy(true);
    setErrorMsg(null);
    try {
      await deleteBotWorkflowDefinition(botId, workflowId);
      await reloadOpenPanels(botId);
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : "워크플로우 삭제에 실패했습니다.");
    } finally {
      setBusy(false);
    }
  };

  const handleDryRun = async (workflowId: string) => {
    setBusy(true);
    setErrorMsg(null);
    try {
      const res = await runBotWorkflowDefinition(botId, workflowId, { dryRun: true });
      if ("dryRun" in res && res.dryRun) {
        const approvals = res.stepsPlanned.filter((s) => s.requiresApproval).length;
        setDryRunSummary(
          `안전 테스트 완료 · 총 ${res.stepsPlanned.length}단계 (승인 경계 ${approvals}곳)`,
        );
      }
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : "안전 테스트 실행에 실패했습니다.");
    } finally {
      setBusy(false);
    }
  };

  const handleRun = async (workflowId: string) => {
    setBusy(true);
    setErrorMsg(null);
    try {
      const res = await runBotWorkflowDefinition(botId, workflowId, {
        initialState: { ready: true },
      });
      await reloadOpenPanels(botId);
      if ("workflowRun" in res) {
        await inspectRun(res.workflowRun.workflowRunId);
      }
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : "워크플로우 실행에 실패했습니다.");
    } finally {
      setBusy(false);
    }
  };

  const inspectRun = async (runId: string) => {
    try {
      const details = await getBotWorkflowRunSteps(runId);
      setInspectedRunId(runId);
      setInspectedSteps(details.steps);
      setInspectedHandoffs(details.handoffs);
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : "단계 기록을 불러오지 못했습니다.");
    }
  };

  const handleHandoffDecision = async (runId: string, handoffId: string, approved: boolean) => {
    setBusy(true);
    setErrorMsg(null);
    try {
      await completeBotWorkflowHandoff(runId, handoffId, { approved });
      await reloadOpenPanels(botId);
      await inspectRun(runId);
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : "승인 처리에 실패했습니다.");
    } finally {
      setBusy(false);
    }
  };

  const moveStep = (index: number, delta: -1 | 1) => {
    const nextIdx = index + delta;
    if (nextIdx < 0 || nextIdx >= stepsDraft.length) return;
    setStepsDraft((prev) => {
      const copy = [...prev];
      const item = copy[index];
      if (!item) return prev;
      copy.splice(index, 1);
      copy.splice(nextIdx, 0, item);
      return copy;
    });
  };

  const updateStepField = (index: number, key: string, value: string) => {
    setStepsDraft((prev) =>
      prev.map((step, i) => (i === index ? { ...step, [key]: value } : step)),
    );
  };

  const toggleSkill = (skillId: string) => {
    setSelectedSkills((prev) =>
      prev.includes(skillId) ? prev.filter((id) => id !== skillId) : [...prev, skillId],
    );
  };

  return (
    <div data-testid="workflow-builder" className="flex flex-col gap-2.5 text-xs">
      <div className="flex items-center justify-between gap-2">
        <span className="text-[11px] font-semibold text-muted-foreground">
          다단계 워크플로우 ({definitions.length})
        </span>
        <button
          type="button"
          data-testid="workflow-create-btn"
          onClick={openCreator}
          className={`${AF_BTN_ACTION} px-2.5 py-1 text-[11px]`}
        >
          + 새 워크플로우
        </button>
      </div>

      {bootHold ? (
        <div
          data-testid="workflow-boothold-banner"
          style={toneSurfaceStyle("needs")}
          className="rounded-[10px] px-3 py-2 text-[11px] text-[var(--needs,var(--status-waiting))]"
        >
          재개 대기(boot-hold) 중이라 워크플로우 실행이 잠겨 있습니다.
        </div>
      ) : estopActive ? (
        <div
          data-testid="workflow-estop-banner"
          style={toneSurfaceStyle("refusal")}
          className="rounded-[10px] px-3 py-2 text-[11px] text-[var(--refusal)]"
        >
          전체 봇 멈춤이 켜져 있어 워크플로우를 실행할 수 없습니다.
        </div>
      ) : null}

      {shownError ? (
        <div
          role="alert"
          style={toneSurfaceStyle("failed")}
          className="rounded-[10px] px-3 py-2 text-[11px] text-[var(--failed,var(--status-failed))]"
        >
          {shownError}
        </div>
      ) : null}

      {dryRunSummary ? (
        <div
          data-testid="workflow-dry-run-banner"
          style={toneSurfaceStyle("needs")}
          className="rounded-[10px] px-3 py-2 text-[11px] text-foreground"
        >
          {dryRunSummary}
        </div>
      ) : null}

      {creating || editingId ? (
        <div
          data-testid="workflow-editor-panel"
          className="flex flex-col gap-2 rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-3"
        >
          <div className="font-semibold text-foreground">
            {editingId ? "워크플로우 편집" : "새 워크플로우 만들기"}
          </div>
          <label className="flex flex-col gap-1">
            <span className="font-semibold text-muted-foreground">이름</span>
            <input
              type="text"
              data-testid="workflow-name-input"
              value={nameDraft}
              onChange={(e) => setNameDraft(e.target.value)}
              placeholder="예: PR 검토 후 승인 요청"
              className={AF_INPUT_CLASS}
            />
          </label>
          <label className="flex flex-col gap-1">
            <span className="font-semibold text-muted-foreground">설명</span>
            <input
              type="text"
              value={descDraft}
              onChange={(e) => setDescDraft(e.target.value)}
              placeholder="무엇을 자동화하는지 간단히 적어 주세요"
              className={AF_INPUT_CLASS}
            />
          </label>
          {triggersSkillsAvailable ? (
            <div data-testid="workflow-trigger-section" className="grid grid-cols-2 gap-2">
              <label className="flex flex-col gap-1">
                <span className="font-semibold text-muted-foreground">시작 트리거</span>
                <select
                  value={triggerType}
                  onChange={(e) => setTriggerType(e.target.value as WorkflowTriggerWeb["type"])}
                  className={AF_INPUT_CLASS}
                >
                  <option value="manual">직접 실행</option>
                  <option value="schedule">예약 (Cron)</option>
                  <option value="watch">감시 변경 시</option>
                  <option value="event">이벤트 발생 시</option>
                </select>
              </label>
              {triggerType === "schedule" ? (
                <label className="flex flex-col gap-1">
                  <span className="font-semibold text-muted-foreground">Cron</span>
                  <input
                    type="text"
                    value={triggerCron}
                    onChange={(e) => setTriggerCron(e.target.value)}
                    className={`${AF_INPUT_CLASS} font-mono`}
                  />
                </label>
              ) : (
                <div />
              )}
            </div>
          ) : null}

          {triggersSkillsAvailable && availableSkills.length > 0 ? (
            <div data-testid="workflow-skills-section" className="flex flex-col gap-1">
              <span className="font-semibold text-muted-foreground">연결 스킬</span>
              <div className="flex flex-wrap gap-1">
                {availableSkills.map((sk) => {
                  const active = selectedSkills.includes(sk.skillId);
                  return (
                    <button
                      key={sk.skillId}
                      type="button"
                      onClick={() => toggleSkill(sk.skillId)}
                      className={`${active ? AF_BTN_ACTION : AF_BTN_SECONDARY} px-2 py-0.5 text-[11px]`}
                    >
                      {sk.name}
                    </button>
                  );
                })}
              </div>
            </div>
          ) : null}

          <div className="flex flex-col gap-1.5 border-t border-[var(--line,var(--border))] pt-2">
            <span className="font-semibold text-muted-foreground">
              단계 목록 ({stepsDraft.length})
            </span>
            {(() => {
              const seenNames = new Map<string, number>();
              return stepsDraft.map((step, idx) => {
                const count = (seenNames.get(step.stepName) ?? 0) + 1;
                seenNames.set(step.stepName, count);
                const stepKey = count === 1 ? step.stepName : `${step.stepName}#${count}`;
                const needsApproval =
                  step.kind === "ask_owner" ||
                  step.kind === "review" ||
                  step.kind === "delegate_af";
                return (
                  <div
                    key={stepKey}
                    data-testid={`workflow-step-${idx}`}
                    className="flex flex-col gap-1.5 rounded-[9px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-2"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex items-center gap-1.5">
                        <span className="font-mono text-[10.5px] text-muted-foreground">
                          #{idx + 1}
                        </span>
                        <span className="font-semibold text-foreground">{step.kind}</span>
                        {needsApproval ? (
                          <ToneBadge tone="needs" glyph="alert">
                            {step.kind === "delegate_af" ? "run.done 검증" : "승인/거절"}
                          </ToneBadge>
                        ) : null}
                      </div>
                      <div className="flex gap-1">
                        <button
                          type="button"
                          onClick={() => moveStep(idx, -1)}
                          disabled={idx === 0}
                          className={`${AF_BTN_SECONDARY} px-1.5 py-0.5 text-[10px]`}
                        >
                          위
                        </button>
                        <button
                          type="button"
                          onClick={() => moveStep(idx, 1)}
                          disabled={idx === stepsDraft.length - 1}
                          className={`${AF_BTN_SECONDARY} px-1.5 py-0.5 text-[10px]`}
                        >
                          아래
                        </button>
                        <button
                          type="button"
                          onClick={() => setStepsDraft((prev) => prev.filter((_, i) => i !== idx))}
                          className={`${AF_BTN_DANGER} px-1.5 py-0.5 text-[10px]`}
                        >
                          제거
                        </button>
                      </div>
                    </div>
                    <input
                      type="text"
                      value={step.stepName}
                      onChange={(e) => updateStepField(idx, "stepName", e.target.value)}
                      placeholder="단계 식별자"
                      className={`${AF_INPUT_CLASS} font-mono`}
                    />
                    {step.kind === "ask_owner" ? (
                      <input
                        type="text"
                        value={String(step.question ?? "")}
                        onChange={(e) => updateStepField(idx, "question", e.target.value)}
                        placeholder="사용자에게 물어볼 질문"
                        className={AF_INPUT_CLASS}
                      />
                    ) : step.kind === "ai" || step.kind === "review" ? (
                      <input
                        type="text"
                        value={String(step.goalPrompt ?? "")}
                        onChange={(e) => updateStepField(idx, "goalPrompt", e.target.value)}
                        placeholder="단계 지침"
                        className={AF_INPUT_CLASS}
                      />
                    ) : step.kind === "delegate_af" ? (
                      <input
                        type="text"
                        value={String(step.taskSummary ?? "")}
                        onChange={(e) => updateStepField(idx, "taskSummary", e.target.value)}
                        placeholder="코딩 작업 요약"
                        className={AF_INPUT_CLASS}
                      />
                    ) : null}
                  </div>
                );
              });
            })()}

            <div className="flex items-center gap-1.5">
              <select
                data-testid="workflow-add-step-kind"
                value={activeStepKind}
                onChange={(e) => setNewStepKind(e.target.value as WorkflowStepWeb["kind"])}
                className={`${AF_INPUT_CLASS} flex-1`}
              >
                {visibleStepKindOptions.map((opt) => (
                  <option key={opt.kind} value={opt.kind}>
                    {opt.label}
                  </option>
                ))}
              </select>
              <button
                type="button"
                data-testid="workflow-add-step-btn"
                onClick={() =>
                  setStepsDraft((prev) => [...prev, createDefaultStep(activeStepKind, prev.length)])
                }
                className={`${AF_BTN_SECONDARY} px-2.5 py-1 text-[11px]`}
              >
                단계 추가
              </button>
            </div>
          </div>

          <div className="flex justify-end gap-1.5 pt-1">
            <button
              type="button"
              onClick={() => {
                setCreating(false);
                setEditingId(null);
              }}
              className={`${AF_BTN_SECONDARY} px-2.5 py-1 text-[11px]`}
            >
              취소
            </button>
            <button
              type="button"
              data-testid="workflow-save-btn"
              disabled={busy}
              onClick={() => void handleSave()}
              className={`${AF_BTN_ACTION} px-2.5 py-1 text-[11px]`}
            >
              저장
            </button>
          </div>
        </div>
      ) : null}

      {definitions.length === 0 && !creating ? (
        <div className="rounded-[12px] border border-dashed border-[var(--line,var(--border))] px-3 py-4 text-center text-xs text-muted-foreground">
          저장된 다단계 워크플로우가 없습니다.
        </div>
      ) : (
        definitions.map((def) => (
          <div
            key={def.workflowId}
            data-testid={`workflow-card-${def.workflowId}`}
            className="flex flex-col gap-2 rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-3"
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="min-w-[min(100%,11rem)] max-w-full flex-1">
                <div className="flex min-w-0 items-center gap-2">
                  <span
                    data-testid={`workflow-name-${def.workflowId}`}
                    className="min-w-0 truncate font-semibold text-foreground"
                  >
                    {def.name}
                  </span>
                  <ToneBadge tone={def.enabled ? "done" : "refusal"}>
                    {def.enabled ? "활성" : "멈춤"}
                  </ToneBadge>
                </div>
                <p className="mt-0.5 text-[11px] text-muted-foreground">
                  {def.definition.steps.length}단계 · v{def.version}
                  {triggersSkillsAvailable ? ` · ${def.trigger.type}` : ""}
                </p>
              </div>
              <div className="flex flex-wrap gap-1">
                <button
                  type="button"
                  data-testid={`workflow-dry-run-${def.workflowId}`}
                  disabled={busy}
                  onClick={() => void handleDryRun(def.workflowId)}
                  className={`${AF_BTN_SECONDARY} px-2 py-1 text-[11px]`}
                >
                  안전 테스트
                </button>
                <button
                  type="button"
                  data-testid={`workflow-run-${def.workflowId}`}
                  disabled={busy || blockedByGuard}
                  onClick={() => void handleRun(def.workflowId)}
                  className={`${AF_BTN_ACTION} px-2 py-1 text-[11px]`}
                >
                  실행하기
                </button>
                <button
                  type="button"
                  onClick={() => openEditor(def)}
                  className={`${AF_BTN_SECONDARY} px-2 py-1 text-[11px]`}
                >
                  편집
                </button>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handleDelete(def.workflowId)}
                  className={`${AF_BTN_DANGER} px-2 py-1 text-[11px]`}
                >
                  삭제
                </button>
              </div>
            </div>
          </div>
        ))
      )}

      {runs.length > 0 ? (
        <div className="flex flex-col gap-1.5 rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-2.5">
          <div className="text-[11px] font-semibold text-muted-foreground">최근 실행</div>
          {runs.slice(0, 5).map((run) => (
            <div
              key={run.workflowRunId}
              className="flex items-center justify-between gap-2 text-[11px]"
            >
              <span className="truncate font-mono text-foreground">
                {run.workflowId} ({run.completedSteps}/{run.stepCount})
              </span>
              <div className="flex items-center gap-1.5">
                <ToneBadge
                  tone={
                    run.status === "SUCCEEDED"
                      ? "done"
                      : run.status === "WAITING_HANDOFF" || run.status === "NEEDS_YOU"
                        ? "needs"
                        : run.status === "FAILED"
                          ? "failed"
                          : "running"
                  }
                >
                  {run.status}
                </ToneBadge>
                <button
                  type="button"
                  onClick={() => void inspectRun(run.workflowRunId)}
                  className={`${AF_BTN_SECONDARY} px-1.5 py-0.5 text-[10px]`}
                >
                  단계 보기
                </button>
              </div>
            </div>
          ))}
        </div>
      ) : null}

      {inspectedRunId ? (
        <div
          data-testid="workflow-run-inspector"
          className="flex flex-col gap-2 rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-2.5 text-[11px]"
        >
          <div className="flex items-center justify-between">
            <span className="font-mono font-semibold text-foreground">{inspectedRunId}</span>
            <button
              type="button"
              onClick={() =>
                void cancelBotWorkflowRun(inspectedRunId).then(() => reloadOpenPanels(botId))
              }
              className={`${AF_BTN_DANGER} px-2 py-0.5 text-[10px]`}
            >
              실행 중단
            </button>
          </div>
          {inspectedSteps.map((s) => (
            <div
              key={`${s.stepIndex}-${s.attempt}`}
              className="flex items-center justify-between gap-2 border-t border-[var(--line,var(--border))] pt-1"
            >
              <span className="font-mono">
                #{s.stepIndex + 1} {s.kind}
              </span>
              <ToneBadge
                tone={
                  s.status === "succeeded" ? "done" : s.status === "failed" ? "failed" : "needs"
                }
              >
                {s.status}
              </ToneBadge>
            </div>
          ))}
          {inspectedHandoffs
            .filter((h) => h.state === "dispatched" || h.state === "queued")
            .map((h) => (
              <div
                key={h.handoffId}
                className="flex items-center justify-between gap-2 rounded-[9px] bg-[var(--sunk,var(--panel))] p-2"
              >
                <span>확인 대기 ({h.kind})</span>
                <div className="flex gap-1.5">
                  <button
                    type="button"
                    data-testid={`handoff-approve-${h.handoffId}`}
                    onClick={() => void handleHandoffDecision(inspectedRunId, h.handoffId, true)}
                    className={`${AF_BTN_ACTION} px-2 py-0.5 text-[10.5px]`}
                  >
                    승인
                  </button>
                  <button
                    type="button"
                    data-testid={`handoff-reject-${h.handoffId}`}
                    onClick={() => void handleHandoffDecision(inspectedRunId, h.handoffId, false)}
                    className={`${AF_BTN_DANGER} px-2 py-0.5 text-[10.5px]`}
                  >
                    거절
                  </button>
                </div>
              </div>
            ))}
        </div>
      ) : null}
    </div>
  );
}
