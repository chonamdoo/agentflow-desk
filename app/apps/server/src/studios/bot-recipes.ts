import { createHash, randomBytes, timingSafeEqual } from "node:crypto";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { z } from "zod";
import { badRequest, conflict, notFound } from "../services/errors";
import type { StudioStore } from "./studio-store";
import {
  DeliverableKindSchema,
  hasControlChars,
  SafeFilenameSchema,
  type StudioCategory,
  StudioCategorySchema,
  StudioIdSchema,
} from "./studio-types";

export const TEXT_TEMPLATE_MIMES = [
  "text/markdown",
  "text/plain",
  "application/json",
  "text/csv",
] as const;

export const TextTemplateMimeSchema = z.enum(TEXT_TEMPLATE_MIMES);

export const BOT_TARGET_PLATFORMS = [
  "youtube_shorts",
  "youtube_longform",
  "instagram",
  "threads",
  "tiktok",
  "naver_blog",
  "x",
  "telegram",
  "slack",
  "web",
  "custom",
] as const;

export type BotTargetPlatform = (typeof BOT_TARGET_PLATFORMS)[number];

export const BotTargetPlatformSchema = z.enum(BOT_TARGET_PLATFORMS);

const LOCALE_CODE_RE = /^[a-z]{2,3}(?:-[A-Z]{2})?$/;

export const LocaleCodeSchema = z
  .string()
  .trim()
  .regex(LOCALE_CODE_RE, "Locale must be a valid language tag such as ko, ja, en, or ko-KR");

function singleLineText(min: number, max: number) {
  return z
    .string()
    .trim()
    .min(min)
    .max(max)
    .refine((v) => !hasControlChars(v), "Text must not contain control characters");
}

function multiLineText(min: number, max: number) {
  return z
    .string()
    .trim()
    .min(min)
    .max(max)
    .refine((v) => !hasControlChars(v, true), "Text must not contain control characters");
}

export const MAX_CUSTOM_RECIPES = 100;
const RECIPES_FILENAME = "bot-recipes.json";
const MAX_RECIPES_FILE_BYTES = 4 * 1024 * 1024;

export const ArtifactTemplateSchema = z
  .object({
    filename: SafeFilenameSchema,
    kind: DeliverableKindSchema,
    mimeType: TextTemplateMimeSchema,
    initialContent: multiLineText(1, 8000),
    unverifiedReason: multiLineText(1, 500),
  })
  .strict();

export type ArtifactTemplate = z.infer<typeof ArtifactTemplateSchema>;

export const BotRecipeSchema = z
  .object({
    id: StudioIdSchema,
    name: singleLineText(1, 120),
    category: StudioCategorySchema,
    description: multiLineText(1, 600),
    targetPlatforms: z.array(BotTargetPlatformSchema).min(1).max(12),
    locales: z.array(LocaleCodeSchema).min(1).max(12),
    pipelineStages: z.array(singleLineText(1, 80)).min(1).max(16),
    criteriaMarkdown: multiLineText(1, 8000),
    artifactTemplates: z.array(ArtifactTemplateSchema).min(1).max(16),
    qaChecks: z.array(singleLineText(1, 160)).min(1).max(20),
    isBuiltIn: z.boolean(),
    clonedFrom: StudioIdSchema.optional(),
    createdAt: z.string().datetime(),
    updatedAt: z.string().datetime(),
  })
  .strict();

export type BotRecipe = z.infer<typeof BotRecipeSchema>;

const CustomRecipeCatalogSchema = z
  .object({
    schema: z.literal(1),
    recipes: z.array(BotRecipeSchema).max(MAX_CUSTOM_RECIPES),
  })
  .strict();

type CustomRecipeCatalog = z.infer<typeof CustomRecipeCatalogSchema>;

export const CreateBotRecipeRequestSchema = z
  .object({
    id: StudioIdSchema.optional(),
    name: singleLineText(1, 120),
    category: StudioCategorySchema.default("custom"),
    description: multiLineText(1, 600),
    targetPlatforms: z.array(BotTargetPlatformSchema).min(1).max(12),
    locales: z.array(LocaleCodeSchema).min(1).max(12).default(["ko"]),
    pipelineStages: z.array(singleLineText(1, 80)).min(1).max(16),
    criteriaMarkdown: multiLineText(1, 8000),
    artifactTemplates: z.array(ArtifactTemplateSchema).min(1).max(16),
    qaChecks: z.array(singleLineText(1, 160)).min(1).max(20),
  })
  .strict();

export type CreateBotRecipeRequest = z.infer<typeof CreateBotRecipeRequestSchema>;

export const CloneBotRecipeRequestSchema = z
  .object({
    id: StudioIdSchema.optional(),
    name: singleLineText(1, 120).optional(),
    category: StudioCategorySchema.optional(),
    description: multiLineText(1, 600).optional(),
    targetPlatforms: z.array(BotTargetPlatformSchema).min(1).max(12).optional(),
    locales: z.array(LocaleCodeSchema).min(1).max(12).optional(),
    pipelineStages: z.array(singleLineText(1, 80)).min(1).max(16).optional(),
    criteriaMarkdown: multiLineText(1, 8000).optional(),
    qaChecks: z.array(singleLineText(1, 160)).min(1).max(20).optional(),
  })
  .strict();

export type CloneBotRecipeRequest = z.infer<typeof CloneBotRecipeRequestSchema>;

