import { existsSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import {
  BOT_TEMPLATE_CATEGORIES,
  type BotTemplateGalleryCategory,
  type BotTemplateListingV1,
  BotTemplateListingV1Schema,
  type TemplateConnectorSlot,
} from "@codeden/contracts";
import {
  type ScenarioPackV1,
  ScenarioPackV1Schema,
  type ScenarioSkillPin,
  ScenarioSkillPinSchema,
} from "@codeden/contracts/bots";
import { parseSkillMarkdown } from "./skill-frontmatter";
import { scanSkillTreeOnDisk } from "./skill-tree-verify";

export const BUILTIN_SKILL_GIT_COMMIT = "6b0e1c70d64676c879d9b002313f567250259d45" as const;

export const BUILTIN_SKILL_EXPECTED_TREES = Object.freeze({
  "status-brief": {
    treeSha256: "b099f1570be47c7fc867da9d73f5598cff67d5d578a6f5178b2bf5620d291ed7",
    nameKo: "상태 브리핑",
  },
  "pr-review-checklist": {
    treeSha256: "717ab3506b4b99b4f8a4e8904a14215cbfdd28fe9ff33442faa3ac8a3943566a",
    nameKo: "PR 리뷰 체크리스트",
  },
  "bug-reproduction": {
    treeSha256: "a6a2acb02abf5c7a7a63ce307f9e6736048d76bc421b2d561d0a21b5ccb2e60b",
    nameKo: "버그 재현·원인 추적",
  },
  "dependency-upgrade": {
    treeSha256: "1ac2709145d87ff429a556b8ab30f96ef756b5e142ebd4962f4913614105806e",
    nameKo: "의존성 업데이트 점검",
  },
  "workspace-hygiene": {
    treeSha256: "284469dbce175c90f9d0edee94c8fe31f6905db5c9ca484852d0b0d38a62ff1b",
    nameKo: "워크스페이스 정리 점검",
  },
  "security-checklist": {
    treeSha256: "500ec2a9a141ceee5fcece69fbb86c1cf756d9f899d81e9dc9b205ef7752d3b9",
    nameKo: "보안 경계 점검",
  },
  "release-readiness": {
    treeSha256: "99ec4010b2cf8503d1e4ccb16326c9fc3e9437af00a79f1f2e353d381caf187c",
    nameKo: "릴리스 준비 점검",
  },
  "release-notes-style": {
    treeSha256: "6e94383ef580495e5fbf3952742af3695b9de024efc09f810ffb6d399eb48425",
    nameKo: "릴리스 노트 작성",
  },
  "ci-failure-triage": {
    treeSha256: "b9ab9d8ef187e92d5083dbf20f4b0bd6478d75ab390b59f23246b700b8030ef1",
    nameKo: "CI 실패 분류",
  },
  "deploy-watch-brief": {
    treeSha256: "e34800c5d0012e57ff4bb360d089934c02529d2c637c267570c86c0a30239fb7",
    nameKo: "배포 상태 모니터링",
  },
  "issue-triage": {
    treeSha256: "27044ca9b170f4739271424cd72367d89fae40b5371c8f3fb9eef3c3a4dee249",
    nameKo: "이슈·지원 우선순위 분류",
  },
  "feedback-themes": {
    treeSha256: "83bf369a5076ab153fb965ad70dd104bdb95e6fe3bc8084cd1bf67f6cc07964b",
    nameKo: "피드백 주제 요약",
  },
  "spec-format": {
    treeSha256: "759d0699ff5403fd4c266f7be7f5347c2d8e6371466e2811792e595dfae4ad5e",
    nameKo: "스펙 초안 구조화",
  },
  "docs-upkeep-audit": {
    treeSha256: "936e483bba88cfe16ab0132591c1bfb1ef2031327a4e4e1c1ebfc8dc53181a9e",
    nameKo: "문서·코드 정합성 점검",
  },
  "incident-timeline": {
    treeSha256: "5395116b2411c80586b410dcc987f7676525d86c1848cefde19f9633be148d7f",
    nameKo: "장애 타임라인 기록",
  },
  "reply-draft-queue": {
    treeSha256: "4fe59c00ff9495930bab4ba526d78c394bb23ec9414d03582fc8d619468cb5ce",
    nameKo: "답장 대기 초안 작성",
  },
  "email-digest-triage": {
    treeSha256: "1a889472dc819b7f37fe2ed5c77551513e19b02c0ef1ba3a83962ed0ca9b7e0b",
    nameKo: "이메일 핵심 요약",
  },
  "meeting-prep-brief": {
    treeSha256: "bd8c1c416bd8eb412d8832d395f1a5d5fc986fb3fdf26fc557018835f63dde67",
    nameKo: "미팅 사전 브리프",
  },
  "general-coordination": {
    treeSha256: "2f439d38573f6eafdeaf8283f62465481941e526b14714e5e673762ddfa671e5",
    nameKo: "범용 작업 조율",
  },
  "research-watch-brief": {
    treeSha256: "6af470108e96089ad7ed1bbe01c6e3b09e1789d11bd8f3ef56ab4ec6391ac927",
    nameKo: "리서치 워치 브리핑",
  },
  "content-studio-deck": {
    treeSha256: "21323805d11f23f94833a5f6bf7dc6e2e9fdfb0155f6748c0380f6d8fdcf45c9",
    nameKo: "콘텐츠 스튜디오 초안",
  },
  "inbox-read-draft": {
    treeSha256: "31fcd3bcc6844cdf8d234aa9d7a98f39558996dfb0b464edc8b718a9108e3c5b",
    nameKo: "받은편지함 읽기·초안",
  },
  "data-sandbox-reconcile": {
    treeSha256: "ddc0e9e27ad6c7196d6e2996f38834e68f761bd2fde199d912e13351e51a39ea",
    nameKo: "데이터 샌드박스 대조",
  },
  "coding-af-delegate": {
    treeSha256: "9ed58ed7a0bf0d5a95f303413f55a27d874f1a9235042c72ca47b0f8cf5c2276",
    nameKo: "af 코딩 위임 조율",
  },
  "tool-spec-draft": {
    treeSha256: "09c62fc6dc647ea15338628b09ee42833177a642fa7af6ccb0f809b987c848bd",
    nameKo: "HTTP 도구 명세 초안",
  },
  "routine-doctor-audit": {
    treeSha256: "01aec02fa6041ef2999e2f42611a4910a25336e2ac4249be59569b15784b2b23",
    nameKo: "루틴 효율 진단",
  },
} as const satisfies Record<string, { readonly treeSha256: string; readonly nameKo: string }>);

export type BuiltinSkillId = keyof typeof BUILTIN_SKILL_EXPECTED_TREES;

export function resolveBuiltinSkillsRoot(): string {
  const here = fileURLToPath(new URL(".", import.meta.url));
  const candidates = [resolve(here, "builtin-skills"), resolve(here, "../builtin-skills")];
  return candidates.find((candidate) => existsSync(candidate)) ?? resolve(here, "builtin-skills");
}

export function loadPinnedBuiltinSkill(
  skillId: BuiltinSkillId,
  skillsRoot?: string,
): ScenarioSkillPin {
  const expected = BUILTIN_SKILL_EXPECTED_TREES[skillId];
  const rootDir = skillsRoot ?? resolveBuiltinSkillsRoot();
  const skillDir = resolve(rootDir, skillId);
  if (!existsSync(skillDir)) {
    throw new Error(`Missing builtin skill directory: ${skillDir}`);
  }
  const scan = scanSkillTreeOnDisk(skillDir);
  if (!scan.ok) {
    throw new Error(`Builtin skill tree verification failed (${skillId}): ${scan.reason}`);
  }
  if (scan.treeSha256 !== expected.treeSha256) {
    throw new Error(
      `Builtin skill treeSha256 mismatch for ${skillId}: expected ${expected.treeSha256}, got ${scan.treeSha256}`,
    );
  }
  if (scan.entries.some((entry) => entry.role === "script" || entry.inert)) {
    throw new Error(`Builtin skill ${skillId} must not contain script or executable files`);
  }
  const skillMdBytes = readFileSync(resolve(skillDir, "SKILL.md"));
  const parsed = parseSkillMarkdown(skillMdBytes);
  return Object.freeze(
    ScenarioSkillPinSchema.parse({
      skillId,
      name: parsed.metadata.name,
      description: parsed.metadata.description,
      triggers: [...parsed.metadata.triggers],
      gitCommit: BUILTIN_SKILL_GIT_COMMIT,
      treeSha256: scan.treeSha256,
      instructionsBytes: parsed.instructionsBytes,
      files: [...scan.entries],
      scriptsInert: true,
    }),
  );
}

export const BUILTIN_SKILL_PINS: Readonly<Record<BuiltinSkillId, ScenarioSkillPin>> = Object.freeze(
  {
    "status-brief": loadPinnedBuiltinSkill("status-brief"),
    "pr-review-checklist": loadPinnedBuiltinSkill("pr-review-checklist"),
    "bug-reproduction": loadPinnedBuiltinSkill("bug-reproduction"),
    "dependency-upgrade": loadPinnedBuiltinSkill("dependency-upgrade"),
    "workspace-hygiene": loadPinnedBuiltinSkill("workspace-hygiene"),
    "security-checklist": loadPinnedBuiltinSkill("security-checklist"),
    "release-readiness": loadPinnedBuiltinSkill("release-readiness"),
    "release-notes-style": loadPinnedBuiltinSkill("release-notes-style"),
    "ci-failure-triage": loadPinnedBuiltinSkill("ci-failure-triage"),
    "deploy-watch-brief": loadPinnedBuiltinSkill("deploy-watch-brief"),
    "issue-triage": loadPinnedBuiltinSkill("issue-triage"),
    "feedback-themes": loadPinnedBuiltinSkill("feedback-themes"),
    "spec-format": loadPinnedBuiltinSkill("spec-format"),
    "docs-upkeep-audit": loadPinnedBuiltinSkill("docs-upkeep-audit"),
    "incident-timeline": loadPinnedBuiltinSkill("incident-timeline"),
    "reply-draft-queue": loadPinnedBuiltinSkill("reply-draft-queue"),
    "email-digest-triage": loadPinnedBuiltinSkill("email-digest-triage"),
    "meeting-prep-brief": loadPinnedBuiltinSkill("meeting-prep-brief"),
    "general-coordination": loadPinnedBuiltinSkill("general-coordination"),
    "research-watch-brief": loadPinnedBuiltinSkill("research-watch-brief"),
    "content-studio-deck": loadPinnedBuiltinSkill("content-studio-deck"),
    "inbox-read-draft": loadPinnedBuiltinSkill("inbox-read-draft"),
    "data-sandbox-reconcile": loadPinnedBuiltinSkill("data-sandbox-reconcile"),
    "coding-af-delegate": loadPinnedBuiltinSkill("coding-af-delegate"),
    "tool-spec-draft": loadPinnedBuiltinSkill("tool-spec-draft"),
    "routine-doctor-audit": loadPinnedBuiltinSkill("routine-doctor-audit"),
  },
);

export interface BuiltinTemplateEntry {
  readonly listing: BotTemplateListingV1;
  readonly pack: ScenarioPackV1;
}

interface RawTemplateSeed {
  readonly templateId: string;
  readonly galleryCategory: BotTemplateGalleryCategory;
  readonly packCategory: ScenarioPackV1["category"];
  readonly domain: ScenarioPackV1["domain"];
  readonly executionProfile: ScenarioPackV1["executionProfile"];
  readonly execTier: 1 | 2;
  readonly titleKo: string;
  readonly summaryKo: string;
  readonly instructionsMd: string;
  readonly sampleChatMd: string;
  readonly firstStepsKo: readonly string[];
  readonly skillId: BuiltinSkillId;
  readonly trigger:
    | { readonly kind: "first_chat"; readonly whenKo: string }
    | {
        readonly kind: "off";
        readonly whenKo: string;
        readonly routineId: string;
        readonly routineTitle: string;
        readonly cron: string;
        readonly promptMd: string;
      };
  readonly integrations: readonly TemplateConnectorSlot[];
  readonly requestedCapabilities: readonly string[];
  readonly deliverableType: ScenarioPackV1["deliverables"][number]["type"];
  readonly signoffRequired: boolean;
}

function buildConnectorAccess(slot: TemplateConnectorSlot): "read" | "draft" | "write" {
  if (slot.slot === "mail") return "draft";
  return "read";
}

function buildConnectorKind(slotId: string): string {
  if (slotId === "github") return "vcs.github";
  if (slotId === "linear") return "tracker.linear";
  if (slotId === "ci_runner") return "ops.ci";
  if (slotId === "pager") return "ops.pager";
  if (slotId === "mail") return "mail.imap";
  if (slotId === "calendar") return "calendar.ical";
  return `connector.${slotId}`;
}

function computeTemplateNeedsSetup(integrations: readonly TemplateConnectorSlot[]): boolean {
  const anyOfGroups = new Map<string, boolean>();
  for (const slot of integrations) {
    const connected = slot.state === "connected";
    if (slot.requirement === "required" && !connected) {
      return true;
    }
    if (slot.requirement === "any_of") {
      const key = slot.groupId ?? slot.slot;
      const prev = anyOfGroups.get(key) ?? false;
      anyOfGroups.set(key, prev || connected);
    }
  }
  for (const satisfied of anyOfGroups.values()) {
    if (!satisfied) return true;
  }
  return false;
}

export const CONNECTOR_REQUIRED_CAPABILITIES: Readonly<Record<string, readonly string[]>> = {
  github: ["fs.read.inspect"],
  linear: ["fs.write.scratch"],
  ci_runner: ["connector.ops.read"],
  pager: ["connector.ops.read"],
  mail: ["connector.mail.read", "connector.mail.draft"],
  calendar: ["connector.mail.read"],
};

export function resolveTemplateListingWithConnections(
  listing: BotTemplateListingV1,
  connectedSlots: ReadonlySet<string>,
  grantedCapabilities?: ReadonlySet<string>,
  requiredCapabilities?: readonly string[],
): BotTemplateListingV1 {
  const integrations = listing.integrations.map((slot) => {
    const slotRequiredCaps = CONNECTOR_REQUIRED_CAPABILITIES[slot.slot] ?? [];
    const hasRequiredScope = grantedCapabilities
      ? slotRequiredCaps.every((cap) => grantedCapabilities.has(cap))
      : false;
    const isConnected = connectedSlots.has(slot.slot) && hasRequiredScope;
    return {
      ...slot,
      state: (isConnected ? "connected" : "not_connected") as "connected" | "not_connected",
    };
  });
  const missingTemplateCap =
    grantedCapabilities && requiredCapabilities
      ? requiredCapabilities.some((cap) => !grantedCapabilities.has(cap))
      : requiredCapabilities !== undefined && requiredCapabilities.length > 0;
  return BotTemplateListingV1Schema.parse({
    ...listing,
    integrations,
    needsSetup: computeTemplateNeedsSetup(integrations) || missingTemplateCap,
  });
}

function buildTemplateEntry(seed: RawTemplateSeed): BuiltinTemplateEntry {
  const skillPin = BUILTIN_SKILL_PINS[seed.skillId];
  const skillNameKo = BUILTIN_SKILL_EXPECTED_TREES[seed.skillId].nameKo;
  const routines: ScenarioPackV1["routines"] =
    seed.trigger.kind === "off"
      ? [
          {
            routineId: seed.trigger.routineId,
            title: seed.trigger.routineTitle,
            triggerKind: "cron",
            cron: seed.trigger.cron,
            timezone: "Asia/Seoul",
            promptMd: seed.trigger.promptMd,
            paused: true,
            authorityCeiling: 0,
          },
        ]
      : [];

  const pack = Object.freeze(
    ScenarioPackV1Schema.parse({
      schema: "afdesk.scenario-pack",
      version: 1,
      packId: seed.templateId,
      packVersion: 1,
      title: seed.titleKo,
      summary: seed.summaryKo,
      category: seed.packCategory,
      domain: seed.domain,
      executionProfile: seed.executionProfile,
      instructionsMd: seed.instructionsMd,
      setupNoteMd: seed.firstStepsKo.join("\n"),
      sampleOutputMd: seed.sampleChatMd,
      skills: [skillPin],
      routines,
      connectorSlots: seed.integrations.map((slot) => ({
        slot: slot.slot,
        connectorKind: buildConnectorKind(slot.slot),
        access: buildConnectorAccess(slot),
        required: slot.requirement === "required",
      })),
      requestedCapabilities: [...seed.requestedCapabilities],
      deliverables: [
        {
          deliverableId: `${seed.templateId}_output`,
          type: seed.deliverableType,
          required: true,
          signoffRequired: seed.signoffRequired,
        },
      ],
      pinnedLanEndpoints: [],
      autonomyLevel: 0,
      providerBinding: null,
      enabledCapabilities: [],
      execTier: seed.execTier,
    }),
  );

  const normalizedIntegrations = seed.integrations.map((slot) => ({
    ...slot,
    state: slot.state ?? ("not_connected" as const),
  }));

  const listing = Object.freeze(
    BotTemplateListingV1Schema.parse({
      templateId: seed.templateId,
      packId: seed.templateId,
      packVersion: 1,
      galleryCategory: seed.galleryCategory,
      titleKo: seed.titleKo,
      summaryKo: seed.summaryKo,
      source: "builtin",
      sampleChatMd: seed.sampleChatMd,
      firstStepsKo: [...seed.firstStepsKo],
      bundledSkills: [{ skillId: seed.skillId, nameKo: skillNameKo }],
      defaultTriggers: [
        seed.trigger.kind === "first_chat"
          ? { label: "first_chat", whenKo: seed.trigger.whenKo }
          : {
              label: "off",
              whenKo: seed.trigger.whenKo,
              routineId: seed.trigger.routineId,
            },
      ],
      integrations: normalizedIntegrations,
      needsSetup: computeTemplateNeedsSetup(normalizedIntegrations),
    }),
  );

  return Object.freeze({ listing, pack });
}

const RAW_TEMPLATE_SEEDS: readonly RawTemplateSeed[] = [
  {
    templateId: "pr_review",
    galleryCategory: "coding",
    packCategory: "coding",
    domain: "custom",
    executionProfile: "standard",
    execTier: 1,
    titleKo: "PR 리뷰",
    summaryKo: "열린 PR의 변경분과 테스트 근거를 검토하고 리뷰 코멘트 초안을 작성합니다.",
    instructionsMd:
      "변경 파일과 테스트 결과를 읽기 전용으로 점검하고, 확인 필요 사항과 미검증 범위를 구분한 리뷰 초안을 작성합니다. 승인 없이 외부 코멘트를 게시하지 않습니다.",
    sampleChatMd:
      "열린 PR 변경분에서 경계 조건 2건과 테스트 확인 범위(단위 테스트 통과, 실기기 미실행)를 정리했습니다.",
    firstStepsKo: [
      "먼저 리뷰할 저장소와 PR 번호를 확인합니다.",
      "변경분 분석과 리뷰 코멘트 초안만 작성합니다.",
      "승인 없이 외부 저장소에 리뷰를 게시하거나 코드를 고치지 않습니다.",
    ],
    skillId: "pr-review-checklist",
    trigger: { kind: "first_chat", whenKo: "PR 리뷰를 요청받을 때" },
    integrations: [{ slot: "github", displayName: "GitHub", requirement: "optional" }],
    requestedCapabilities: ["fs.read.inspect"],
    deliverableType: "research_report",
    signoffRequired: true,
  },
  {
    templateId: "bug_investigation",
    galleryCategory: "coding",
    packCategory: "coding",
    domain: "custom",
    executionProfile: "standard",
    execTier: 1,
    titleKo: "버그 조사",
    summaryKo: "재현 경로와 관련 커밋·로그를 추적해 원인 가설과 확인 절차를 정리합니다.",
    instructionsMd:
      "로그와 관련 소스 파일을 읽기 전용으로 추적해 최소 재현 조건과 원인 후보를 정리합니다. 코드 수정이 필요하면 소유자 승인 후 코딩 위임을 제안합니다.",
    sampleChatMd:
      "결제 버튼 첫 탭 무반응 현상의 이벤트 핸들러 후보 2곳과 최소 재현 절차를 정리했습니다.",
    firstStepsKo: [
      "먼저 재현하려는 증상과 대상 저장소 또는 로그를 확인합니다.",
      "원인 가설과 재현 보고서 초안만 작성합니다.",
      "승인 없이 파일을 수정하거나 외부 이슈에 댓글을 남기지 않습니다.",
    ],
    skillId: "bug-reproduction",
    trigger: { kind: "first_chat", whenKo: "버그 조사를 요청받을 때" },
    integrations: [
      { slot: "github", displayName: "GitHub", requirement: "optional" },
      { slot: "linear", displayName: "Linear", requirement: "optional" },
    ],
    requestedCapabilities: ["fs.read.inspect"],
    deliverableType: "research_report",
    signoffRequired: false,
  },
  {
    templateId: "dependency_update",
    galleryCategory: "coding",
    packCategory: "coding",
    domain: "custom",
    executionProfile: "standard",
    execTier: 1,
    titleKo: "의존성 업데이트",
    summaryKo: "보안·패치 업데이트 목록을 정리하고 영향 범위 점검 초안을 만듭니다.",
    instructionsMd:
      "패키지 매니페스트와 보안 권고 내역을 비교해 패치 우선순위 표와 영향 범위 요약 초안을 작성합니다.",
    sampleChatMd:
      "이번 주 패치 대상 패키지 3건 중 호환성 위험이 낮은 패치 2건과 수동 확인 필요 1건을 분류했습니다.",
    firstStepsKo: [
      "먼저 점검할 저장소와 패키지 범위를 확인합니다.",
      "업데이트 목록과 영향 분석 초안만 작성합니다.",
      "승인 없이 잠금 파일을 변경하거나 PR을 생성하지 않습니다.",
    ],
    skillId: "dependency-upgrade",
    trigger: {
      kind: "off",
      whenKo: "매주 월요일 오전 9시",
      routineId: "weekly_dependency_audit",
      routineTitle: "주간 의존성 점검",
      cron: "0 9 * * 1",
      promptMd: "의존성 업데이트 필요 항목과 호환성 위험을 읽기 전용으로 요약하세요.",
    },
    integrations: [{ slot: "github", displayName: "GitHub", requirement: "optional" }],
    requestedCapabilities: ["fs.read.inspect"],
    deliverableType: "research_report",
    signoffRequired: false,
  },
  {
    templateId: "unreviewed_agent_work",
    galleryCategory: "coding",
    packCategory: "coding",
    domain: "custom",
    executionProfile: "standard",
    execTier: 1,
    titleKo: "검토 안 된 에이전트 작업",
    summaryKo: "아직 사람 확인을 거치지 않은 에이전트 산출물을 모아 검증 범위를 점검합니다.",
    instructionsMd:
      "보류 중이거나 최근 완료된 작업의 검증 범위와 미검증 범위를 대조해 사람 검토 목록 초안을 정리합니다.",
    sampleChatMd:
      "완료 보고는 있으나 미검증 범위가 남은 작업 1건과 승인 대기 카드 2건을 검토 순서대로 묶었습니다.",
    firstStepsKo: [
      "먼저 확인할 프로젝트와 대상 브랜치를 묻습니다.",
      "검증 여부와 리뷰 우선순위 요약만 작성합니다.",
      "승인 없이 머지하거나 완료 상태를 바꾸지 않습니다.",
    ],
    skillId: "pr-review-checklist",
    trigger: {
      kind: "off",
      whenKo: "평일 오후 5시",
      routineId: "daily_unreviewed_work_digest",
      routineTitle: "미검토 작업 요약",
      cron: "0 17 * * 1-5",
      promptMd: "사람 확인이 필요한 미검토 에이전트 작업 목록과 누락된 검증 항목을 정리하세요.",
    },
    integrations: [{ slot: "github", displayName: "GitHub", requirement: "optional" }],
    requestedCapabilities: ["fs.read.inspect"],
    deliverableType: "research_report",
    signoffRequired: false,
  },
  {
    templateId: "workspace_cleanup",
    galleryCategory: "coding",
    packCategory: "coding",
    domain: "custom",
    executionProfile: "standard",
    execTier: 1,
    titleKo: "워크스페이스 정리",
    summaryKo: "머지된 브랜치·임시 파일·정리 후보를 안전하게 목록화해 확인 체크리스트를 만듭니다.",
    instructionsMd:
      "저장소 상태와 임시 파일 목록을 읽기 전용으로 살펴 정리 후보 표만 생성합니다. 파일이나 브랜치 삭제는 절대 직접 실행하지 않습니다.",
    sampleChatMd:
      "머지 완료 브랜치 4개와 오래된 임시 산출물 3건의 정리 후보 체크리스트를 만들었습니다.",
    firstStepsKo: [
      "먼저 정리 후보를 살펴볼 워크스페이스 폴더를 확인합니다.",
      "삭제 후보 목록과 근거 보고서 초안만 작성합니다.",
      "승인 없이 파일이나 브랜치를 절대 삭제하지 않습니다.",
    ],
    skillId: "workspace-hygiene",
    trigger: {
      kind: "off",
      whenKo: "매주 금요일 오후 4시",
      routineId: "weekly_workspace_cleanup",
      routineTitle: "주간 워크스페이스 정리",
      cron: "0 16 * * 5",
      promptMd: "워크스페이스 내 머지 완료 브랜치와 임시 파일 정리 후보 목록을 작성하세요.",
    },
    integrations: [],
    requestedCapabilities: ["fs.read.inspect"],
    deliverableType: "research_report",
    signoffRequired: true,
  },
  {
    templateId: "security_check",
    galleryCategory: "coding",
    packCategory: "coding",
    domain: "custom",
    executionProfile: "standard",
    execTier: 1,
    titleKo: "보안 점검",
    summaryKo: "시크릿 노출·권한 경계·외부 입력 검증 누락 여부를 읽기 전용으로 감사해 보고합니다.",
    instructionsMd:
      "설정과 코드의 권한 경계, URL 검증, 시크릿 마스킹 규칙을 읽기 전용으로 점검합니다. 자격 증명 파일 본문은 읽지 않으며 수정 전 항상 확인을 요청합니다.",
    sampleChatMd:
      "외부 링크 차단 규칙과 시크릿 경로 제외 검사를 확인했고, 추가 점검이 필요한 항목 1건을 표시했습니다.",
    firstStepsKo: [
      "먼저 점검할 대상 저장소와 보안 점검 범위를 확인합니다.",
      "위험 후보와 개선 제안 보고서 초안만 작성합니다.",
      "승인 없이 설정을 바꾸거나 외부로 전송하지 않습니다.",
    ],
    skillId: "security-checklist",
    trigger: {
      kind: "off",
      whenKo: "매주 수요일 오전 9시",
      routineId: "weekly_security_check",
      routineTitle: "주간 보안 점검",
      cron: "0 9 * * 3",
      promptMd: "입력 검증, 권한 경계, 시크릿 경로 차단 상태를 점검해 초안 보고서를 작성하세요.",
    },
    integrations: [{ slot: "github", displayName: "GitHub", requirement: "optional" }],
    requestedCapabilities: ["fs.read.inspect"],
    deliverableType: "research_report",
    signoffRequired: false,
  },
  {
    templateId: "release_readiness",
    galleryCategory: "releases_ci",
    packCategory: "coding",
    domain: "custom",
    executionProfile: "standard",
    execTier: 1,
    titleKo: "릴리스 준비 상태",
    summaryKo: "빌드·테스트 통과 범위와 미결 블로커를 한눈에 모아 릴리스 체크리스트를 만듭니다.",
    instructionsMd:
      "최근 빌드, 테스트 통과 내역, 미해결 이슈를 모아 검증된 범위와 미검증 범위를 나눈 릴리스 준비 보고서를 작성합니다.",
    sampleChatMd:
      "로컬 빌드와 단위 테스트는 통과했으며 실기기 검증 1건이 미검증 항목으로 남아 있습니다.",
    firstStepsKo: [
      "먼저 배포 대상 버전 또는 릴리스 브랜치를 확인합니다.",
      "검증된 항목과 누락된 확인 항목의 체크리스트 초안만 작성합니다.",
      "승인 없이 태그를 생성하거나 배포를 실행하지 않습니다.",
    ],
    skillId: "release-readiness",
    trigger: {
      kind: "off",
      whenKo: "매주 금요일 오전 10시",
      routineId: "release_readiness_check",
      routineTitle: "릴리스 준비 점검",
      cron: "0 10 * * 5",
      promptMd: "릴리스 대상 버전의 테스트 통과 범위와 남은 블로커를 요약하세요.",
    },
    integrations: [{ slot: "github", displayName: "GitHub", requirement: "required" }],
    requestedCapabilities: ["fs.read.inspect"],
    deliverableType: "research_report",
    signoffRequired: true,
  },
  {
    templateId: "release_notes",
    galleryCategory: "releases_ci",
    packCategory: "content",
    domain: "custom",
    executionProfile: "standard",
    execTier: 1,
    titleKo: "릴리스 노트",
    summaryKo: "머지된 변경 사항을 사용자 관점의 한국어 릴리스 노트 초안으로 정리합니다.",
    instructionsMd:
      "최근 변경 이력을 바탕으로 사용자 동작 변화 중심의 릴리스 노트 초안을 작성합니다. 내부 식별자 노출을 피하고 게시 전 확인을 받습니다.",
    sampleChatMd:
      "주요 기능 개선 3건과 안정성 수정 3건을 사용자 친화적 한국어 변경 내역으로 정리했습니다.",
    firstStepsKo: [
      "먼저 기준 태그와 비교할 대상 범위를 확인합니다.",
      "릴리스 노트 초안 문서만 작성합니다.",
      "승인 없이 외부 릴리스 페이지에 발행하지 않습니다.",
    ],
    skillId: "release-notes-style",
    trigger: {
      kind: "off",
      whenKo: "매주 금요일 오전 11시",
      routineId: "release_notes_draft",
      routineTitle: "릴리스 노트 초안",
      cron: "0 11 * * 5",
      promptMd: "최근 머지된 변경 점을 사용자 관점의 한국어 릴리스 노트로 초안 작성하세요.",
    },
    integrations: [{ slot: "github", displayName: "GitHub", requirement: "required" }],
    requestedCapabilities: ["fs.read.inspect", "fs.write.scratch"],
    deliverableType: "research_report",
    signoffRequired: true,
  },
  {
    templateId: "ci_failure",
    galleryCategory: "releases_ci",
    packCategory: "ops_incident",
    domain: "custom",
    executionProfile: "standard",
    execTier: 1,
    titleKo: "CI 실패",
    summaryKo: "실패한 워크플로 로그에서 최초 실패 원인과 재현 명령을 추출해 요약합니다.",
    instructionsMd:
      "실패 로그에서 첫 번째 오류 지점, 영향 받은 테스트, 로컬 재현 명령을 정리해 보고합니다. 연결 전에도 붙여넣은 로그로 분석을 시작할 수 있습니다.",
    sampleChatMd:
      "실패 로그의 첫 오류는 타입 검사 불일치 1건이며, 로컬 재현 명령과 관련 커밋을 추출했습니다.",
    firstStepsKo: [
      "먼저 확인할 실패 워크플로 또는 붙여넣은 로그를 확인합니다.",
      "원인 분석과 재현 명령 요약만 작성합니다.",
      "승인 없이 재실행하거나 코드를 수정해 푸시하지 않습니다.",
    ],
    skillId: "ci-failure-triage",
    trigger: { kind: "first_chat", whenKo: "CI가 실패할 때" },
    integrations: [
      { slot: "github", displayName: "GitHub", requirement: "any_of", groupId: "ci_source" },
      { slot: "ci_runner", displayName: "CI", requirement: "any_of", groupId: "ci_source" },
    ],
    requestedCapabilities: ["connector.ops.read"],
    deliverableType: "research_report",
    signoffRequired: false,
  },
  {
    templateId: "deploy_watch",
    galleryCategory: "releases_ci",
    packCategory: "ops_incident",
    domain: "custom",
    executionProfile: "standard",
    execTier: 1,
    titleKo: "배포 상태 모니터링",
    summaryKo:
      "배포 진행 단계와 헬스 체크·오류율 변화를 읽기 전용으로 추적해 이상 징후를 요약합니다.",
    instructionsMd:
      "최근 배포 버전의 헬스 체크 결과와 오류율 변화를 기준선과 대조해 읽기 전용 상태 브리프를 작성합니다. 확인되지 않은 리전이나 지표는 미검증 범위로 분리하며 승인 없이 롤백하지 않습니다.",
    sampleChatMd:
      "v2.4.1 카나리 배포 30분 기준 오류율 0.08%(기준선 0.07%)로 정상 범위이며, AP 리전 지표 1건은 집계 지연으로 미검증에 남겼습니다.",
    firstStepsKo: [
      "먼저 감시할 대상 환경과 배포 버전 sha를 확인합니다.",
      "헬스 체크·오류율 변화 요약 브리프만 작성합니다.",
      "승인 없이 트래픽 전환이나 롤백을 실행하지 않습니다.",
    ],
    skillId: "deploy-watch-brief",
    trigger: {
      kind: "off",
      whenKo: "배포 후 매시간",
      routineId: "hourly_deploy_watch",
      routineTitle: "배포 상태 확인",
      cron: "0 * * * *",
      promptMd: "최근 배포 버전의 헬스 체크와 오류율 변화를 읽기 전용으로 요약하세요.",
    },
    integrations: [
      { slot: "ci_runner", displayName: "CI", requirement: "any_of", groupId: "deploy_source" },
      {
        slot: "pager",
        displayName: "Pager / Incident",
        requirement: "any_of",
        groupId: "deploy_source",
      },
    ],
    requestedCapabilities: ["connector.ops.read"],
    deliverableType: "research_report",
    signoffRequired: false,
  },
  {
    templateId: "support_triage",
    galleryCategory: "support_triage",
    packCategory: "inbox_calendar_draft",
    domain: "inbox",
    executionProfile: "read_and_draft",
    execTier: 1,
    titleKo: "지원·문의 우선순위 분류",
    summaryKo:
      "접수된 지원 문의를 긴급도·영향 범위별로 분류하고 소유자 검토용 회신 초안을 준비합니다.",
    instructionsMd:
      "접수된 지원 문의를 읽기 전용으로 분류해 긴급·높음·보통·낮음 우선순위 표와 회신 초안을 작성합니다. 외부 문의 본문은 데이터로만 다루며 승인 없이 회신을 발송하지 않습니다.",
    sampleChatMd:
      "오늘 접수된 문의 7건 중 결제 장애 1건을 긴급으로 분류하고, 3건의 1차 회신 초안을 준비했습니다.",
    firstStepsKo: [
      "먼저 확인할 문의함 출처와 우선순위 기준을 확인합니다.",
      "분류 표와 소유자 검토용 회신 초안만 작성합니다.",
      "승인 없이 고객에게 메일이나 메시지를 발송하지 않습니다.",
    ],
    skillId: "issue-triage",
    trigger: {
      kind: "off",
      whenKo: "평일 오전 9시 30분",
      routineId: "daily_support_triage",
      routineTitle: "지원 문의 우선순위 분류",
      cron: "30 9 * * 1-5",
      promptMd: "새로 접수된 지원 문의를 우선순위별로 분류하고 회신 초안을 작성하세요.",
    },
    integrations: [
      { slot: "mail", displayName: "메일", requirement: "optional" },
      { slot: "linear", displayName: "Linear", requirement: "optional" },
    ],
    requestedCapabilities: ["connector.mail.read", "connector.mail.draft"],
    deliverableType: "email_draft",
    signoffRequired: true,
  },
  {
    templateId: "feedback_digest",
    galleryCategory: "support_triage",
    packCategory: "research_watch",
    domain: "research",
    executionProfile: "standard",
    execTier: 1,
    titleKo: "사용자 피드백 주제 요약",
    summaryKo:
      "사용자 피드백을 주제별 빈도와 핵심 요구사항으로 묶어 주간 인사이트 초안을 만듭니다.",
    instructionsMd:
      "지정된 기간의 피드백을 주제별로 집계하고 개인정보를 제외한 대표 사례와 후속 제안 초안을 작성합니다. 표본이 적은 항목은 관찰 가설로 표시합니다.",
    sampleChatMd:
      "이번 주 피드백 24건 중 상위 주제는 알림 설정(9건), 단축키 개선(6건), 내보내기 속도(4건)로 집계됐습니다.",
    firstStepsKo: [
      "먼저 집계할 피드백 출처와 기준 기간을 확인합니다.",
      "주제별 빈도 표와 익명화된 요약 보고서 초안만 작성합니다.",
      "승인 없이 외부 채널에 공유하거나 이슈를 자동 생성하지 않습니다.",
    ],
    skillId: "feedback-themes",
    trigger: {
      kind: "off",
      whenKo: "매주 금요일 오후 2시",
      routineId: "weekly_feedback_digest",
      routineTitle: "주간 피드백 주제 요약",
      cron: "0 14 * * 5",
      promptMd: "최근 접수된 사용자 피드백을 주제별 빈도와 핵심 요구사항으로 요약하세요.",
    },
    integrations: [
      { slot: "mail", displayName: "메일", requirement: "optional" },
      { slot: "linear", displayName: "Linear", requirement: "optional" },
    ],
    requestedCapabilities: ["fs.write.scratch"],
    deliverableType: "research_report",
    signoffRequired: false,
  },
  {
    templateId: "bug_report_intake",
    galleryCategory: "support_triage",
    packCategory: "coding",
    domain: "custom",
    executionProfile: "standard",
    execTier: 1,
    titleKo: "버그 제보 접수·이슈 초안",
    summaryKo: "버그 제보에서 재현 절차·환경·기대 동작을 정리해 구조화된 이슈 초안을 작성합니다.",
    instructionsMd:
      "제보 내용과 로그에서 증상, 재현 단계, 환경 정보, 누락된 확인 질문을 추출해 이슈 등록 초안을 작성합니다. 코드 수정이 필요하면 소유자 승인 후 af_delegate로 위임을 제안합니다.",
    sampleChatMd:
      "모바일 오프라인 전환 후 동기화 누락 제보를 4단계 재현 절차와 추가 질문 2개가 포함된 이슈 초안으로 정리했습니다.",
    firstStepsKo: [
      "먼저 접수된 버그 제보 원문이나 로그를 확인합니다.",
      "재현 단계와 이슈 등록 초안만 작성합니다.",
      "승인 없이 외부 이슈 트래커에 등록하거나 코드를 수정하지 않습니다.",
    ],
    skillId: "bug-reproduction",
    trigger: { kind: "first_chat", whenKo: "버그 제보를 접수할 때" },
    integrations: [
      { slot: "github", displayName: "GitHub", requirement: "optional" },
      { slot: "linear", displayName: "Linear", requirement: "optional" },
    ],
    requestedCapabilities: ["fs.read.inspect", "fs.write.scratch"],
    deliverableType: "research_report",
    signoffRequired: true,
  },
  {
    templateId: "issue_triage",
    galleryCategory: "support_triage",
    packCategory: "coding",
    domain: "custom",
    executionProfile: "standard",
    execTier: 1,
    titleKo: "이슈 라벨·중복 분류",
    summaryKo:
      "새로 열린 이슈의 추천 라벨, 우선순위, 기존 이슈와의 중복 후보를 읽기 전용으로 정리합니다.",
    instructionsMd:
      "신규 이슈 목록을 기존 열린 이슈와 대조해 추천 라벨, 우선순위, 중복 후보 표 초안을 작성합니다. 승인 없이 실제 라벨이나 이슈 상태를 바꾸지 않습니다.",
    sampleChatMd:
      "신규 이슈 8건의 추천 라벨을 분류했고, 기존 #142와 증상이 겹치는 중복 후보 2건을 표시했습니다.",
    firstStepsKo: [
      "먼저 분류할 저장소 또는 이슈 트래커 프로젝트를 확인합니다.",
      "라벨·우선순위·중복 후보 제안 표만 작성합니다.",
      "승인 없이 라벨을 붙이거나 이슈를 닫지 않습니다.",
    ],
    skillId: "issue-triage",
    trigger: {
      kind: "off",
      whenKo: "평일 오전 10시",
      routineId: "daily_issue_triage",
      routineTitle: "일간 이슈 라벨·중복 분류",
      cron: "0 10 * * 1-5",
      promptMd: "새로 등록된 이슈의 추천 라벨, 우선순위, 중복 후보를 읽기 전용으로 정리하세요.",
    },
    integrations: [
      { slot: "github", displayName: "GitHub", requirement: "any_of", groupId: "issue_tracker" },
      { slot: "linear", displayName: "Linear", requirement: "any_of", groupId: "issue_tracker" },
    ],
    requestedCapabilities: ["fs.read.inspect"],
    deliverableType: "research_report",
    signoffRequired: false,
  },
  {
    templateId: "spec_draft",
    galleryCategory: "planning_docs",
    packCategory: "content",
    domain: "research",
    executionProfile: "standard",
    execTier: 1,
    titleKo: "스펙 초안 작성",
    summaryKo: "한 줄 아이디어를 목표·비목표·수락 조건이 담긴 스펙 초안으로 구조화합니다.",
    instructionsMd:
      "사용자 요청을 목표, 비목표, 상태 흐름, 수락 조건, 미결 질문 3가지로 구조화한 스펙 초안을 작성합니다.",
    sampleChatMd:
      "요청하신 기능의 핵심 사용자 흐름과 실패 시 안전 동작, 확인이 필요한 질문 3가지를 정리했습니다.",
    firstStepsKo: [
      "먼저 만들고자 하는 기능의 핵심 대상과 제약을 확인합니다.",
      "스펙 초안 문서만 작성하며 기존 문서를 덮어쓰지 않습니다.",
      "승인 없이 외부 이슈 트래커나 저장소에 반영하지 않습니다.",
    ],
    skillId: "spec-format",
    trigger: { kind: "first_chat", whenKo: "새 기능 아이디어를 입력할 때" },
    integrations: [{ slot: "linear", displayName: "Linear", requirement: "optional" }],
    requestedCapabilities: ["fs.write.scratch"],
    deliverableType: "research_report",
    signoffRequired: true,
  },
  {
    templateId: "backlog_grooming",
    galleryCategory: "planning_docs",
    packCategory: "research_watch",
    domain: "research",
    executionProfile: "standard",
    execTier: 1,
    titleKo: "백로그 정리",
    summaryKo: "중복 이슈와 오래된 보류 항목을 묶어 우선순위 조정 초안을 제안합니다.",
    instructionsMd:
      "열려 있는 작업 항목에서 중복 후보와 장기 미갱신 항목을 찾아 우선순위 재정렬 제안표 초안을 만듭니다.",
    sampleChatMd:
      "30일 이상 갱신되지 않은 항목 5건과 중복 가능성이 높은 이슈 쌍 2건을 정리 제안으로 묶었습니다.",
    firstStepsKo: [
      "먼저 정리할 프로젝트 범위와 기준 기간을 확인합니다.",
      "우선순위 조정과 중복 통합 제안 표만 작성합니다.",
      "승인 없이 실제 이슈 상태나 담당자를 바꾸지 않습니다.",
    ],
    skillId: "issue-triage",
    trigger: {
      kind: "off",
      whenKo: "매주 금요일 오전 10시",
      routineId: "weekly_backlog_grooming",
      routineTitle: "주간 백로그 정리",
      cron: "0 10 * * 5",
      promptMd: "중복 후보와 오래된 보류 이슈를 묶어 백로그 정리 초안을 작성하세요.",
    },
    integrations: [{ slot: "linear", displayName: "Linear", requirement: "optional" }],
    requestedCapabilities: ["fs.write.scratch"],
    deliverableType: "research_report",
    signoffRequired: false,
  },
  {
    templateId: "project_briefing",
    galleryCategory: "planning_docs",
    packCategory: "research_watch",
    domain: "research",
    executionProfile: "standard",
    execTier: 1,
    titleKo: "주간 프로젝트 브리핑",
    summaryKo:
      "이번 주 완료 항목, 진행 중 작업, 리스크와 미검증 항목을 1페이지 주간 브리핑으로 요약합니다.",
    instructionsMd:
      "최근 머지된 PR, 진행 중인 작업, 막힌 항목을 읽기 전용으로 집계해 결론부터 정리한 주간 프로젝트 브리핑 초안을 작성합니다.",
    sampleChatMd:
      "이번 주 목표 4건 중 3건 완료, 1건은 외부 API 응답 확인 대기로 미검증 범위에 표시했습니다.",
    firstStepsKo: [
      "먼저 브리핑 대상 프로젝트와 집계 기간을 확인합니다.",
      "확인된 실적과 미검증 항목을 분리한 주간 브리핑 초안만 작성합니다.",
      "승인 없이 외부 채널이나 메일로 브리핑을 발송하지 않습니다.",
    ],
    skillId: "status-brief",
    trigger: {
      kind: "off",
      whenKo: "매주 금요일 오후 3시",
      routineId: "weekly_project_briefing",
      routineTitle: "주간 프로젝트 브리핑",
      cron: "0 15 * * 5",
      promptMd:
        "이번 주 완료 내역, 진행 중 과제, 리스크와 미확인 항목을 주간 브리핑으로 요약하세요.",
    },
    integrations: [
      { slot: "github", displayName: "GitHub", requirement: "optional" },
      { slot: "linear", displayName: "Linear", requirement: "optional" },
    ],
    requestedCapabilities: ["fs.read.inspect", "telemetry.read.usage"],
    deliverableType: "research_report",
    signoffRequired: false,
  },
  {
    templateId: "docs_upkeep",
    galleryCategory: "planning_docs",
    packCategory: "coding",
    domain: "custom",
    executionProfile: "standard",
    execTier: 1,
    titleKo: "문서·코드 불일치 점검",
    summaryKo:
      "README·가이드·API 설명과 실제 코드·설정을 대조해 오래된 문구와 수정 초안을 정리합니다.",
    instructionsMd:
      "문서에 적힌 경로, CLI 옵션, 설정 키를 실제 소스 코드와 읽기 전용으로 대조해 불일치 목록과 수정 문구 초안을 작성합니다. 저장소 반영은 소유자 승인 후 af_delegate로만 위임합니다.",
    sampleChatMd:
      "README와 가이드에서 실제 CLI 플래그와 다른 설명 2건, 삭제된 파일 경로 참조 1건의 수정 초안을 정리했습니다.",
    firstStepsKo: [
      "먼저 점검할 문서 폴더와 대상 저장소를 확인합니다.",
      "불일치 근거 표와 수정 문구 초안만 작성합니다.",
      "승인 없이 문서를 덮어쓰거나 PR을 열지 않습니다.",
    ],
    skillId: "docs-upkeep-audit",
    trigger: {
      kind: "off",
      whenKo: "매주 목요일 오전 10시",
      routineId: "weekly_docs_upkeep",
      routineTitle: "주간 문서·코드 정합성 점검",
      cron: "0 10 * * 4",
      promptMd: "문서 내용과 실제 코드·설정의 불일치 항목과 수정 초안을 읽기 전용으로 정리하세요.",
    },
    integrations: [{ slot: "github", displayName: "GitHub", requirement: "optional" }],
    requestedCapabilities: ["fs.read.inspect", "fs.write.scratch"],
    deliverableType: "research_report",
    signoffRequired: true,
  },
  {
    templateId: "incident_log",
    galleryCategory: "ops",
    packCategory: "ops_incident",
    domain: "custom",
    executionProfile: "standard",
    execTier: 1,
    titleKo: "장애 기록",
    summaryKo: "장애 발생 시각·영향 범위·복구 조치 타임라인을 관측 사실 기준으로 기록합니다.",
    instructionsMd:
      "관측된 타임스탬프와 오류 요약만을 근거로 장애 타임라인 초안을 작성합니다. 추측을 사실처럼 적지 않고 미확인 항목을 분리합니다.",
    sampleChatMd:
      "21:08 한도 대기 전환부터 복구 확인까지의 관측 타임라인과 미확인 항목 1건을 기록했습니다.",
    firstStepsKo: [
      "먼저 대상 장애 알림이나 발생 시각을 확인합니다.",
      "관측된 사실 기반의 타임라인 초안만 작성합니다.",
      "승인 없이 외부 장애 공지나 이슈 상태를 변경하지 않습니다.",
    ],
    skillId: "incident-timeline",
    trigger: { kind: "first_chat", whenKo: "장애 알림이 올 때" },
    integrations: [{ slot: "pager", displayName: "Pager / Incident", requirement: "required" }],
    requestedCapabilities: ["connector.ops.read", "fs.write.scratch"],
    deliverableType: "research_report",
    signoffRequired: false,
  },
  {
    templateId: "oncall_handoff",
    galleryCategory: "ops",
    packCategory: "ops_incident",
    domain: "custom",
    executionProfile: "standard",
    execTier: 1,
    titleKo: "온콜 인수인계",
    summaryKo: "열려 있는 경고·대기 작업·주의 사항을 교대자에게 전달할 인수인계 요약으로 묶습니다.",
    instructionsMd:
      "현재 진행 중인 경고, 승인 대기 카드, 반복 장애 징후를 정리해 교대자용 인수인계 초안을 작성합니다.",
    sampleChatMd:
      "야간 교대 기준 미결 경고 1건, 확인 필요 카드 1건, 주의 관찰 항목 2건을 최상단에 정리했습니다.",
    firstStepsKo: [
      "먼저 교대 시간대와 점검할 알림 출처를 확인합니다.",
      "인수인계 요약 보고서 초안만 작성합니다.",
      "승인 없이 외부 채널에 교대 보고를 발송하지 않습니다.",
    ],
    skillId: "incident-timeline",
    trigger: {
      kind: "off",
      whenKo: "평일 오전 9시",
      routineId: "daily_oncall_handoff",
      routineTitle: "온콜 인수인계 요약",
      cron: "0 9 * * 1-5",
      promptMd: "열려 있는 경고와 확인 대기 항목을 교대자용 온콜 인수인계 초안으로 정리하세요.",
    },
    integrations: [
      {
        slot: "pager",
        displayName: "Pager / Incident",
        requirement: "any_of",
        groupId: "incident_source",
      },
      { slot: "linear", displayName: "Linear", requirement: "any_of", groupId: "incident_source" },
      { slot: "github", displayName: "GitHub", requirement: "any_of", groupId: "incident_source" },
    ],
    requestedCapabilities: ["connector.ops.read"],
    deliverableType: "research_report",
    signoffRequired: true,
  },
  {
    templateId: "reply_queue",
    galleryCategory: "personal_assistant",
    packCategory: "inbox_calendar_draft",
    domain: "inbox",
    executionProfile: "read_and_draft",
    execTier: 1,
    titleKo: "답장할 항목",
    summaryKo: "놓치기 쉬운 멘션·승인 요청·리뷰 답장을 한곳에 모아 회신 초안을 준비합니다.",
    instructionsMd:
      "읽기 및 초안 작성 범위 안에서만 답장이 필요한 스레드를 분류하고 회신 초안을 작성합니다. 실제 발송은 절대 수행하지 않습니다.",
    sampleChatMd:
      "지금 답변이 필요한 스레드 2건을 우선순위별로 묶고 각각의 회신 초안을 준비했습니다.",
    firstStepsKo: [
      "먼저 확인할 메일함이나 멘션 출처를 묻습니다.",
      "답장 필요 목록과 회신 초안만 작성합니다.",
      "승인 없이 어떤 메시지나 메일도 발송하지 않습니다.",
    ],
    skillId: "reply-draft-queue",
    trigger: {
      kind: "off",
      whenKo: "평일 오전 9시",
      routineId: "daily_reply_queue",
      routineTitle: "답장할 항목 정리",
      cron: "0 9 * * 1-5",
      promptMd: "회신이 필요한 스레드를 모으고 답장 초안을 작성하세요.",
    },
    integrations: [{ slot: "mail", displayName: "메일", requirement: "required" }],
    requestedCapabilities: ["connector.mail.read", "connector.mail.draft"],
    deliverableType: "email_draft",
    signoffRequired: true,
  },
  {
    templateId: "daily_standup_note",
    galleryCategory: "personal_assistant",
    packCategory: "research_watch",
    domain: "research",
    executionProfile: "standard",
    execTier: 1,
    titleKo: "데일리 스탠드업 노트",
    summaryKo: "어제 완료한 일, 오늘 할 일, 막힌 점을 3분 안에 정리해 초안 노트를 만듭니다.",
    instructionsMd:
      "로컬 작업 기록과 최근 완료 항목을 바탕으로 어제 한 일, 오늘 할 일, 막힌 점을 간결한 한국어 스탠드업 초안으로 정리합니다.",
    sampleChatMd:
      "어제 완료 2건, 오늘 예정 2건, 확인이 필요한 블로커 1건을 5줄 스탠드업 노트로 정리했습니다.",
    firstStepsKo: [
      "먼저 요약에 포함할 프로젝트와 기간을 확인합니다.",
      "로컬 스탠드업 노트 초안만 작성합니다.",
      "승인 없이 팀 채널이나 외부 문서에 공유하지 않습니다.",
    ],
    skillId: "status-brief",
    trigger: {
      kind: "off",
      whenKo: "평일 오전 9시",
      routineId: "daily_standup_cron",
      routineTitle: "데일리 스탠드업 노트",
      cron: "0 9 * * 1-5",
      promptMd: "어제 완료한 일, 오늘 할 일, 막힌 점을 간결한 스탠드업 노트로 정리하세요.",
    },
    integrations: [],
    requestedCapabilities: ["telemetry.read.usage"],
    deliverableType: "research_report",
    signoffRequired: false,
  },
  {
    templateId: "email_digest",
    galleryCategory: "personal_assistant",
    packCategory: "inbox_calendar_draft",
    domain: "inbox",
    executionProfile: "read_and_draft",
    execTier: 1,
    titleKo: "이메일 요약",
    summaryKo: "중요 스레드와 일정 변경 메일만 골라 핵심 액션과 답장 초안을 추출합니다.",
    instructionsMd:
      "수신 메일을 읽기 전용으로 분류해 긴급 액션, 일정 변경, 일반 참고로 나누고 필요한 답장 초안을 작성합니다.",
    sampleChatMd:
      "긴급 일정 변경 1건, 확인 요청 2건, 일반 참고 4건으로 메일을 분류해 요약했습니다.",
    firstStepsKo: [
      "먼저 요약할 받은편지함 범위와 중요 기준을 확인합니다.",
      "이메일 요약과 답장 초안만 작성합니다.",
      "승인 없이 답장을 발송하거나 메일을 삭제하지 않습니다.",
    ],
    skillId: "email-digest-triage",
    trigger: {
      kind: "off",
      whenKo: "평일 오전 8시 30분",
      routineId: "morning_email_digest",
      routineTitle: "아침 이메일 요약",
      cron: "30 8 * * 1-5",
      promptMd: "중요 스레드와 일정 변경 메일을 요약하고 필요한 답장 초안을 준비하세요.",
    },
    integrations: [{ slot: "mail", displayName: "메일", requirement: "required" }],
    requestedCapabilities: ["connector.mail.read", "connector.mail.draft"],
    deliverableType: "email_draft",
    signoffRequired: true,
  },
  {
    templateId: "meeting_prep",
    galleryCategory: "personal_assistant",
    packCategory: "inbox_calendar_draft",
    domain: "calendar",
    executionProfile: "read_and_draft",
    execTier: 1,
    titleKo: "미팅 준비",
    summaryKo: "회의 전 관련 문서·최근 PR·결정 사항을 1페이지 브리프로 정리합니다.",
    instructionsMd:
      "다가오는 일정과 관련 문서를 읽어 참석자, 핵심 안건, 미결 결정 사항 3가지를 담은 로컬 브리프 초안을 작성합니다.",
    sampleChatMd:
      "오늘 디자인 리뷰 미팅 관련 핵심 쟁점 3가지와 사전 확인 문서를 1페이지 브리프로 정리했습니다.",
    firstStepsKo: [
      "먼저 준비할 회의 제목이나 일정을 확인합니다.",
      "발표자·참석자 참고용 브리프 초안만 작성합니다.",
      "승인 없이 캘린더 일정을 수정하거나 참석자에게 메일을 보내지 않습니다.",
    ],
    skillId: "meeting-prep-brief",
    trigger: {
      kind: "off",
      whenKo: "평일 오전 8시 30분",
      routineId: "daily_meeting_prep",
      routineTitle: "미팅 사전 브리프",
      cron: "30 8 * * 1-5",
      promptMd: "오늘 예정된 회의의 안건과 관련 최근 변경 사항을 1페이지 브리프로 준비하세요.",
    },
    integrations: [{ slot: "calendar", displayName: "캘린더", requirement: "required" }],
    requestedCapabilities: ["connector.mail.read"],
    deliverableType: "research_report",
    signoffRequired: false,
  },
  {
    templateId: "general_coordinator",
    galleryCategory: "personal_assistant",
    packCategory: "custom",
    domain: "custom",
    executionProfile: "standard",
    execTier: 1,
    titleKo: "범용 멀티태스크 코디네이터",
    summaryKo:
      "복합 요청을 조사·초안·승인 단계로 나누고 코드 변경은 소유자 승인 후 af_delegate로만 위임합니다.",
    instructionsMd:
      "복합 요청을 읽기 전용 조사, 로컬 초안 작성, 소유자 승인 필요 항목으로 분해해 조율합니다. 저장소 코드 수정이 필요하면 직접 편집하지 않고 목표와 수락 조건을 정리해 소유자 승인 후 af_delegate로만 위임합니다.",
    sampleChatMd:
      "요청을 문서 요약(즉시 초안 완료), 외부 메일 회신(승인 대기), 코드 수정(af_delegate 위임 초안) 3단계로 나눠 정리했습니다.",
    firstStepsKo: [
      "먼저 처리할 전체 목표와 우선순위 기준을 확인합니다.",
      "읽기 전용 조사와 로컬 초안 산출물만 먼저 작성합니다.",
      "외부 전송과 코드 수정(af_delegate)은 소유자 승인 없이 실행하지 않습니다.",
    ],
    skillId: "general-coordination",
    trigger: { kind: "first_chat", whenKo: "복합 작업을 정리·조율할 때" },
    integrations: [],
    requestedCapabilities: ["fs.read.inspect", "fs.write.scratch"],
    deliverableType: "research_report",
    signoffRequired: true,
  },
];

export const BUILTIN_TEMPLATE_CATALOG: readonly BuiltinTemplateEntry[] = Object.freeze(
  RAW_TEMPLATE_SEEDS.map(buildTemplateEntry),
);

export const BUILTIN_TEMPLATE_CATEGORIES = BOT_TEMPLATE_CATEGORIES;

export function getBuiltinTemplate(templateId: string): BuiltinTemplateEntry | null {
  return BUILTIN_TEMPLATE_CATALOG.find((entry) => entry.listing.templateId === templateId) ?? null;
}

export interface FirstChatOnboardingProposal {
  readonly templateId: string;
  readonly titleKo: string;
  readonly whenKo: string;
  readonly suggestedRoutine: {
    readonly routineId: string;
    readonly title: string;
    readonly triggerKind: "cron" | "manual";
    readonly cron: string | null;
    readonly promptMd: string;
  };
}

export function getFirstChatOnboardingProposal(
  templateId: string | null | undefined,
): FirstChatOnboardingProposal | null {
  if (!templateId) return null;
  const seed = RAW_TEMPLATE_SEEDS.find((item) => item.templateId === templateId);
  if (seed?.trigger.kind !== "first_chat") return null;
  return {
    templateId: seed.templateId,
    titleKo: seed.titleKo,
    whenKo: seed.trigger.whenKo,
    suggestedRoutine: {
      routineId: `${seed.templateId}_follow_up`,
      title: `${seed.titleKo} 확인 루틴`,
      triggerKind: "cron",
      cron: "0 9 * * 1-5",
      promptMd: seed.instructionsMd,
    },
  };
}

export const BUILTIN_ROLE_PACKS: readonly ScenarioPackV1[] = Object.freeze(
  [
    {
      schema: "afdesk.scenario-pack" as const,
      version: 1 as const,
      packId: "qa_engineer",
      packVersion: 1,
      title: "QA Engineer Bot",
      summary:
        "Verifies test reproduction, reports verifiedScope vs unverifiedScope, and requires owner signoff.",
      category: "coding" as const,
      domain: "custom" as const,
      executionProfile: "standard" as const,
      instructionsMd:
        "Run read-only inspections and scratch reproductions. Always separate verifiedScope and unverifiedScope; af run.done remains coding truth.",
      setupNoteMd: "Connect target repo for inspection.",
      sampleOutputMd: "QA Report (verifiedScope / unverifiedScope)",
      skills: [BUILTIN_SKILL_PINS["bug-reproduction"]],
      routines: [
        {
          routineId: "qa_regression_hook",
          title: "QA Regression Webhook",
          triggerKind: "webhook" as const,
          promptMd: "Inspect regression evidence and produce a QA report.",
          paused: true as const,
          authorityCeiling: 0 as const,
        },
      ],
      connectorSlots: [],
      requestedCapabilities: ["fs.read.inspect", "fs.write.scratch"],
      deliverables: [
        {
          deliverableId: "qa_report",
          type: "research_report" as const,
          required: true,
          signoffRequired: true,
        },
      ],
      pinnedLanEndpoints: [],
      autonomyLevel: 0 as const,
      providerBinding: null,
      enabledCapabilities: [] as [],
      execTier: 1 as const,
    },
    {
      schema: "afdesk.scenario-pack" as const,
      version: 1 as const,
      packId: "ci_watch",
      packVersion: 1,
      title: "CI Watch Bot",
      summary:
        "Watches CI workflow failures read-only and summarizes root causes without modifying code.",
      category: "ops_incident" as const,
      domain: "custom" as const,
      executionProfile: "standard" as const,
      instructionsMd:
        "Monitor CI failures read-only and summarize the first failing check and repro command.",
      setupNoteMd: "Attach read-only CI status feed.",
      sampleOutputMd: "CI Failure Digest",
      skills: [BUILTIN_SKILL_PINS["ci-failure-triage"]],
      routines: [
        {
          routineId: "ci_failure_watch",
          title: "CI Failure Watch",
          triggerKind: "watch" as const,
          promptMd: "Summarize new CI failures.",
          paused: true as const,
          authorityCeiling: 1 as const,
        },
      ],
      connectorSlots: [],
      requestedCapabilities: ["connector.ops.read"],
      deliverables: [
        {
          deliverableId: "ci_watch_report",
          type: "research_report" as const,
          required: true,
          signoffRequired: false,
        },
      ],
      pinnedLanEndpoints: [],
      autonomyLevel: 0 as const,
      providerBinding: null,
      enabledCapabilities: [] as [],
      execTier: 1 as const,
    },
    {
      schema: "afdesk.scenario-pack" as const,
      version: 1 as const,
      packId: "review_buddy",
      packVersion: 1,
      title: "Review Buddy Bot",
      summary: "Prepares read-only PR review drafts without editing repository files.",
      category: "coding" as const,
      domain: "custom" as const,
      executionProfile: "standard" as const,
      instructionsMd: "Inspect PR diffs read-only and draft review feedback for owner signoff.",
      setupNoteMd: "Authorize read-only repo inspection.",
      sampleOutputMd: "PR Review Draft",
      skills: [BUILTIN_SKILL_PINS["pr-review-checklist"]],
      routines: [
        {
          routineId: "pr_review_webhook",
          title: "PR Review Webhook",
          triggerKind: "webhook" as const,
          promptMd: "Draft PR review checklist.",
          paused: true as const,
          authorityCeiling: 0 as const,
        },
      ],
      connectorSlots: [],
      requestedCapabilities: ["fs.read.inspect"],
      deliverables: [
        {
          deliverableId: "review_draft",
          type: "research_report" as const,
          required: true,
          signoffRequired: false,
        },
      ],
      pinnedLanEndpoints: [],
      autonomyLevel: 0 as const,
      providerBinding: null,
      enabledCapabilities: [] as [],
      execTier: 1 as const,
    },
    {
      schema: "afdesk.scenario-pack" as const,
      version: 1 as const,
      packId: "release_notes",
      packVersion: 1,
      title: "Release Notes Bot",
      summary: "Drafts owner-reviewed release notes from merged PRs.",
      category: "content" as const,
      domain: "custom" as const,
      executionProfile: "standard" as const,
      instructionsMd: "Summarize merged changes into user-facing release notes for owner signoff.",
      setupNoteMd: "Select target release branch.",
      sampleOutputMd: "Release Notes Draft",
      skills: [BUILTIN_SKILL_PINS["release-notes-style"]],
      routines: [
        {
          routineId: "release_notes_cron",
          title: "Release Notes Draft",
          triggerKind: "cron" as const,
          cron: "0 11 * * 5",
          timezone: "UTC",
          promptMd: "Draft release notes for merged PRs.",
          paused: true as const,
          authorityCeiling: 0 as const,
        },
      ],
      connectorSlots: [],
      requestedCapabilities: ["fs.read.inspect", "fs.write.scratch"],
      deliverables: [
        {
          deliverableId: "release_notes_doc",
          type: "research_report" as const,
          required: true,
          signoffRequired: true,
        },
      ],
      pinnedLanEndpoints: [],
      autonomyLevel: 0 as const,
      providerBinding: null,
      enabledCapabilities: [] as [],
      execTier: 1 as const,
    },
    {
      schema: "afdesk.scenario-pack" as const,
      version: 1 as const,
      packId: "standup",
      packVersion: 1,
      title: "Standup Bot",
      summary: "Compiles daily standup notes from local activity and usage telemetry.",
      category: "research_watch" as const,
      domain: "research" as const,
      executionProfile: "standard" as const,
      instructionsMd: "Prepare concise daily standup summaries from local records.",
      setupNoteMd: "Enable weekday schedule when ready.",
      sampleOutputMd: "Daily Standup Summary",
      skills: [BUILTIN_SKILL_PINS["status-brief"]],
      routines: [
        {
          routineId: "weekday_standup",
          title: "Weekday Standup",
          triggerKind: "cron" as const,
          cron: "0 9 * * 1-5",
          timezone: "UTC",
          promptMd: "Summarize yesterday, today, and blockers.",
          paused: true as const,
          authorityCeiling: 0 as const,
        },
      ],
      connectorSlots: [],
      requestedCapabilities: ["telemetry.read.usage"],
      deliverables: [
        {
          deliverableId: "standup_report",
          type: "research_report" as const,
          required: true,
          signoffRequired: false,
        },
      ],
      pinnedLanEndpoints: [],
      autonomyLevel: 0 as const,
      providerBinding: null,
      enabledCapabilities: [] as [],
      execTier: 1 as const,
    },
    {
      schema: "afdesk.scenario-pack" as const,
      version: 1 as const,
      packId: "docs_helper",
      packVersion: 1,
      title: "Docs Helper Bot",
      summary:
        "Drafts documentation updates in scratch and delegates repository edits exclusively via af.",
      category: "coding" as const,
      domain: "custom" as const,
      executionProfile: "af_delegate_only" as const,
      instructionsMd:
        "Draft doc improvements and delegate repository edits exclusively via af_delegate after owner approval.",
      setupNoteMd: "Authorize target project for af_delegate.",
      sampleOutputMd: "Docs Draft & af Delegation Brief",
      skills: [BUILTIN_SKILL_PINS["docs-upkeep-audit"]],
      routines: [],
      connectorSlots: [],
      requestedCapabilities: ["fs.read.inspect", "fs.write.scratch", "af.delegate"],
      deliverables: [
        {
          deliverableId: "docs_af_run",
          type: "af_run" as const,
          required: true,
          signoffRequired: false,
        },
      ],
      pinnedLanEndpoints: [],
      autonomyLevel: 0 as const,
      providerBinding: null,
      enabledCapabilities: [] as [],
      execTier: 2 as const,
    },
  ].map((p) => Object.freeze(ScenarioPackV1Schema.parse(p))),
);