export const ListRecipesQuerySchema = z
  .object({
    category: StudioCategorySchema.optional(),
    platform: BotTargetPlatformSchema.optional(),
    locale: LocaleCodeSchema.optional(),
    q: z.string().max(160).optional(),
  })
  .strict();

export type ListRecipesQuery = z.infer<typeof ListRecipesQuerySchema>;

export const PortableBotRecipePayloadSchema = z
  .object({
    name: singleLineText(1, 120),
    category: StudioCategorySchema,
    description: multiLineText(1, 600),
    targetPlatforms: z.array(BotTargetPlatformSchema).min(1).max(12),
    locales: z.array(LocaleCodeSchema).min(1).max(12),
    pipelineStages: z.array(singleLineText(1, 80)).min(1).max(16),
    criteriaMarkdown: multiLineText(1, 8000),
    artifactTemplates: z.array(ArtifactTemplateSchema).min(1).max(16),
    qaChecks: z.array(singleLineText(1, 160)).min(1).max(20),
  })
  .strict();

export type PortableBotRecipePayload = z.infer<typeof PortableBotRecipePayloadSchema>;

export const PortableBotRecipeBundleSchema = z
  .object({
    schema: z.literal(1),
    kind: z.literal("agentflow.studio.bot_recipe"),
    exportedAt: z.string().datetime(),
    redactions: z
      .object({
        localPaths: z.number().int().nonnegative(),
        privateUrls: z.number().int().nonnegative(),
        studioIds: z.number().int().nonnegative(),
      })
      .strict(),
    recipe: PortableBotRecipePayloadSchema,
    sha256: z.string().regex(/^[0-9a-f]{64}$/),
  })
  .strict();

export type PortableBotRecipeBundle = z.infer<typeof PortableBotRecipeBundleSchema>;

export const ImportPortableRecipeRequestSchema = z.union([
  PortableBotRecipeBundleSchema,
  z
    .object({
      bundle: PortableBotRecipeBundleSchema,
      id: StudioIdSchema.optional(),
      name: singleLineText(1, 120).optional(),
    })
    .strict(),
]);

export type ImportPortableRecipeRequest = z.infer<typeof ImportPortableRecipeRequestSchema>;

const SECRET_TOKEN_PATTERNS: ReadonlyArray<{ kind: string; pattern: RegExp }> = [
  { kind: "github_token", pattern: /\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}\b/ },
  { kind: "github_pat", pattern: /\bgithub_pat_[A-Za-z0-9_]{20,}\b/ },
  { kind: "gitlab_pat", pattern: /\bglpat-[A-Za-z0-9_-]{16,}\b/ },
  { kind: "api_sk_token", pattern: /\bsk-(?:proj-|ant-|live-|test-)?[A-Za-z0-9_-]{16,}\b/ },
  { kind: "stripe_key", pattern: /\b(?:sk|rk)_(?:live|test)_[A-Za-z0-9]{16,}\b/ },
  { kind: "xai_token", pattern: /\bxai-[A-Za-z0-9_-]{16,}\b/ },
  { kind: "aws_access_key", pattern: /\b(?:AKIA|ASIA)[0-9A-Z]{16}\b/ },
  { kind: "google_api_key", pattern: /\bAIza[0-9A-Za-z_-]{35}\b/ },
  { kind: "hf_token", pattern: /\bhf_[A-Za-z0-9]{20,}\b/ },
  { kind: "npm_token", pattern: /\bnpm_[A-Za-z0-9]{20,}\b/ },
  { kind: "pem_private_key", pattern: /-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----/ },
  {
    kind: "jwt_token",
    pattern: /\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b/,
  },
  {
    kind: "bearer_token",
    pattern:
      /(?:(?:Authorization|Proxy-Authorization)\s*:\s*Bearer\s+[A-Za-z0-9._~+/=-]{8,}|\bBearer\s+(?=[A-Za-z0-9._~+/=-]*[0-9._+/=-])[A-Za-z0-9._~+/=-]{12,})\b/i,
  },
  {
    kind: "basic_auth",
    pattern:
      /(?:(?:Authorization|Proxy-Authorization)\s*:\s*Basic\s+[A-Za-z0-9+/]{8,}={0,2}|\bBasic\s+(?=[A-Za-z0-9+/]*[0-9+/=])[A-Za-z0-9+/]{16,}={0,2})\b/,
  },
  { kind: "slack_token", pattern: /\bxox[baprs]-[A-Za-z0-9-]{10,}\b/ },
  { kind: "url_credentials", pattern: /\b[a-z][a-z0-9+.-]*:\/\/[^/\s:@]*:[^/\s@]+@/i },
];

const PRIVATE_HOST_EXPR =
  "(?:localhost|127(?:\\.\\d{1,3}){3}|0\\.0\\.0\\.0|\\[::1\\]|\\[::\\]|\\[::ffff:[^\\]]+\\]|\\[f[cd][0-9a-f]{2}:[^\\]]+\\]|\\[fe[89ab][0-9a-f]:[^\\]]+\\]|10(?:\\.\\d{1,3}){3}|192\\.168(?:\\.\\d{1,3}){2}|172\\.(?:1[6-9]|2\\d|3[01])(?:\\.\\d{1,3}){2}|100\\.(?:6[4-9]|[7-9]\\d|1[01]\\d|12[0-7])(?:\\.\\d{1,3}){2}|169\\.254(?:\\.\\d{1,3}){2}|0x[0-9a-f]{6,8}|\\d{8,10}|[a-zA-Z0-9.-]+\\.(?:local|internal|lan|home\\.arpa|localhost))";

const PRIVATE_URL_RE = new RegExp(
  `\\b(?:https?|wss?|ftp|postgres(?:ql)?|redis|rediss|mongodb(?:\\+srv)?|amqps?):\\/\\/(?:[^/\\s@]+@)?${PRIVATE_HOST_EXPR}(?::\\d+)?(?:\\/[^\\s"'\`<>|)\\]}]*)?`,
  "gi",
);

const PRIVATE_BARE_HOST_PORT_RE = new RegExp(
  `(?<![A-Za-z0-9._@/-])${PRIVATE_HOST_EXPR}:\\d{2,5}(?:\\/[^\\s"'\`<>|)\\]}]*)?`,
  "gi",
);

const FILE_URL_RE = /\bfile:\/\/[^\s"'`<>|)\]}]+/gi;
const POSIX_LOCAL_PATH_RE =
  /(?<![A-Za-z0-9._-])(?:\/(?:Users|home|root|private|var|tmp|etc|opt|Volumes|mnt|srv|data|workspace|media)\/[^\s"'`<>|)\]}]+|~\/[^\s"'`<>|)\]}]+|\$(?:HOME|\{HOME\})\/[^\s"'`<>|)\]}]+)/g;
const WINDOWS_LOCAL_PATH_RE =
  /(?<![A-Za-z0-9._-])(?:[A-Za-z]:[\\/][^\s"'`<>|)\]}]+|\\\\[A-Za-z0-9._-]+\\[^\s"'`<>|)\]}]+|%(?:USERPROFILE|APPDATA|LOCALAPPDATA)%[\\/][^\s"'`<>|)\]}]+)/gi;
const SCOPED_STUDIO_ID_RE =
  /(?<![A-Za-z0-9_-])(?:tpl-[a-z0-9][a-z0-9_-]{2,60}|(?:studio|sess|art|ev)-(?:[0-9a-f]{8,64}|[a-z0-9_-]*\d[a-z0-9_-]{1,60}))(?![A-Za-z0-9_-])/gi;

function escapeRegexLiteral(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function detectSecretToken(text: string): string | null {
  for (const { kind, pattern } of SECRET_TOKEN_PATTERNS) {
    if (pattern.test(text)) return kind;
  }
  return null;
}

function detectUnsanitizedLocalOrPrivate(text: string): string | null {
  PRIVATE_URL_RE.lastIndex = 0;
  if (PRIVATE_URL_RE.test(text)) return "private_url";
  PRIVATE_BARE_HOST_PORT_RE.lastIndex = 0;
  if (PRIVATE_BARE_HOST_PORT_RE.test(text)) return "private_url";
  FILE_URL_RE.lastIndex = 0;
  if (FILE_URL_RE.test(text)) return "local_path";
  POSIX_LOCAL_PATH_RE.lastIndex = 0;
  if (POSIX_LOCAL_PATH_RE.test(text)) return "local_path";
  WINDOWS_LOCAL_PATH_RE.lastIndex = 0;
  if (WINDOWS_LOCAL_PATH_RE.test(text)) return "local_path";
  return null;
}

function assertNoSecretsInRecipeFields(
  fields: readonly string[],
  action: "export" | "import",
): void {
  for (const field of fields) {
    const found = detectSecretToken(field);
    if (found) {
      throw badRequest(
        `Recipe contains secret-shaped token (${found}) and cannot be ${action}ed`,
        "recipe_secret_detected",
      );
    }
  }
}

function assertNoUnsanitizedRefsInImport(fields: readonly string[]): void {
  for (const field of fields) {
    const found = detectUnsanitizedLocalOrPrivate(field);
    if (found) {
      throw badRequest(
        `Portable recipe contains unsanitized ${found} and cannot be imported`,
        "recipe_unsanitized_content",
      );
    }
  }
}

function buildKnownStudioIdPattern(knownStudioIds: readonly string[]): RegExp | null {
  const candidates = knownStudioIds.filter((id) => id.length >= 6 || /[-_\d]/.test(id));
  if (candidates.length === 0) return null;
  const sorted = [...new Set(candidates)].sort((a, b) => b.length - a.length);
  return new RegExp(
    `(?<![A-Za-z0-9_-])(?:${sorted.map(escapeRegexLiteral).join("|")})(?![A-Za-z0-9_-])`,
    "g",
  );
}

function collectRecipeTextFields(recipe: PortableBotRecipePayload): string[] {
  const fields: string[] = [
    recipe.name,
    recipe.description,
    ...recipe.pipelineStages,
    recipe.criteriaMarkdown,
    ...recipe.qaChecks,
  ];
  for (const tpl of recipe.artifactTemplates) {
    fields.push(tpl.filename, tpl.initialContent, tpl.unverifiedReason);
  }
  return fields;
}

function canonicalPortableRecipeSha256(payload: PortableBotRecipePayload): string {
  const normalized = PortableBotRecipePayloadSchema.parse(payload);
  return createHash("sha256").update(JSON.stringify(normalized), "utf8").digest("hex");
}

function hexDigestsEqual(a: string, b: string): boolean {
  if (a.length !== b.length) return false;
  return timingSafeEqual(Buffer.from(a, "utf8"), Buffer.from(b, "utf8"));
}

interface RedactionCounters {
  localPaths: number;
  privateUrls: number;
  studioIds: number;
}

function sanitizeRecipeText(
  input: string,
  knownStudioIdPattern: RegExp | null,
  counters: RedactionCounters,
): string {
  let out = input;
  out = out.replace(PRIVATE_URL_RE, () => {
    counters.privateUrls += 1;
    return "<PRIVATE_URL>";
  });
  out = out.replace(PRIVATE_BARE_HOST_PORT_RE, () => {
    counters.privateUrls += 1;
    return "<PRIVATE_URL>";
  });
  out = out.replace(FILE_URL_RE, () => {
    counters.localPaths += 1;
    return "<LOCAL_PATH>";
  });
  out = out.replace(POSIX_LOCAL_PATH_RE, () => {
    counters.localPaths += 1;
    return "<LOCAL_PATH>";
  });
  out = out.replace(WINDOWS_LOCAL_PATH_RE, () => {
    counters.localPaths += 1;
    return "<LOCAL_PATH>";
  });
  if (knownStudioIdPattern) {
    out = out.replace(knownStudioIdPattern, () => {
      counters.studioIds += 1;
      return "<STUDIO_ID>";
    });
  }
  out = out.replace(SCOPED_STUDIO_ID_RE, () => {
    counters.studioIds += 1;
    return "<STUDIO_ID>";
  });
  return out;
}

function sanitizeTemplateFilename(
  filename: string,
  knownStudioIds: readonly string[],
  counters: RedactionCounters,
): string {
  let out = filename;
  const candidates = knownStudioIds.filter((id) => id.length >= 6 || /[-_\d]/.test(id));
  if (candidates.length > 0) {
    const sorted = [...new Set(candidates)].sort((a, b) => b.length - a.length);
    const pattern = new RegExp(sorted.map(escapeRegexLiteral).join("|"), "g");
    out = out.replace(pattern, () => {
      counters.studioIds += 1;
      return "studio";
    });
  }
  out = out.replace(SCOPED_STUDIO_ID_RE, () => {
    counters.studioIds += 1;
    return "studio";
  });
  return out;
}

const BUILTIN_TIMESTAMP = "2026-11-24T00:00:00.000Z";

export const BUILTIN_BOT_RECIPES: readonly BotRecipe[] = [
  {
    id: "shorts-video-qa",
    name: "쇼츠·릴스 영상 렌더 & 프레임 QA",
    category: "shorts",
    description:
      "60초 세로형 쇼츠·릴스 영상 렌더링 후 타임스탬프 프레임 콘택트시트 육안 검수와 문제 구간 재렌더를 자동 추적합니다.",
    targetPlatforms: ["youtube_shorts", "instagram", "tiktok"],
    locales: ["ko", "en"],
    pipelineStages: ["스카우트", "대본·컷분할", "렌더", "프레임 육안 QA", "재렌더·게시 승인"],
    criteriaMarkdown: [
      "# 기준표 — 쇼츠·릴스 프레임 QA",
      "",
      "- 자막 안전 영역(하단 240px, 우측 120px) 침범 금지",
      "- 전환 구간(예: 0:05.8, 34.301s seg 20) 립싱크·프레임 깨짐 육안 확인 필수",
      "- 외부 음원/효과음 라이선스는 사람 확인 전까지 미검증 상태 유지",
    ].join("\n"),
    artifactTemplates: [
      {
        filename: "기준표.md",
        kind: "criteria",
        mimeType: "text/markdown",
        initialContent: "# 기준표\n\n- 해상도: 1080x1920 30fps\n- 육안 검수 통과 전 게시 금지\n",
        unverifiedReason: "채널별 최신 안전 영역·오디오 기준 확인 필요",
      },
      {
        filename: "진행.md",
        kind: "report",
        mimeType: "text/markdown",
        initialContent: "# 진행 현황\n\n- [ ] 스카우트\n- [ ] 렌더\n- [ ] 프레임 육안 QA\n",
        unverifiedReason: "타임스탬프 프레임 육안 검수 미완료",
      },
      {
        filename: "final_receipt.json",
        kind: "receipt",
        mimeType: "application/json",
        initialContent: JSON.stringify({ status: "pending_human_qa", segmentsChecked: 0 }, null, 2),
        unverifiedReason: "최종 렌더 영수증 및 라이선스 수치 미검증",
      },
    ],
    qaChecks: [
      "타임스탬프별 콘택트시트 프레임 깨짐 없음",
      "자막 줄바꿈·오탈자·안전 영역 준수",
      "BGM/효과음 라이선스 원문 확인 완료",
    ],
    isBuiltIn: true,
    createdAt: BUILTIN_TIMESTAMP,
    updatedAt: BUILTIN_TIMESTAMP,
  },
  {
    id: "animation-recipe-multilingual",
    name: "애니메이션 스토리보드 & 다국어 로컬라이징",
    category: "shorts",
    description:
      "캐릭터 시트·스토리보드 기반 애니메이션 에피소드 제작 및 한·일·영 다국어 계정용 자막/더빙 로컬라이징 레시피입니다.",
    targetPlatforms: ["youtube_shorts", "instagram", "tiktok", "x"],
    locales: ["ko", "ja", "en"],
    pipelineStages: ["컨셉·시트", "스토리보드", "컷 렌더", "다국어 현지화", "검수·게시"],
    criteriaMarkdown: [
      "# 기준표 — 애니메이션 다국어 로컬라이징",
      "",
      "- 캐릭터 외형·팔레트 일관성 시트 기준 준수",
      "- 한국어/일본어 의성어·어조 자연스러움 원어민 기준 검수",
      "- 국가별 금지 표현·상표 노출 점검",
    ].join("\n"),
    artifactTemplates: [
      {
        filename: "기준표.md",
        kind: "criteria",
        mimeType: "text/markdown",
        initialContent: "# 애니메이션 다국어 기준표\n\n- 기본 로캘: ko, ja, en\n",
        unverifiedReason: "다국어 용어집 및 캐릭터 시트 일치 여부 확인 필요",
      },
      {
        filename: "진행.md",
        kind: "report",
        mimeType: "text/markdown",
        initialContent: "# 제작 진행\n\n- [ ] ko 원고\n- [ ] ja 현지화\n- [ ] 콘택트시트 QA\n",
        unverifiedReason: "현지화 번역 및 컷 일관성 미검증",
      },
      {
        filename: "_게시이력.json",
        kind: "history",
        mimeType: "application/json",
        initialContent: JSON.stringify({ accounts: ["ko", "ja"], published: [] }, null, 2),
        unverifiedReason: "다국어 계정별 게시 일정 및 링크 미확인",
      },
    ],
    qaChecks: [
      "캐릭터 비율·의상·배경 일관성 확인",
      "한·일 자막 줄 길이 및 어조 검수",
      "계정별 중복 업로드 방지 확인",
    ],
    isBuiltIn: true,
    createdAt: BUILTIN_TIMESTAMP,
    updatedAt: BUILTIN_TIMESTAMP,
  },
  {
    id: "sns-cardnews-carousel",
    name: "인스타·스레드·틱톡 카드뉴스 4x2 캐러셀",
    category: "sns_marketing",
    description:
      "4x2 슬라이드 그리드 시안 생성과 외부 사진 라이선스·반응 수치 미검증 명시 게이트를 강제하는 SNS 카드뉴스 봇 레시피입니다.",
    targetPlatforms: ["instagram", "threads", "tiktok"],
    locales: ["ko"],
    pipelineStages: ["주제 선정", "8장 카피 구성", "4x2 그리드 시안", "라이선스·수치 검수", "발행"],
    criteriaMarkdown: [
      "# 기준표 — SNS 카드뉴스 4x2 캐러셀",
      "",
      "- 1번 표지 훅 문구 18자 이내, 본문 슬라이드 가독성 확보",
      "- 외부 사진·도표 출처와 상업적 라이선스는 사람 확인 전까지 반드시 미검증 유지",
      "- 예상 도달률/반응 수치는 추정치로 표기하고 자동 확정 금지",
    ].join("\n"),
    artifactTemplates: [
      {
        filename: "기준표.md",
        kind: "criteria",
        mimeType: "text/markdown",
        initialContent: "# 카드뉴스 4x2 기준표\n\n- 1080x1350 8슬라이드 구성\n",
        unverifiedReason: "외부 사진 라이선스 및 브랜드 톤 최종 확인 필요",
      },
      {
        filename: "_게시이력.json",
        kind: "history",
        mimeType: "application/json",
        initialContent: JSON.stringify(
          { platforms: ["instagram", "threads", "tiktok"], posts: [] },
          null,
          2,
        ),
        unverifiedReason: "외부 사진 라이선스·반응 수치 미검증 게이트 대기",
      },
      {
        filename: "final_receipt.json",
        kind: "receipt",
        mimeType: "application/json",
        initialContent: JSON.stringify({ slides: 8, licenseVerified: false }, null, 2),
        unverifiedReason: "외부 사진 라이선스 및 인용 수치 사람 확인 필수",
      },
    ],
    qaChecks: [
      "4x2 슬라이드 전체 타이포그래피·여백 점검",
      "외부 사진 출처 및 상업 이용 라이선스 확인",
      "반응 수치·통계 인용 원문 대조 완료",
    ],
    isBuiltIn: true,
    createdAt: BUILTIN_TIMESTAMP,
    updatedAt: BUILTIN_TIMESTAMP,
  },
  {
    id: "editorial-blog-briefing",
    name: "네이버 블로그·에디토리얼 공식가 브리핑",
    category: "blog_cardnews",
    description:
      "네이버 블로그·웹 에디토리얼 원고와 공식가/스펙 요약 카드를 작성하고 공식 출처 스크린샷 증빙을 묶어 검수합니다.",
    targetPlatforms: ["naver_blog", "web", "instagram"],
    locales: ["ko"],
    pipelineStages: ["공식 출처 수집", "원고 초안", "요약 카드 생성", "출처 스크린샷 대조", "발행"],
    criteriaMarkdown: [
      "# 기준표 — 에디토리얼·공식가 브리핑",
      "",
      "- 가격·스펙·일정은 공식 발표 페이지 스크린샷 증빙 필수",
      "- 검색 키워드 자연 배치 및 과장 문구 배제",
      "- 출처 미확인 수치는 게시 승인 차단",
    ].join("\n"),
    artifactTemplates: [
      {
        filename: "기준표.md",
        kind: "criteria",
        mimeType: "text/markdown",
        initialContent: "# 에디토리얼 브리핑 기준표\n\n- 공식 출처 스크린샷 1건 이상 첨부 필수\n",
        unverifiedReason: "공식가 및 스펙 원문 스크린샷 대조 필요",
      },
      {
        filename: "진행.md",
        kind: "report",
        mimeType: "text/markdown",
        initialContent: "# 원고 진행\n\n- [ ] 공식 출처 캡처\n- [ ] 요약 카드\n- [ ] SEO 점검\n",
        unverifiedReason: "공식 출처 대조 미완료",
      },
      {
        filename: "_게시이력.json",
        kind: "history",
        mimeType: "application/json",
        initialContent: JSON.stringify({ channel: "naver_blog", drafts: [] }, null, 2),
        unverifiedReason: "발행 링크 및 가격 표기 검증 대기",
      },
    ],
    qaChecks: [
      "공식 발표 가격·스펙 스크린샷 일치 여부",
      "네이버 블로그 모바일 가독성 및 이미지 alt 확인",
      "광고·제휴 고지 문구 누락 여부 점검",
    ],
    isBuiltIn: true,
    createdAt: BUILTIN_TIMESTAMP,
    updatedAt: BUILTIN_TIMESTAMP,
  },
  {
    id: "longform-explainer",
    name: "롱폼 다큐·건축/공학 해설 & 9:16 쇼츠 파생",
    category: "longform",
    description:
      "10~30분 롱폼 다큐멘터리·건축/공학 심층 해설 제작 후 핵심 구간을 9:16 쇼츠로 파생하는 멀티포맷 봇 레시피입니다.",
    targetPlatforms: ["youtube_longform", "youtube_shorts"],
    locales: ["ko", "en"],
    pipelineStages: [
      "스카우트·문헌조사",
      "챕터 대본",
      "도면·시각화",
      "롱폼 편집 QA",
      "9:16 쇼츠 파생",
    ],
    criteriaMarkdown: [
      "# 기준표 — 롱폼 다큐·공학 해설",
      "",
      "- 수치·연도·인물·도면 인용은 1차 문헌 근거 필수",
      "- 롱폼 챕터별 핵심 45초 구간을 9:16 쇼츠 클립으로 파생",
      "- 저작권 자료 사용 범위 사람 최종 확인 필수",
    ].join("\n"),
    artifactTemplates: [
      {
        filename: "기준표.md",
        kind: "criteria",
        mimeType: "text/markdown",
        initialContent: "# 롱폼 해설 기준표\n\n- 16:9 본편 + 9:16 파생 쇼츠 2편\n",
        unverifiedReason: "건축/공학 수치 및 1차 문헌 검증 필요",
      },
      {
        filename: "scout_ep01.json",
        kind: "data",
        mimeType: "application/json",
        initialContent: JSON.stringify({ episode: 1, sources: [], verified: false }, null, 2),
        unverifiedReason: "스카우트 출처 목록 팩트체크 미완료",
      },
      {
        filename: "final_receipt.json",
        kind: "receipt",
        mimeType: "application/json",
        initialContent: JSON.stringify({ longformReady: false, derivedShorts: 0 }, null, 2),
        unverifiedReason: "본편 및 파생 쇼츠 최종 검수 미완료",
      },
    ],
    qaChecks: [
      "도면·수치·연표 1차 자료 대조 완료",
      "챕터 타임코드 및 참고문헌 표기 점검",
      "9:16 파생 쇼츠 크롭·자막 안전 영역 확인",
    ],
    isBuiltIn: true,
    createdAt: BUILTIN_TIMESTAMP,
    updatedAt: BUILTIN_TIMESTAMP,
  },
  {
    id: "research-ops-bot",
    name: "리서치·기획·운영 자동화 봇",
    category: "research_ops",
    description:
      "시장 조사, 경쟁사 모니터링, 공간/일정 리스트 정리 및 주간 운영 리포트를 구조화된 산출물로 관리합니다.",
    targetPlatforms: ["web", "slack", "telegram"],
    locales: ["ko", "en"],
    pipelineStages: ["조사 범위 정의", "데이터 수집", "교차 검증", "브리핑 작성", "운영 승인"],
    criteriaMarkdown: [
      "# 기준표 — 리서치·기획 운영",
      "",
      "- 모든 통계와 가격 데이터는 수집 일자와 출처 URL 기록",
      "- 미확인 추정치와 확정 사실 분리 표기",
      "- 외부 공유 전 담당자 최종 확인 완료 필요",
    ].join("\n"),
    artifactTemplates: [
      {
        filename: "기준표.md",
        kind: "criteria",
        mimeType: "text/markdown",
        initialContent: "# 리서치·운영 기준표\n\n- 사실과 추정 분리 표기 원칙\n",
        unverifiedReason: "조사 기준 및 KPI 정의 확인 필요",
      },
      {
        filename: "진행.md",
        kind: "report",
        mimeType: "text/markdown",
        initialContent: "# 운영 진행 로그\n\n- [ ] 데이터 수집\n- [ ] 교차 검증\n",
        unverifiedReason: "원본 데이터 교차 검증 미완료",
      },
      {
        filename: "closed_spaces.json",
        kind: "data",
        mimeType: "application/json",
        initialContent: JSON.stringify({ checkedAt: null, entries: [] }, null, 2),
        unverifiedReason: "외부 현황 데이터 최신성 미검증",
      },
    ],
    qaChecks: [
      "원천 출처 및 수집 일자 누락 없음",
      "추정치/미검증 항목 경고 표기 확인",
      "운영 공유 대상 권한 및 민감정보 점검",
    ],
    isBuiltIn: true,
    createdAt: BUILTIN_TIMESTAMP,
    updatedAt: BUILTIN_TIMESTAMP,
  },
];

export interface BotRecipeCatalogOptions {
  store: StudioStore;
  now?: () => Date;
}

export class BotRecipeCatalog {
  private readonly store: StudioStore;
  private readonly now: () => Date;
  private customRecipes: BotRecipe[];

  constructor(options: BotRecipeCatalogOptions) {
    this.store = options.store;
    this.now = options.now ?? (() => new Date());
    this.customRecipes = this.loadCustomRecipes();
  }

  private loadCustomRecipes(): BotRecipe[] {
    const filePath = join(this.store.studiosRootDir(), RECIPES_FILENAME);
    if (!existsSync(filePath)) {
      return [];
    }
    const raw = this.store.readContainedFile([], RECIPES_FILENAME, MAX_RECIPES_FILE_BYTES);
    let parsedJson: unknown;
    try {
      parsedJson = JSON.parse(raw.toString("utf8"));
    } catch {
      throw badRequest("Bot recipes catalog is not valid JSON", "corrupt_recipe_catalog");
    }
    const parsed = CustomRecipeCatalogSchema.safeParse(parsedJson);
    if (!parsed.success) {
      throw badRequest("Bot recipes catalog failed schema validation", "corrupt_recipe_catalog");
    }
    return parsed.data.recipes;
  }

  private persistAndCommit(nextRecipes: BotRecipe[]): void {
    const doc: CustomRecipeCatalog = CustomRecipeCatalogSchema.parse({
      schema: 1,
      recipes: nextRecipes,
    });
    const payload = Buffer.from(`${JSON.stringify(doc, null, 2)}\n`, "utf8");
    if (payload.length > MAX_RECIPES_FILE_BYTES) {
      throw badRequest(
        `Bot recipes catalog exceeds maximum size of ${MAX_RECIPES_FILE_BYTES} bytes`,
        "recipe_catalog_too_large",
      );
    }
    this.store.writeContainedFileAtomic([], RECIPES_FILENAME, payload);
    this.customRecipes = nextRecipes;
  }

  private allRecipes(): BotRecipe[] {
    return [...BUILTIN_BOT_RECIPES, ...this.customRecipes];
  }

  listRecipes(filter?: {
    category?: StudioCategory;
    platform?: BotTargetPlatform;
    locale?: string;
    q?: string;
  }): BotRecipe[] {
    const q = filter?.q?.trim().toLowerCase() ?? "";
    const results = this.allRecipes().filter((recipe) => {
      if (filter?.category && recipe.category !== filter.category) return false;
      if (filter?.platform && !recipe.targetPlatforms.includes(filter.platform)) return false;
      if (filter?.locale && !recipe.locales.includes(filter.locale)) return false;
      if (q) {
        const hay = [
          recipe.id,
          recipe.name,
          recipe.description,
          recipe.category,
          ...recipe.targetPlatforms,
          ...recipe.locales,
          ...recipe.pipelineStages,
        ]
          .join(" ")
          .toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
    return structuredClone(results);
  }

  getRecipe(recipeId: string): BotRecipe {
    const validId = StudioIdSchema.safeParse(recipeId);
    if (!validId.success) {
      throw badRequest("Invalid bot recipe identifier", "invalid_recipe_id");
    }
    const found = this.allRecipes().find((r) => r.id === validId.data);
    if (!found) {
      throw notFound(`Bot recipe not found: ${recipeId}`, "recipe_not_found");
    }
    return structuredClone(found);
  }

  createCustomRecipe(rawInput: CreateBotRecipeRequest): BotRecipe {
    const input = CreateBotRecipeRequestSchema.parse(rawInput);
    if (this.customRecipes.length >= MAX_CUSTOM_RECIPES) {
      throw conflict(
        `Custom bot recipe limit reached (${MAX_CUSTOM_RECIPES})`,
        "recipe_limit_exceeded",
      );
    }
    const id = input.id ?? `recipe-${randomBytes(5).toString("hex")}`;
    if (this.allRecipes().some((r) => r.id === id)) {
      throw conflict(`Bot recipe already exists: ${id}`, "recipe_already_exists");
    }
    const iso = this.now().toISOString();
    const created: BotRecipe = {
      id,
      name: input.name,
      category: input.category,
      description: input.description,
      targetPlatforms: [...input.targetPlatforms],
      locales: [...input.locales],
      pipelineStages: [...input.pipelineStages],
      criteriaMarkdown: input.criteriaMarkdown,
      artifactTemplates: structuredClone(input.artifactTemplates),
      qaChecks: [...input.qaChecks],
      isBuiltIn: false,
      createdAt: iso,
      updatedAt: iso,
    };
    const next = [...structuredClone(this.customRecipes), created];
    this.persistAndCommit(next);
    return structuredClone(created);
  }

  cloneRecipe(sourceRecipeId: string, rawOverrides: CloneBotRecipeRequest = {}): BotRecipe {
    const source = this.getRecipe(sourceRecipeId);
    const overrides = CloneBotRecipeRequestSchema.parse(rawOverrides);
    if (this.customRecipes.length >= MAX_CUSTOM_RECIPES) {
      throw conflict(
        `Custom bot recipe limit reached (${MAX_CUSTOM_RECIPES})`,
        "recipe_limit_exceeded",
      );
    }
    const id = overrides.id ?? `${source.id.slice(0, 48)}-${randomBytes(3).toString("hex")}`;
    if (this.allRecipes().some((r) => r.id === id)) {
      throw conflict(`Bot recipe already exists: ${id}`, "recipe_already_exists");
    }
    const iso = this.now().toISOString();
    const cloned: BotRecipe = {
      ...structuredClone(source),
      id,
      name: overrides.name ?? `${source.name} (커스텀)`,
      category: overrides.category ?? source.category,
      description: overrides.description ?? source.description,
      targetPlatforms: overrides.targetPlatforms
        ? [...overrides.targetPlatforms]
        : [...source.targetPlatforms],
      locales: overrides.locales ? [...overrides.locales] : [...source.locales],
      pipelineStages: overrides.pipelineStages
        ? [...overrides.pipelineStages]
        : [...source.pipelineStages],
      criteriaMarkdown: overrides.criteriaMarkdown ?? source.criteriaMarkdown,
      qaChecks: overrides.qaChecks ? [...overrides.qaChecks] : [...source.qaChecks],
      isBuiltIn: false,
      clonedFrom: source.id,
      createdAt: iso,
      updatedAt: iso,
    };
    const next = [...structuredClone(this.customRecipes), cloned];
    this.persistAndCommit(next);
    return structuredClone(cloned);
  }

  exportSanitizedRecipe(recipeId: string): PortableBotRecipeBundle {
    const source = this.getRecipe(recipeId);
    const rawPayload: PortableBotRecipePayload = {
      name: source.name,
      category: source.category,
      description: source.description,
      targetPlatforms: [...source.targetPlatforms],
      locales: [...source.locales],
      pipelineStages: [...source.pipelineStages],
      criteriaMarkdown: source.criteriaMarkdown,
      artifactTemplates: structuredClone(source.artifactTemplates),
      qaChecks: [...source.qaChecks],
    };
    assertNoSecretsInRecipeFields(collectRecipeTextFields(rawPayload), "export");
    const knownStudioIds = this.store.listStudios().studios.map((studio) => studio.id);
    const knownPattern = buildKnownStudioIdPattern(knownStudioIds);
    const counters: RedactionCounters = { localPaths: 0, privateUrls: 0, studioIds: 0 };
    const sanitizedCandidate = {
      name: sanitizeRecipeText(rawPayload.name, knownPattern, counters),
      category: rawPayload.category,
      description: sanitizeRecipeText(rawPayload.description, knownPattern, counters),
      targetPlatforms: rawPayload.targetPlatforms,
      locales: rawPayload.locales,
      pipelineStages: rawPayload.pipelineStages.map((stage) =>
        sanitizeRecipeText(stage, knownPattern, counters),
      ),
      criteriaMarkdown: sanitizeRecipeText(rawPayload.criteriaMarkdown, knownPattern, counters),
      artifactTemplates: rawPayload.artifactTemplates.map((tpl) => ({
        filename: sanitizeTemplateFilename(tpl.filename, knownStudioIds, counters),
        kind: tpl.kind,
        mimeType: tpl.mimeType,
        initialContent: sanitizeRecipeText(tpl.initialContent, knownPattern, counters),
        unverifiedReason: sanitizeRecipeText(tpl.unverifiedReason, knownPattern, counters),
      })),
      qaChecks: rawPayload.qaChecks.map((check) =>
        sanitizeRecipeText(check, knownPattern, counters),
      ),
    };
    const parsedSanitized = PortableBotRecipePayloadSchema.safeParse(sanitizedCandidate);
    if (!parsedSanitized.success) {
      throw badRequest(
        `Sanitized recipe exceeded portable schema constraints: ${z.prettifyError(parsedSanitized.error)}`,
        "recipe_sanitization_overflow",
      );
    }
    const sanitized = parsedSanitized.data;
    assertNoSecretsInRecipeFields(collectRecipeTextFields(sanitized), "export");
    const sha256 = canonicalPortableRecipeSha256(sanitized);
    return PortableBotRecipeBundleSchema.parse({
      schema: 1,
      kind: "agentflow.studio.bot_recipe",
      exportedAt: this.now().toISOString(),
      redactions: counters,
      recipe: sanitized,
      sha256,
    });
  }

  importPortableRecipe(rawInput: ImportPortableRecipeRequest): BotRecipe {
    const parsed = ImportPortableRecipeRequestSchema.safeParse(rawInput);
    if (!parsed.success) {
      throw badRequest(z.prettifyError(parsed.error), "invalid_portable_recipe");
    }
    const bundle = "bundle" in parsed.data ? parsed.data.bundle : parsed.data;
    const overrideId = "bundle" in parsed.data ? parsed.data.id : undefined;
    const overrideName = "bundle" in parsed.data ? parsed.data.name : undefined;
    const expectedSha = canonicalPortableRecipeSha256(bundle.recipe);
    if (!hexDigestsEqual(bundle.sha256, expectedSha)) {
      throw conflict(
        "Portable recipe bundle failed SHA-256 integrity check",
        "recipe_integrity_mismatch",
      );
    }
    const candidateFields = [
      ...collectRecipeTextFields(bundle.recipe),
      ...(overrideId ? [overrideId] : []),
      ...(overrideName ? [overrideName] : []),
    ];
    assertNoSecretsInRecipeFields(candidateFields, "import");
    assertNoUnsanitizedRefsInImport(candidateFields);
    return this.createCustomRecipe({
      ...(overrideId ? { id: overrideId } : {}),
      name: overrideName ?? bundle.recipe.name,
      category: bundle.recipe.category,
      description: bundle.recipe.description,
      targetPlatforms: bundle.recipe.targetPlatforms,
      locales: bundle.recipe.locales,
      pipelineStages: bundle.recipe.pipelineStages,
      criteriaMarkdown: bundle.recipe.criteriaMarkdown,
      artifactTemplates: bundle.recipe.artifactTemplates,
      qaChecks: bundle.recipe.qaChecks,
    });
  }
}
