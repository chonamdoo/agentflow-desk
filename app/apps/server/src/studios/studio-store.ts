import { createHash, randomBytes, timingSafeEqual } from "node:crypto";
import {
  chmodSync,
  closeSync,
  constants,
  existsSync,
  fchmodSync,
  fstatSync,
  fsyncSync,
  lstatSync,
  mkdirSync,
  openSync,
  readFileSync,
  realpathSync,
  renameSync,
  type Stats,
  unlinkSync,
  writeSync,
} from "node:fs";
import { join, resolve, sep } from "node:path";
import { z } from "zod";
import { badRequest, conflict, notFound, ServiceError } from "../services/errors";
import {
  type AttachVisualEvidenceRequest,
  AttachVisualEvidenceRequestSchema,
  type CreateStudioRequest,
  CreateStudioRequestSchema,
  type CreateStudioSessionRequest,
  CreateStudioSessionRequestSchema,
  type DeliverableArtifact,
  type DeliverableMime,
  type HumanSignOffRecord,
  type HumanSignOffRequest,
  HumanSignOffRequestSchema,
  isAllowedDeliverableMime,
  isAllowedVisualEvidenceMime,
  isSafeFilename,
  MAX_ARTIFACT_BYTES,
  MAX_ARTIFACTS_PER_STUDIO,
  MAX_CATALOG_BYTES,
  MAX_EVIDENCE_PER_SESSION,
  MAX_SESSIONS_PER_STUDIO,
  MAX_SIGN_OFF_HISTORY,
  MAX_STUDIOS,
  MAX_TOTAL_EVIDENCE,
  MAX_VISUAL_EVIDENCE_BYTES,
  matchesVisualMagicBytes,
  type RegisterDeliverableRequest,
  RegisterDeliverableRequestSchema,
  type StudioCatalog,
  StudioCatalogSchema,
  type StudioCategory,
  type StudioChannel,
  type StudioDetailResult,
  StudioIdSchema,
  type StudioListResult,
  type StudioPaletteKey,
  type StudioSession,
  type UpdateStudioRequest,
  UpdateStudioRequestSchema,
  type UpdateStudioSessionRequest,
  UpdateStudioSessionRequestSchema,
  type VaultDeliverableEntry,
  type VerificationStatus,
  type VisualEvidenceItem,
  type VisualEvidenceMime,
} from "./studio-types";

const STUDIOS_DIR_NAME = "studios";
const CATALOG_FILENAME = "catalog.json";
const BACKUP_RECIPES_FILENAME = "bot-recipes.json";
const ARTIFACTS_BUCKET = "artifacts";
const EVIDENCE_BUCKET = "evidence";
const MAX_BACKUP_FILES = 2048;
const MAX_BACKUP_FILE_BYTES = Math.max(MAX_ARTIFACT_BYTES, MAX_VISUAL_EVIDENCE_BYTES);
const MAX_BACKUP_TOTAL_BYTES = 64 * 1024 * 1024;
const MAX_BACKUP_RECIPES_BYTES = 4 * 1024 * 1024;
const BACKUP_BASE64_RE = /^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/;
const SAFE_STORAGE_KEY_RE = /^[a-z0-9][a-z0-9._-]{0,127}$/;

const BackupRecipesCatalogEnvelopeSchema = z
  .object({
    schema: z.literal(1),
    recipes: z.array(
      z
        .object({
          id: StudioIdSchema,
          name: z.string().min(1).max(120),
          category: z.string().min(1).max(64),
          artifactTemplates: z.array(z.record(z.string(), z.unknown())).min(1).max(16),
        })
        .passthrough(),
    ),
  })
  .strict();

export const BackupFileEntrySchema = z
  .object({
    relativePath: z.string().min(1).max(260),
    sizeBytes: z.number().int().nonnegative().max(MAX_BACKUP_FILE_BYTES),
    sha256: z.string().regex(/^[0-9a-f]{64}$/),
    contentBase64: z.string().max(Math.ceil((MAX_BACKUP_FILE_BYTES * 4) / 3) + 8),
  })
  .strict();

export type BackupFileEntry = z.infer<typeof BackupFileEntrySchema>;

export const StudioBackupBundleSchema = z
  .object({
    schema: z.literal(1),
    kind: z.literal("agentflow.studio.backup_manifest"),
    scopeStudioId: StudioIdSchema.nullable(),
    createdAt: z.string().datetime(),
    fileCount: z.number().int().nonnegative().max(MAX_BACKUP_FILES),
    totalBytes: z.number().int().nonnegative().max(MAX_BACKUP_TOTAL_BYTES),
    files: z.array(BackupFileEntrySchema).max(MAX_BACKUP_FILES),
    manifestSha256: z.string().regex(/^[0-9a-f]{64}$/),
  })
  .strict();

export type StudioBackupBundle = z.infer<typeof StudioBackupBundleSchema>;

export interface BackupVerificationError {
  code:
    | "invalid_schema"
    | "count_mismatch"
    | "total_bytes_mismatch"
    | "path_escape"
    | "scope_violation"
    | "duplicate_path"
    | "unsorted_manifest"
    | "invalid_base64"
    | "size_mismatch"
    | "file_sha256_mismatch"
    | "manifest_sha256_mismatch"
    | "missing_catalog"
    | "invalid_catalog"
    | "invalid_recipes"
    | "missing_referenced_file"
    | "referenced_file_sha256_mismatch"
    | "unreferenced_file";
  relativePath?: string;
  message: string;
}

export interface BackupVerificationResult {
  valid: boolean;
  errors: BackupVerificationError[];
  verifiedFileCount: number;
  totalBytes: number;
  manifestSha256: string | null;
}

function hasUnsafePathChars(value: string): boolean {
  for (const ch of value) {
    const code = ch.codePointAt(0) ?? 0;
    if (
      code <= 0x1f ||
      code === 0x7f ||
      (code >= 0x80 && code <= 0x9f) ||
      (code >= 0x202a && code <= 0x202e) ||
      (code >= 0x2066 && code <= 0x2069)
    ) {
      return true;
    }
  }
  return false;
}

export function isSafeBackupRelativePath(relativePath: string): boolean {
  if (
    relativePath.length === 0 ||
    relativePath.length > 260 ||
    relativePath.startsWith("/") ||
    relativePath.endsWith("/") ||
    relativePath.includes("\\") ||
    relativePath.includes(":") ||
    relativePath.includes("..") ||
    hasUnsafePathChars(relativePath)
  ) {
    return false;
  }
  const segments = relativePath.split("/");
  for (const seg of segments) {
    if (!seg || seg === "." || seg === ".." || seg === ".agent-flow" || seg === ".git") {
      return false;
    }
  }
  if (segments.length === 1) {
    return segments[0] === CATALOG_FILENAME || segments[0] === BACKUP_RECIPES_FILENAME;
  }
  if (segments.length === 3) {
    const [studioSeg, bucketSeg, fileSeg] = segments;
    if (!studioSeg || !bucketSeg || !fileSeg) return false;
    if (!StudioIdSchema.safeParse(studioSeg).success) return false;
    if (bucketSeg !== ARTIFACTS_BUCKET && bucketSeg !== EVIDENCE_BUCKET) return false;
    return SAFE_STORAGE_KEY_RE.test(fileSeg);
  }
  return false;
}

function strictBase64Decode(raw: string, maxBytes: number): Buffer | null {
  if (raw.length === 0) return Buffer.alloc(0);
  if (raw.length % 4 !== 0 || !BACKUP_BASE64_RE.test(raw)) return null;
  const estimated = Math.ceil((raw.length * 3) / 4);
  if (estimated > maxBytes + 4) return null;
  const decoded = Buffer.from(raw, "base64");
  if (decoded.length > maxBytes) return null;
  if (decoded.toString("base64") !== raw) return null;
  return decoded;
}

function compareAscii(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

function computeBackupManifestSha256(
  scopeStudioId: string | null,
  files: ReadonlyArray<Pick<BackupFileEntry, "relativePath" | "sizeBytes" | "sha256">>,
): string {
  const canonical = {
    schema: 1,
    kind: "agentflow.studio.backup_manifest",
    scopeStudioId,
    files: files.map((entry) => ({
      relativePath: entry.relativePath,
      sizeBytes: entry.sizeBytes,
      sha256: entry.sha256,
    })),
  };
  return createHash("sha256").update(JSON.stringify(canonical), "utf8").digest("hex");
}

function safeHexEqual(a: string, b: string): boolean {
  if (a.length !== b.length) return false;
  return timingSafeEqual(Buffer.from(a, "utf8"), Buffer.from(b, "utf8"));
}

export function verifyBackupManifest(rawBundle: unknown): BackupVerificationResult {
  const parsed = StudioBackupBundleSchema.safeParse(rawBundle);
  if (!parsed.success) {
    return {
      valid: false,
      errors: [{ code: "invalid_schema", message: z.prettifyError(parsed.error) }],
      verifiedFileCount: 0,
      totalBytes: 0,
      manifestSha256: null,
    };
  }
  const bundle = parsed.data;
  const errors: BackupVerificationError[] = [];
  if (bundle.fileCount !== bundle.files.length) {
    errors.push({
      code: "count_mismatch",
      message: `Manifest fileCount (${bundle.fileCount}) does not match files length (${bundle.files.length})`,
    });
  }
  const seenPaths = new Set<string>();
  const verifiedBytesByPath = new Map<string, { bytes: Buffer; sha256: string }>();
  let computedTotalBytes = 0;
  let previousPath: string | null = null;
  let verifiedFileCount = 0;

  for (const entry of bundle.files) {
    computedTotalBytes += entry.sizeBytes;
    if (computedTotalBytes > MAX_BACKUP_TOTAL_BYTES) {
      errors.push({
        code: "total_bytes_mismatch",
        relativePath: entry.relativePath,
        message: `Backup files exceed maximum total size (${MAX_BACKUP_TOTAL_BYTES} bytes)`,
      });
      break;
    }
    if (!isSafeBackupRelativePath(entry.relativePath)) {
      errors.push({
        code: "path_escape",
        relativePath: entry.relativePath,
        message: `Unsafe or disallowed backup path: ${entry.relativePath}`,
      });
      continue;
    }
    if (
      bundle.scopeStudioId !== null &&
      entry.relativePath !== CATALOG_FILENAME &&
      !entry.relativePath.startsWith(`${bundle.scopeStudioId}/`)
    ) {
      errors.push({
        code: "scope_violation",
        relativePath: entry.relativePath,
        message: `File ${entry.relativePath} escapes scoped studio ${bundle.scopeStudioId}`,
      });
    }
    if (seenPaths.has(entry.relativePath)) {
      errors.push({
        code: "duplicate_path",
        relativePath: entry.relativePath,
        message: `Duplicate relativePath in backup manifest: ${entry.relativePath}`,
      });
    } else {
      seenPaths.add(entry.relativePath);
    }
    if (previousPath !== null && compareAscii(previousPath, entry.relativePath) >= 0) {
      errors.push({
        code: "unsorted_manifest",
        relativePath: entry.relativePath,
        message: `Manifest entries must be strictly sorted by relativePath`,
      });
    }
    previousPath = entry.relativePath;

    const decoded = strictBase64Decode(entry.contentBase64, MAX_BACKUP_FILE_BYTES);
    if (!decoded) {
      errors.push({
        code: "invalid_base64",
        relativePath: entry.relativePath,
        message: `File ${entry.relativePath} has invalid base64 content`,
      });
      continue;
    }
    if (decoded.length !== entry.sizeBytes) {
      errors.push({
        code: "size_mismatch",
        relativePath: entry.relativePath,
        message: `File ${entry.relativePath} decoded byte length (${decoded.length}) does not match declared sizeBytes (${entry.sizeBytes})`,
      });
      continue;
    }
    const actualSha = sha256Hex(decoded);
    if (!safeHexEqual(actualSha, entry.sha256)) {
      errors.push({
        code: "file_sha256_mismatch",
        relativePath: entry.relativePath,
        message: `File ${entry.relativePath} failed SHA-256 integrity check`,
      });
      continue;
    }
    verifiedFileCount += 1;
    verifiedBytesByPath.set(entry.relativePath, { bytes: decoded, sha256: actualSha });
  }

  if (computedTotalBytes !== bundle.totalBytes || computedTotalBytes > MAX_BACKUP_TOTAL_BYTES) {
    errors.push({
      code: "total_bytes_mismatch",
      message: `Manifest totalBytes (${bundle.totalBytes}) does not match sum of file sizes (${computedTotalBytes})`,
    });
  }

  const expectedManifestSha = computeBackupManifestSha256(bundle.scopeStudioId, bundle.files);
  if (!safeHexEqual(bundle.manifestSha256, expectedManifestSha)) {
    errors.push({
      code: "manifest_sha256_mismatch",
      message: "Backup manifest root SHA-256 digest mismatch",
    });
  }

  const catalogFile = verifiedBytesByPath.get(CATALOG_FILENAME);
  if (!catalogFile) {
    errors.push({
      code: "missing_catalog",
      relativePath: CATALOG_FILENAME,
      message: "Backup manifest must include a verified catalog.json",
    });
  } else {
    let catalogJson: unknown;
    try {
      catalogJson = JSON.parse(catalogFile.bytes.toString("utf8"));
    } catch {
      errors.push({
        code: "invalid_catalog",
        relativePath: CATALOG_FILENAME,
        message: "Backup catalog.json is not valid JSON",
      });
      catalogJson = null;
    }
    if (catalogJson !== null) {
      const parsedCatalog = StudioCatalogSchema.safeParse(catalogJson);
      if (!parsedCatalog.success) {
        errors.push({
          code: "invalid_catalog",
          relativePath: CATALOG_FILENAME,
          message: "Backup catalog.json failed schema validation",
        });
      } else {
        const cat = parsedCatalog.data;
        if (bundle.scopeStudioId !== null) {
          const scopeId = bundle.scopeStudioId;
          const outOfScope =
            cat.studios.some((s) => s.id !== scopeId) ||
            cat.sessions.some((s) => s.studioId !== scopeId) ||
            cat.deliverables.some((d) => d.studioId !== scopeId) ||
            cat.evidence.some((e) => e.studioId !== scopeId);
          if (outOfScope) {
            errors.push({
              code: "scope_violation",
              relativePath: CATALOG_FILENAME,
              message: `Scoped backup catalog contains records outside studio ${scopeId}`,
            });
          }
        }
        const studioIds = new Set(cat.studios.map((s) => s.id));
        const sessionsByStudio = new Map<string, Set<string>>();
        for (const s of cat.sessions) {
          if (!studioIds.has(s.studioId)) {
            errors.push({
              code: "invalid_catalog",
              relativePath: CATALOG_FILENAME,
              message: `Session ${s.id} references unknown studio ${s.studioId}`,
            });
            continue;
          }
          let bucket = sessionsByStudio.get(s.studioId);
          if (!bucket) {
            bucket = new Set();
            sessionsByStudio.set(s.studioId, bucket);
          }
          bucket.add(s.id);
        }
        const referencedPaths = new Set<string>([CATALOG_FILENAME]);
        if (bundle.scopeStudioId === null) {
          referencedPaths.add(BACKUP_RECIPES_FILENAME);
        }
        for (const d of cat.deliverables) {
          if (!studioIds.has(d.studioId)) {
            errors.push({
              code: "invalid_catalog",
              relativePath: CATALOG_FILENAME,
              message: `Deliverable ${d.id} references unknown studio ${d.studioId}`,
            });
          } else if (d.sessionId && !sessionsByStudio.get(d.studioId)?.has(d.sessionId)) {
            errors.push({
              code: "invalid_catalog",
              relativePath: CATALOG_FILENAME,
              message: `Deliverable ${d.id} references unknown session ${d.sessionId}`,
            });
          }
          const rel = `${d.studioId}/${ARTIFACTS_BUCKET}/${d.storageKey}`;
          referencedPaths.add(rel);
          const found = verifiedBytesByPath.get(rel);
          if (!found) {
            errors.push({
              code: "missing_referenced_file",
              relativePath: rel,
              message: `Referenced deliverable missing from backup: ${rel}`,
            });
          } else if (!safeHexEqual(found.sha256, d.sha256)) {
            errors.push({
              code: "referenced_file_sha256_mismatch",
              relativePath: rel,
              message: `Deliverable ${rel} SHA-256 does not match catalog record`,
            });
          }
        }
        for (const e of cat.evidence) {
          if (!studioIds.has(e.studioId) || !sessionsByStudio.get(e.studioId)?.has(e.sessionId)) {
            errors.push({
              code: "invalid_catalog",
              relativePath: CATALOG_FILENAME,
              message: `Visual evidence ${e.id} references unknown studio or session`,
            });
          }
          const rel = `${e.studioId}/${EVIDENCE_BUCKET}/${e.storageKey}`;
          referencedPaths.add(rel);
          const found = verifiedBytesByPath.get(rel);
          if (!found) {
            errors.push({
              code: "missing_referenced_file",
              relativePath: rel,
              message: `Referenced visual evidence missing from backup: ${rel}`,
            });
          } else if (!safeHexEqual(found.sha256, e.sha256)) {
            errors.push({
              code: "referenced_file_sha256_mismatch",
              relativePath: rel,
              message: `Visual evidence ${rel} SHA-256 does not match catalog record`,
            });
          }
        }
        const recipesFile = verifiedBytesByPath.get(BACKUP_RECIPES_FILENAME);
        if (recipesFile) {
          let recipesJson: unknown = null;
          try {
            recipesJson = JSON.parse(recipesFile.bytes.toString("utf8"));
          } catch {
            errors.push({
              code: "invalid_recipes",
              relativePath: BACKUP_RECIPES_FILENAME,
              message: "Backup bot-recipes.json is not valid JSON",
            });
          }
          if (
            recipesJson !== null &&
            !BackupRecipesCatalogEnvelopeSchema.safeParse(recipesJson).success
          ) {
            errors.push({
              code: "invalid_recipes",
              relativePath: BACKUP_RECIPES_FILENAME,
              message: "Backup bot-recipes.json failed schema validation",
            });
          }
        }
        for (const rel of verifiedBytesByPath.keys()) {
          if (!referencedPaths.has(rel)) {
            errors.push({
              code: "unreferenced_file",
              relativePath: rel,
              message: `Backup contains unreferenced file: ${rel}`,
            });
          }
        }
      }
    }
  }

  return {
    valid: errors.length === 0,
    errors,
    verifiedFileCount,
    totalBytes: computedTotalBytes,
    manifestSha256: expectedManifestSha,
  };
}
const DEFAULT_UNVERIFIED_REASON =
  "자동 생성 산출물: 수치·라이선스·출처를 사람이 직접 확인해야 합니다.";

const MIME_TO_DISK_EXT: Record<DeliverableMime | VisualEvidenceMime, string> = {
  "text/markdown": ".md",
  "text/plain": ".txt",
  "application/json": ".json",
  "text/csv": ".csv",
  "application/pdf": ".pdf",
  "image/png": ".png",
  "image/jpeg": ".jpg",
  "image/webp": ".webp",
};

interface PinnedDir {
  readonly fd: number | null;
  readonly path: string;
  readonly stat: Stats;
}

export interface StudioStoreFsHooks {
  fchmodSync?: (fd: number, mode: number) => void;
  writeAllSync?: (fd: number, payload: Buffer) => void;
  fsyncSync?: (fd: number) => void;
  renameSync?: (oldPath: string, newPath: string) => void;
}

export interface StudioStoreOptions {
  home: string;
  now?: () => Date;
  maxCatalogBytes?: number;
  maxBackupTotalBytes?: number;
  fsHooks?: StudioStoreFsHooks;
}

interface StarterTemplateSeed {
  id: string;
  name: string;
  category: StudioCategory;
  description: string;
  thumbnailPalette: StudioPaletteKey;
  channelCount: number;
  tags: string[];
}

const STARTER_STUDIO_TEMPLATES: readonly StarterTemplateSeed[] = [
  {
    id: "tpl-shorts-sketch",
    name: "스케치·유머 쇼츠",
    category: "shorts",
    description:
      "60초 세로형 스케치·상황극·유머 쇼츠 대본, 컷 리스트, 콘택트시트 검수 및 게시 이력 관리 스튜디오.",
    thumbnailPalette: "sunset",
    channelCount: 3,
    tags: ["쇼츠", "스케치", "유머", "세로형"],
  },
  {
    id: "tpl-longform-docu",
    name: "롱폼 다큐/해설",
    category: "longform",
    description:
      "10~30분 롱폼 다큐멘터리·심층 해설 리서치, 팩트체크 기준서, 챕터 스토리보드 제작 워크스페이스.",
    thumbnailPalette: "ocean",
    channelCount: 2,
    tags: ["롱폼", "다큐", "해설", "팩트체크"],
  },
  {
    id: "tpl-blog-cardnews",
    name: "네이버 블로그·카드뉴스",
    category: "blog_cardnews",
    description:
      "검색 최적화 네이버 블로그 원고, 8~10장 카드뉴스 시안 검수 및 발행 체크리스트 운영 공간.",
    thumbnailPalette: "forest",
    channelCount: 4,
    tags: ["네이버블로그", "카드뉴스", "SEO", "콘텐츠"],
  },
  {
    id: "tpl-sns-marketing",
    name: "인스타·스레드·틱톡 SNS",
    category: "sns_marketing",
    description:
      "인스타그램 릴스·스레드·틱톡 멀티채널 캠페인 카피, 비주얼 에셋 및 게시 일정 통합 관리.",
    thumbnailPalette: "berry",
    channelCount: 5,
    tags: ["인스타", "스레드", "틱톡", "SNS"],
  },
  {
    id: "tpl-research-ops",
    name: "리서치·기획 운영",
    category: "research_ops",
    description:
      "시장 조사, 경쟁사 분석, 기획안·운영 매뉴얼 작성과 근거 자료 검증을 위한 범용 운영 본부.",
    thumbnailPalette: "slate",
    channelCount: 2,
    tags: ["리서치", "기획", "운영", "문서"],
  },
];

function sameInode(a: Stats, b: Stats): boolean {
  return a.dev === b.dev && a.ino === b.ino;
}

function isSymlinkOpenError(error: unknown): boolean {
  const code = (error as NodeJS.ErrnoException).code;
  return code === "ELOOP" || code === "ENOTDIR";
}

function assertNotSymlink(targetPath: string, code: string): void {
  try {
    if (lstatSync(targetPath).isSymbolicLink()) {
      throw badRequest("Refusing to follow symbolic link", code);
    }
  } catch (error) {
    if (error instanceof ServiceError) throw error;
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
  }
}

function assertDestinationSafe(fullPath: string, code: string): void {
  try {
    const existing = lstatSync(fullPath);
    if (existing.isSymbolicLink()) {
      throw badRequest("Refusing to write through symbolic link", code);
    }
    if (existing.isDirectory()) {
      throw badRequest("Target path is a directory", code);
    }
  } catch (error) {
    if (error instanceof ServiceError) throw error;
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
  }
}

function openDirHandleNoFollow(targetPath: string, code: string): number {
  const flags = constants.O_RDONLY | (constants.O_DIRECTORY ?? 0) | (constants.O_NOFOLLOW ?? 0);
  try {
    return openSync(targetPath, flags);
  } catch (error) {
    if (isSymlinkOpenError(error)) {
      throw badRequest("Refusing to follow symbolic link", code);
    }
    throw error;
  }
}

function openPinnedRoot(rootPath: string, code: string): PinnedDir {
  mkdirSync(rootPath, { recursive: true, mode: 0o700 });
  const realRoot = realpathSync(rootPath);
  if (process.platform === "win32") {
    const stat = lstatSync(realRoot);
    if (!stat.isDirectory() || stat.isSymbolicLink()) {
      throw badRequest("Invalid studio root directory", code);
    }
    return { fd: null, path: realRoot, stat };
  }
  const fd = openDirHandleNoFollow(realRoot, code);
  try {
    const stat = fstatSync(fd);
    if (!stat.isDirectory()) {
      throw badRequest("Invalid studio root directory", code);
    }
    return { fd, path: realRoot, stat };
  } catch (error) {
    closeSync(fd);
    throw error;
  }
}

function assertParentIntact(parent: PinnedDir, code: string): void {
  const currentParentStat = lstatSync(parent.path);
  if (currentParentStat.isSymbolicLink() || !sameInode(currentParentStat, parent.stat)) {
    throw badRequest("Refusing to follow symbolic link", code);
  }
}

function openContainedDirectory(
  parent: PinnedDir,
  childName: string,
  createIfMissing: boolean,
  code: string,
): PinnedDir {
  if (
    !childName ||
    childName.includes("/") ||
    childName.includes("\\") ||
    childName.includes("..") ||
    childName.includes("\0")
  ) {
    throw badRequest("Invalid directory segment", code);
  }
  const target = join(parent.path, childName);
  if (process.platform === "win32") {
    assertNotSymlink(target, code);
    if (createIfMissing) {
      try {
        mkdirSync(target, { mode: 0o700, recursive: false });
      } catch (mkdirErr) {
        if ((mkdirErr as NodeJS.ErrnoException).code !== "EEXIST") throw mkdirErr;
      }
    }
    assertNotSymlink(target, code);
    const resolved = realpathSync(target);
    if (resolved !== target) {
      throw badRequest("Directory escaped containment boundary", code);
    }
    const stat = lstatSync(resolved);
    if (!stat.isDirectory() || stat.isSymbolicLink()) {
      throw badRequest("Invalid studio directory", code);
    }
    return { fd: null, path: resolved, stat };
  }
  assertParentIntact(parent, code);
  let fd: number;
  try {
    fd = openDirHandleNoFollow(target, code);
  } catch (error) {
    if (!createIfMissing || (error as NodeJS.ErrnoException).code !== "ENOENT") {
      throw error;
    }
    assertParentIntact(parent, code);
    try {
      mkdirSync(target, { mode: 0o700 });
    } catch (mkdirErr) {
      if ((mkdirErr as NodeJS.ErrnoException).code !== "EEXIST") throw mkdirErr;
    }
    assertParentIntact(parent, code);
    fd = openDirHandleNoFollow(target, code);
  }
  try {
    const stat = fstatSync(fd);
    if (!stat.isDirectory()) {
      throw badRequest("Invalid studio directory", code);
    }
    assertParentIntact(parent, code);
    const linkStat = lstatSync(target);
    if (
      linkStat.isSymbolicLink() ||
      !sameInode(linkStat, stat) ||
      realpathSync(target) !== target
    ) {
      throw badRequest("Refusing to follow symbolic link", code);
    }
    try {
      fchmodSync(fd, 0o700);
    } catch {}
    return { fd, path: target, stat };
  } catch (error) {
    closeSync(fd);
    throw error;
  }
}

function closePinnedDir(dir: PinnedDir | null): void {
  if (dir?.fd !== null && dir?.fd !== undefined) {
    closeSync(dir.fd);
  }
}

function isChainIntact(chain: readonly PinnedDir[]): boolean {
  if (chain.length === 0) return false;
  const leaf = chain.at(-1);
  if (!leaf) return false;
  if (process.platform === "win32") {
    try {
      return realpathSync(leaf.path) === leaf.path;
    } catch {
      return false;
    }
  }
  try {
    for (const dir of chain) {
      const st = lstatSync(dir.path);
      if (st.isSymbolicLink() || !sameInode(st, dir.stat)) {
        return false;
      }
    }
    return realpathSync(leaf.path) === leaf.path;
  } catch {
    return false;
  }
}

function assertChainIntact(chain: readonly PinnedDir[], code: string): void {
  if (!isChainIntact(chain)) {
    throw badRequest("Refusing to access path outside studio containment", code);
  }
}

function defaultWriteAllSync(fd: number, payload: Buffer): void {
  let offset = 0;
  while (offset < payload.length) {
    const written = writeSync(fd, payload, offset, payload.length - offset);
    if (written <= 0) {
      throw new Error("Short write to studio file descriptor");
    }
    offset += written;
  }
}

function safeBase64Decode(raw: string, maxBytes: number): Buffer {
  const estimatedBytes = Math.ceil((raw.length * 3) / 4);
  if (estimatedBytes > maxBytes + 4) {
    throw new ServiceError(
      413,
      "payload_too_large",
      `Payload exceeds maximum size of ${maxBytes} bytes`,
    );
  }
  const buf = Buffer.from(raw, "base64");
  if (buf.length > maxBytes) {
    throw new ServiceError(
      413,
      "payload_too_large",
      `Payload exceeds maximum size of ${maxBytes} bytes`,
    );
  }
  return buf;
}

function sha256Hex(payload: Uint8Array): string {
  return createHash("sha256").update(payload).digest("hex");
}

function makeScopedId(prefix: string): string {
  return `${prefix}-${randomBytes(6).toString("hex")}`;
}

function storageKeyForMime(id: string, mimeType: DeliverableMime | VisualEvidenceMime): string {
  return `${id}${MIME_TO_DISK_EXT[mimeType]}`;
}

function defaultPaletteForCategory(category: StudioCategory): StudioPaletteKey {
  switch (category) {
    case "shorts":
      return "sunset";
    case "longform":
      return "ocean";
    case "blog_cardnews":
      return "forest";
    case "sns_marketing":
      return "berry";
    case "research_ops":
      return "slate";
    case "development":
      return "violet";
    case "custom":
      return "stone";
  }
}

function cloneCatalog(catalog: StudioCatalog): StudioCatalog {
  return structuredClone(catalog);
}

export class StudioStore {
  private readonly home: string;
  private readonly now: () => Date;
  private readonly maxCatalogBytes: number;
  private readonly maxBackupTotalBytes: number;
  private readonly fchmodFn: (fd: number, mode: number) => void;
  private readonly writeAllFn: (fd: number, payload: Buffer) => void;
  private readonly fsyncFn: (fd: number) => void;
  private readonly renameFn: (oldPath: string, newPath: string) => void;
  private catalog: StudioCatalog;

  constructor(options: StudioStoreOptions) {
    this.home = options.home;
    this.now = options.now ?? (() => new Date());
    this.maxCatalogBytes = options.maxCatalogBytes ?? MAX_CATALOG_BYTES;
    this.maxBackupTotalBytes = Math.min(
      Math.max(1, options.maxBackupTotalBytes ?? MAX_BACKUP_TOTAL_BYTES),
      MAX_BACKUP_TOTAL_BYTES,
    );
    this.fchmodFn = options.fsHooks?.fchmodSync ?? fchmodSync;
    this.writeAllFn = options.fsHooks?.writeAllSync ?? defaultWriteAllSync;
    this.fsyncFn = options.fsHooks?.fsyncSync ?? fsyncSync;
    this.renameFn = options.fsHooks?.renameSync ?? renameSync;
    this.catalog = this.loadOrSeedCatalog();
  }

  studiosRootDir(): string {
    return join(this.home, STUDIOS_DIR_NAME);
  }

  private openStudioChain(segments: readonly string[], createIfMissing: boolean): PinnedDir[] {
    const chain: PinnedDir[] = [];
    try {
      const homeDir = openPinnedRoot(this.home, "invalid_studio_path");
      chain.push(homeDir);
      const studiosDir = openContainedDirectory(
        homeDir,
        STUDIOS_DIR_NAME,
        createIfMissing,
        "invalid_studio_path",
      );
      chain.push(studiosDir);
      let current = studiosDir;
      for (const segment of segments) {
        current = openContainedDirectory(current, segment, createIfMissing, "invalid_studio_path");
        chain.push(current);
      }
      return chain;
    } catch (error) {
      for (let i = chain.length - 1; i >= 0; i -= 1) {
        closePinnedDir(chain[i] ?? null);
      }
      throw error;
    }
  }

  private closeChain(chain: readonly PinnedDir[]): void {
    for (let i = chain.length - 1; i >= 0; i -= 1) {
      closePinnedDir(chain[i] ?? null);
    }
  }

  writeContainedFileAtomic(segments: readonly string[], fileName: string, payload: Buffer): string {
    if (
      !fileName ||
      fileName.includes("/") ||
      fileName.includes("\\") ||
      fileName.includes("..") ||
      fileName.includes("\0") ||
      fileName.startsWith(".")
    ) {
      throw badRequest("Invalid studio file name", "invalid_studio_path");
    }
    const chain = this.openStudioChain(segments, true);
    const studiosDir = chain[1];
    const targetDir = chain.at(-1);
    if (!studiosDir || !targetDir) {
      this.closeChain(chain);
      throw badRequest("Invalid studio containment chain", "invalid_studio_path");
    }
    let tempPath: string | null = null;
    let tempStat: Stats | null = null;
    try {
      const fullPath = resolve(targetDir.path, fileName);
      if (
        !fullPath.startsWith(`${targetDir.path}${sep}`) ||
        !fullPath.startsWith(`${studiosDir.path}${sep}`)
      ) {
        throw badRequest("Path escaped studio containment", "invalid_studio_path");
      }
      assertChainIntact(chain, "invalid_studio_path");
      assertDestinationSafe(fullPath, "invalid_studio_path");

      const tempName = `.studio-${randomBytes(12).toString("hex")}.tmp`;
      const candidateTempPath = join(targetDir.path, tempName);
      const flags =
        constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL | (constants.O_NOFOLLOW ?? 0);
      let fd: number;
      try {
        fd = openSync(candidateTempPath, flags, 0o600);
      } catch (error) {
        if (isSymlinkOpenError(error)) {
          throw badRequest("Refusing to write through symbolic link", "invalid_studio_path");
        }
        throw error;
      }
      tempPath = candidateTempPath;
      try {
        tempStat = fstatSync(fd);
        if (!tempStat.isFile() || tempStat.nlink !== 1) {
          throw badRequest("Refusing to write to non-regular file", "invalid_studio_path");
        }
        assertChainIntact(chain, "invalid_studio_path");
        if (process.platform !== "win32") {
          this.fchmodFn(fd, 0o600);
        }
        this.writeAllFn(fd, payload);
        this.fsyncFn(fd);
      } finally {
        closeSync(fd);
      }

      if (process.platform === "win32") {
        try {
          chmodSync(candidateTempPath, 0o600);
        } catch {}
      }

      assertChainIntact(chain, "invalid_studio_path");
      if (process.platform !== "win32") {
        const currentTempStat = lstatSync(candidateTempPath);
        if (
          currentTempStat.isSymbolicLink() ||
          tempStat === null ||
          !sameInode(currentTempStat, tempStat)
        ) {
          throw badRequest("Refusing to rename tampered temp file", "invalid_studio_path");
        }
      }
      assertDestinationSafe(fullPath, "invalid_studio_path");
      assertChainIntact(chain, "invalid_studio_path");
      this.renameFn(candidateTempPath, fullPath);
      tempPath = null;
      if (process.platform !== "win32" && targetDir.fd !== null) {
        try {
          this.fsyncFn(targetDir.fd);
        } catch {}
      }
      return fullPath;
    } finally {
      if (tempPath !== null && isChainIntact(chain)) {
        try {
          if (process.platform === "win32" || tempStat === null) {
            unlinkSync(tempPath);
          } else {
            const st = lstatSync(tempPath);
            if (!st.isSymbolicLink() && sameInode(st, tempStat)) {
              unlinkSync(tempPath);
            }
          }
        } catch {}
      }
      this.closeChain(chain);
    }
  }

  private unlinkContainedFileBestEffort(segments: readonly string[], fileName: string): void {
    let chain: PinnedDir[] = [];
    try {
      chain = this.openStudioChain(segments, false);
      const studiosDir = chain[1];
      const targetDir = chain.at(-1);
      if (!studiosDir || !targetDir) return;
      const fullPath = resolve(targetDir.path, fileName);
      if (
        !fullPath.startsWith(`${targetDir.path}${sep}`) ||
        !fullPath.startsWith(`${studiosDir.path}${sep}`)
      ) {
        return;
      }
      if (!isChainIntact(chain)) return;
      const st = lstatSync(fullPath);
      if (st.isSymbolicLink() || !st.isFile()) return;
      if (realpathSync(fullPath) !== fullPath) return;
      unlinkSync(fullPath);
    } catch {
    } finally {
      this.closeChain(chain);
    }
  }

  readContainedFile(segments: readonly string[], fileName: string, maxBytes: number): Buffer {
    if (
      !fileName ||
      fileName.includes("/") ||
      fileName.includes("\\") ||
      fileName.includes("..") ||
      fileName.includes("\0") ||
      fileName.startsWith(".")
    ) {
      throw badRequest("Invalid studio file name", "invalid_studio_path");
    }
    let chain: PinnedDir[] = [];
    try {
      chain = this.openStudioChain(segments, false);
      const studiosDir = chain[1];
      const targetDir = chain.at(-1);
      if (!studiosDir || !targetDir) {
        throw badRequest("Invalid studio containment chain", "invalid_studio_path");
      }
      const fullPath = resolve(targetDir.path, fileName);
      if (
        !fullPath.startsWith(`${targetDir.path}${sep}`) ||
        !fullPath.startsWith(`${studiosDir.path}${sep}`)
      ) {
        throw badRequest("Path escaped studio containment", "invalid_studio_path");
      }
      assertChainIntact(chain, "invalid_studio_path");
      const linkStat = lstatSync(fullPath);
      if (linkStat.isSymbolicLink() || !linkStat.isFile()) {
        throw badRequest("Refusing to read symbolic link or non-file", "invalid_studio_path");
      }
      const realTarget = realpathSync(fullPath);
      if (realTarget !== fullPath || !realTarget.startsWith(`${studiosDir.path}${sep}`)) {
        throw badRequest("Resolved file escaped studio containment", "invalid_studio_path");
      }
      const flags = constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0);
      let fd: number;
      try {
        fd = openSync(fullPath, flags);
      } catch (error) {
        if (isSymlinkOpenError(error)) {
          throw badRequest("Refusing to follow symbolic link", "invalid_studio_path");
        }
        throw error;
      }
      try {
        const fdStat = fstatSync(fd);
        if (!fdStat.isFile() || !sameInode(fdStat, linkStat)) {
          throw badRequest("File changed during safe read", "invalid_studio_path");
        }
        if (fdStat.size > maxBytes) {
          throw new ServiceError(
            413,
            "payload_too_large",
            `File exceeds maximum readable size of ${maxBytes} bytes`,
          );
        }
        const bytes = readFileSync(fd);
        if (bytes.length > maxBytes) {
          throw new ServiceError(
            413,
            "payload_too_large",
            `File exceeds maximum readable size of ${maxBytes} bytes`,
          );
        }
        return bytes;
      } finally {
        closeSync(fd);
      }
    } catch (error) {
      if (error instanceof ServiceError) throw error;
      if ((error as NodeJS.ErrnoException).code === "ENOENT") {
        throw notFound("Studio file not found", "studio_file_not_found");
      }
      throw error;
    } finally {
      this.closeChain(chain);
    }
  }

  private buildStarterCatalog(): StudioCatalog {
    const iso = this.now().toISOString();
    return {
      schema: 1,
      studios: STARTER_STUDIO_TEMPLATES.map((tpl) => ({
        id: tpl.id,
        name: tpl.name,
        category: tpl.category,
        description: tpl.description,
        isTemplate: true,
        templateKey: tpl.id,
        thumbnailDataUrl: null,
        thumbnailPalette: tpl.thumbnailPalette,
        channelCount: tpl.channelCount,
        activeCount: 0,
        tags: [...tpl.tags],
        lastActiveAt: iso,
        createdAt: iso,
        updatedAt: iso,
      })),
      sessions: [],
      deliverables: [],
      evidence: [],
    };
  }

  private loadOrSeedCatalog(): StudioCatalog {
    const studiosDirPath = this.studiosRootDir();
    assertNotSymlink(studiosDirPath, "invalid_studio_path");
    const catalogPath = join(studiosDirPath, CATALOG_FILENAME);
    if (!existsSync(catalogPath)) {
      const seeded = this.buildStarterCatalog();
      this.persistCatalog(seeded);
      return seeded;
    }
    const rawBytes = this.readContainedFile([], CATALOG_FILENAME, this.maxCatalogBytes);
    let parsedJson: unknown;
    try {
      parsedJson = JSON.parse(rawBytes.toString("utf8"));
    } catch {
      throw badRequest("Studio catalog is not valid JSON", "corrupt_studio_catalog");
    }
    const parsed = StudioCatalogSchema.safeParse(parsedJson);
    if (!parsed.success) {
      throw badRequest("Studio catalog failed schema validation", "corrupt_studio_catalog");
    }
    return parsed.data;
  }

  private persistCatalog(nextCatalog: StudioCatalog): void {
    const validated = StudioCatalogSchema.parse(nextCatalog);
    const payload = Buffer.from(`${JSON.stringify(validated, null, 2)}\n`, "utf8");
    if (payload.length > this.maxCatalogBytes) {
      throw new ServiceError(
        413,
        "catalog_size_limit_exceeded",
        `Studio catalog exceeds maximum size of ${this.maxCatalogBytes} bytes`,
      );
    }
    this.writeContainedFileAtomic([], CATALOG_FILENAME, payload);
  }

  private commitCatalog(nextCatalog: StudioCatalog): void {
    this.persistCatalog(nextCatalog);
    this.catalog = nextCatalog;
  }

  private recomputeActiveCount(catalog: StudioCatalog, studioId: string, nowIso: string): void {
    const studio = catalog.studios.find((item) => item.id === studioId);
    if (!studio) return;
    const activeSessions = catalog.sessions.filter(
      (session) =>
        session.studioId === studioId &&
        (session.status === "running" || session.status === "needs_review"),
    );
    const computedActive = activeSessions.reduce(
      (sum, session) => sum + Math.max(1, session.activeCount),
      0,
    );
    studio.activeCount = Math.min(1000, computedActive);
    studio.lastActiveAt = nowIso;
    studio.updatedAt = nowIso;
  }

  listStudios(filter?: {
    category?: StudioCategory;
    q?: string;
    activeOnly?: boolean;
  }): StudioListResult {
    const countsByCategory: Record<StudioCategory, number> = {
      shorts: 0,
      longform: 0,
      blog_cardnews: 0,
      sns_marketing: 0,
      research_ops: 0,
      development: 0,
      custom: 0,
    };
    let activeTotalCount = 0;
    for (const studio of this.catalog.studios) {
      countsByCategory[studio.category] += 1;
      if (studio.activeCount > 0) activeTotalCount += 1;
    }

    const query = filter?.q?.trim().toLowerCase() ?? "";
    const filtered = this.catalog.studios.filter((studio) => {
      if (filter?.category && studio.category !== filter.category) return false;
      if (filter?.activeOnly && studio.activeCount <= 0) return false;
      if (query) {
        const haystack = [studio.name, studio.description, studio.category, ...studio.tags]
          .join(" ")
          .toLowerCase();
        if (!haystack.includes(query)) return false;
      }
      return true;
    });

    const sorted = [...filtered].sort((a, b) => b.lastActiveAt.localeCompare(a.lastActiveAt));
    return {
      studios: structuredClone(sorted),
      totalCount: this.catalog.studios.length,
      activeTotalCount,
      countsByCategory,
    };
  }

  getStudio(studioId: string): StudioDetailResult {
    const validId = StudioIdSchema.safeParse(studioId);
    if (!validId.success) {
      throw badRequest("Invalid studio identifier", "invalid_studio_id");
    }
    const studio = this.catalog.studios.find((item) => item.id === validId.data);
    if (!studio) {
      throw notFound(`Studio not found: ${studioId}`, "studio_not_found");
    }
    const sessions = this.catalog.sessions
      .filter((s) => s.studioId === studio.id)
      .sort((a, b) => b.updatedAt.localeCompare(a.updatedAt));
    const deliverables = this.catalog.deliverables
      .filter((d) => d.studioId === studio.id)
      .sort((a, b) => b.updatedAt.localeCompare(a.updatedAt));
    const evidence = this.catalog.evidence
      .filter((e) => e.studioId === studio.id)
      .sort((a, b) => (a.gridPosition ?? 0) - (b.gridPosition ?? 0));
    return {
      studio: structuredClone(studio),
      sessions: structuredClone(sessions),
      deliverables: structuredClone(deliverables),
      evidence: structuredClone(evidence),
    };
  }

  createStudio(rawInput: CreateStudioRequest): StudioChannel {
    const input = CreateStudioRequestSchema.parse(rawInput);
    if (this.catalog.studios.length >= MAX_STUDIOS) {
      throw conflict(`Studio limit reached (${MAX_STUDIOS})`, "studio_limit_exceeded");
    }
    const id = input.id ?? makeScopedId("studio");
    if (this.catalog.studios.some((s) => s.id === id)) {
      throw conflict(`Studio already exists: ${id}`, "studio_already_exists");
    }
    const iso = this.now().toISOString();
    const nextStudio: StudioChannel = {
      id,
      name: input.name,
      category: input.category,
      description: input.description,
      isTemplate: false,
      thumbnailDataUrl: input.thumbnailDataUrl ?? null,
      thumbnailPalette: input.thumbnailPalette ?? defaultPaletteForCategory(input.category),
      channelCount: input.channelCount,
      activeCount: 0,
      tags: [...input.tags],
      lastActiveAt: iso,
      createdAt: iso,
      updatedAt: iso,
    };
    const nextCatalog = cloneCatalog(this.catalog);
    nextCatalog.studios.push(nextStudio);
    this.commitCatalog(nextCatalog);
    return structuredClone(nextStudio);
  }

  updateStudio(studioId: string, rawInput: UpdateStudioRequest): StudioChannel {
    const validId = StudioIdSchema.safeParse(studioId);
    if (!validId.success) {
      throw badRequest("Invalid studio identifier", "invalid_studio_id");
    }
    const input = UpdateStudioRequestSchema.parse(rawInput);
    const nextCatalog = cloneCatalog(this.catalog);
    const target = nextCatalog.studios.find((s) => s.id === validId.data);
    if (!target) {
      throw notFound(`Studio not found: ${studioId}`, "studio_not_found");
    }
    const iso = this.now().toISOString();
    if (input.name !== undefined) target.name = input.name;
    if (input.category !== undefined) target.category = input.category;
    if (input.description !== undefined) target.description = input.description;
    if (input.channelCount !== undefined) target.channelCount = input.channelCount;
    if (input.thumbnailDataUrl !== undefined) target.thumbnailDataUrl = input.thumbnailDataUrl;
    if (input.thumbnailPalette !== undefined) target.thumbnailPalette = input.thumbnailPalette;
    if (input.tags !== undefined) target.tags = [...input.tags];
    target.updatedAt = iso;
    target.lastActiveAt = iso;
    this.commitCatalog(nextCatalog);
    return structuredClone(target);
  }

  listSessions(studioId: string): StudioSession[] {
    return this.getStudio(studioId).sessions;
  }

  createSession(studioId: string, rawInput: CreateStudioSessionRequest): StudioSession {
    const validStudioId = StudioIdSchema.safeParse(studioId);
    if (!validStudioId.success) {
      throw badRequest("Invalid studio identifier", "invalid_studio_id");
    }
    const input = CreateStudioSessionRequestSchema.parse(rawInput);
    const existingCount = this.catalog.sessions.filter(
      (s) => s.studioId === validStudioId.data,
    ).length;
    if (existingCount >= MAX_SESSIONS_PER_STUDIO) {
      throw conflict(
        `Session limit reached for studio (${MAX_SESSIONS_PER_STUDIO})`,
        "studio_session_limit_exceeded",
      );
    }
    const nextCatalog = cloneCatalog(this.catalog);
    if (!nextCatalog.studios.some((s) => s.id === validStudioId.data)) {
      throw notFound(`Studio not found: ${studioId}`, "studio_not_found");
    }
    const sessionId = input.id ?? makeScopedId("sess");
    if (nextCatalog.sessions.some((s) => s.id === sessionId)) {
      throw conflict(`Studio session already exists: ${sessionId}`, "session_already_exists");
    }
    const iso = this.now().toISOString();
    const nextSession: StudioSession = {
      id: sessionId,
      studioId: validStudioId.data,
      title: input.title,
      status: input.status,
      model: input.model,
      provider: input.provider,
      effort: input.effort,
      contextUsedPct: input.contextUsedPct,
      activeCount: input.activeCount,
      ...(input.deskSessionId ? { deskSessionId: input.deskSessionId } : {}),
      ...(input.afRunId ? { afRunId: input.afRunId } : {}),
      createdAt: iso,
      updatedAt: iso,
    };
    nextCatalog.sessions.push(nextSession);
    this.recomputeActiveCount(nextCatalog, validStudioId.data, iso);
    this.commitCatalog(nextCatalog);
    return structuredClone(nextSession);
  }

  createSessionWithDeliverables(
    studioId: string,
    rawSession: CreateStudioSessionRequest,
    rawDeliverables: readonly RegisterDeliverableRequest[],
  ): { session: StudioSession; deliverables: DeliverableArtifact[] } {
    const validStudioId = StudioIdSchema.safeParse(studioId);
    if (!validStudioId.success) {
      throw badRequest("Invalid studio identifier", "invalid_studio_id");
    }
    const sessionInput = CreateStudioSessionRequestSchema.parse(rawSession);
    const parsedDeliverables = rawDeliverables.map((raw) => {
      if (
        typeof (raw as { mimeType?: unknown }).mimeType === "string" &&
        !isAllowedDeliverableMime((raw as { mimeType: string }).mimeType)
      ) {
        throw new ServiceError(
          415,
          "unsupported_media_type",
          `Disallowed deliverable MIME type: ${(raw as { mimeType: string }).mimeType}`,
        );
      }
      if (
        typeof (raw as { filename?: unknown }).filename === "string" &&
        !isSafeFilename((raw as { filename: string }).filename)
      ) {
        throw badRequest("Unsafe deliverable filename", "invalid_filename");
      }
      const parsed = RegisterDeliverableRequestSchema.parse(raw);
      const bytes = safeBase64Decode(parsed.contentBase64, MAX_ARTIFACT_BYTES);
      if (
        isAllowedVisualEvidenceMime(parsed.mimeType) &&
        !matchesVisualMagicBytes(parsed.mimeType, bytes)
      ) {
        throw new ServiceError(
          415,
          "unsupported_media_type",
          `File bytes do not match declared MIME type ${parsed.mimeType}`,
        );
      }
      return { parsed, bytes };
    });

    const nextCatalog = cloneCatalog(this.catalog);
    const studio = nextCatalog.studios.find((s) => s.id === validStudioId.data);
    if (!studio) {
      throw notFound(`Studio not found: ${studioId}`, "studio_not_found");
    }
    const existingSessions = nextCatalog.sessions.filter(
      (s) => s.studioId === validStudioId.data,
    ).length;
    if (existingSessions >= MAX_SESSIONS_PER_STUDIO) {
      throw conflict(
        `Session limit reached for studio (${MAX_SESSIONS_PER_STUDIO})`,
        "studio_session_limit_exceeded",
      );
    }
    const existingDeliverables = nextCatalog.deliverables.filter(
      (d) => d.studioId === validStudioId.data,
    ).length;
    if (existingDeliverables + parsedDeliverables.length > MAX_ARTIFACTS_PER_STUDIO) {
      throw conflict(
        `Deliverable limit reached for studio (${MAX_ARTIFACTS_PER_STUDIO})`,
        "studio_deliverable_limit_exceeded",
      );
    }
    const sessionId = sessionInput.id ?? makeScopedId("sess");
    if (nextCatalog.sessions.some((s) => s.id === sessionId)) {
      throw conflict(`Studio session already exists: ${sessionId}`, "session_already_exists");
    }

    const iso = this.now().toISOString();
    const nextSession: StudioSession = {
      id: sessionId,
      studioId: validStudioId.data,
      title: sessionInput.title,
      status: sessionInput.status,
      model: sessionInput.model,
      provider: sessionInput.provider,
      effort: sessionInput.effort,
      contextUsedPct: sessionInput.contextUsedPct,
      activeCount: sessionInput.activeCount,
      ...(sessionInput.deskSessionId ? { deskSessionId: sessionInput.deskSessionId } : {}),
      ...(sessionInput.afRunId ? { afRunId: sessionInput.afRunId } : {}),
      createdAt: iso,
      updatedAt: iso,
    };

    const usedIds = new Set(nextCatalog.deliverables.map((d) => d.id));
    const prepared: Array<{ artifact: DeliverableArtifact; bytes: Buffer }> = [];
    for (const { parsed, bytes } of parsedDeliverables) {
      const artifactId = parsed.id ?? makeScopedId("art");
      if (usedIds.has(artifactId)) {
        throw conflict(`Deliverable already exists: ${artifactId}`, "deliverable_already_exists");
      }
      usedIds.add(artifactId);
      const storageKey = storageKeyForMime(artifactId, parsed.mimeType);
      prepared.push({
        bytes,
        artifact: {
          id: artifactId,
          studioId: validStudioId.data,
          sessionId,
          filename: parsed.filename,
          kind: parsed.kind,
          mimeType: parsed.mimeType,
          sizeBytes: bytes.length,
          sha256: sha256Hex(bytes),
          verificationStatus: "unverified",
          verified: false,
          unverifiedReason: parsed.unverifiedReason ?? DEFAULT_UNVERIFIED_REASON,
          signOffHistory: [],
          storageKey,
          createdAt: iso,
          updatedAt: iso,
        },
      });
    }

    const writtenKeys: string[] = [];
    try {
      for (const item of prepared) {
        this.writeContainedFileAtomic(
          [validStudioId.data, ARTIFACTS_BUCKET],
          item.artifact.storageKey,
          item.bytes,
        );
        writtenKeys.push(item.artifact.storageKey);
      }
      nextCatalog.sessions.push(nextSession);
      for (const item of prepared) {
        nextCatalog.deliverables.push(item.artifact);
      }
      this.recomputeActiveCount(nextCatalog, validStudioId.data, iso);
      this.commitCatalog(nextCatalog);
      return {
        session: structuredClone(nextSession),
        deliverables: prepared.map((item) => structuredClone(item.artifact)),
      };
    } catch (error) {
      for (const key of writtenKeys) {
        this.unlinkContainedFileBestEffort([validStudioId.data, ARTIFACTS_BUCKET], key);
      }
      throw error;
    }
  }

  updateSession(
    studioId: string,
    sessionId: string,
    rawInput: UpdateStudioSessionRequest,
  ): StudioSession {
    const validStudioId = StudioIdSchema.safeParse(studioId);
    const validSessionId = StudioIdSchema.safeParse(sessionId);
    if (!validStudioId.success || !validSessionId.success) {
      throw badRequest("Invalid studio or session identifier", "invalid_studio_id");
    }
    const input = UpdateStudioSessionRequestSchema.parse(rawInput);
    const nextCatalog = cloneCatalog(this.catalog);
    const session = nextCatalog.sessions.find(
      (s) => s.studioId === validStudioId.data && s.id === validSessionId.data,
    );
    if (!session) {
      throw notFound(`Session not found: ${sessionId}`, "studio_session_not_found");
    }
    if (session.afRunId && input.status !== undefined) {
      throw conflict(
        "Session bound to an af run derives its lifecycle from af status, not studio metadata",
        "af_run_status_read_only",
      );
    }
    const iso = this.now().toISOString();
    if (input.title !== undefined) session.title = input.title;
    if (input.status !== undefined) session.status = input.status;
    if (input.model !== undefined) session.model = input.model;
    if (input.provider !== undefined) session.provider = input.provider;
    if (input.effort !== undefined) session.effort = input.effort;
    if (input.contextUsedPct !== undefined) session.contextUsedPct = input.contextUsedPct;
    if (input.activeCount !== undefined) session.activeCount = input.activeCount;
    session.updatedAt = iso;
    this.recomputeActiveCount(nextCatalog, validStudioId.data, iso);
    this.commitCatalog(nextCatalog);
    return structuredClone(session);
  }

  registerDeliverable(studioId: string, rawInput: RegisterDeliverableRequest): DeliverableArtifact {
    const validStudioId = StudioIdSchema.safeParse(studioId);
    if (!validStudioId.success) {
      throw badRequest("Invalid studio identifier", "invalid_studio_id");
    }
    if (
      typeof (rawInput as { mimeType?: unknown }).mimeType === "string" &&
      !isAllowedDeliverableMime((rawInput as { mimeType: string }).mimeType)
    ) {
      throw new ServiceError(
        415,
        "unsupported_media_type",
        `Disallowed deliverable MIME type: ${(rawInput as { mimeType: string }).mimeType}`,
      );
    }
    if (
      typeof (rawInput as { filename?: unknown }).filename === "string" &&
      !isSafeFilename((rawInput as { filename: string }).filename)
    ) {
      throw badRequest("Unsafe deliverable filename", "invalid_filename");
    }
    const input = RegisterDeliverableRequestSchema.parse(rawInput);
    const existingCount = this.catalog.deliverables.filter(
      (d) => d.studioId === validStudioId.data,
    ).length;
    if (existingCount >= MAX_ARTIFACTS_PER_STUDIO) {
      throw conflict(
        `Deliverable limit reached for studio (${MAX_ARTIFACTS_PER_STUDIO})`,
        "studio_deliverable_limit_exceeded",
      );
    }
    const nextCatalog = cloneCatalog(this.catalog);
    const studio = nextCatalog.studios.find((s) => s.id === validStudioId.data);
    if (!studio) {
      throw notFound(`Studio not found: ${studioId}`, "studio_not_found");
    }
    if (
      input.sessionId &&
      !nextCatalog.sessions.some(
        (s) => s.studioId === validStudioId.data && s.id === input.sessionId,
      )
    ) {
      throw notFound(`Session not found: ${input.sessionId}`, "studio_session_not_found");
    }
    const bytes = safeBase64Decode(input.contentBase64, MAX_ARTIFACT_BYTES);
    if (
      isAllowedVisualEvidenceMime(input.mimeType) &&
      !matchesVisualMagicBytes(input.mimeType, bytes)
    ) {
      throw new ServiceError(
        415,
        "unsupported_media_type",
        `File bytes do not match declared MIME type ${input.mimeType}`,
      );
    }
    const artifactId = input.id ?? makeScopedId("art");
    if (nextCatalog.deliverables.some((d) => d.id === artifactId)) {
      throw conflict(`Deliverable already exists: ${artifactId}`, "deliverable_already_exists");
    }
    const storageKey = storageKeyForMime(artifactId, input.mimeType);
    this.writeContainedFileAtomic([validStudioId.data, ARTIFACTS_BUCKET], storageKey, bytes);

    const iso = this.now().toISOString();
    const unverifiedReason = input.unverifiedReason ?? DEFAULT_UNVERIFIED_REASON;
    const deliverable: DeliverableArtifact = {
      id: artifactId,
      studioId: validStudioId.data,
      ...(input.sessionId ? { sessionId: input.sessionId } : {}),
      filename: input.filename,
      kind: input.kind,
      mimeType: input.mimeType,
      sizeBytes: bytes.length,
      sha256: sha256Hex(bytes),
      verificationStatus: "unverified",
      verified: false,
      unverifiedReason,
      signOffHistory: [],
      storageKey,
      createdAt: iso,
      updatedAt: iso,
    };
    nextCatalog.deliverables.push(deliverable);
    studio.lastActiveAt = iso;
    studio.updatedAt = iso;
    try {
      this.commitCatalog(nextCatalog);
    } catch (error) {
      this.unlinkContainedFileBestEffort([validStudioId.data, ARTIFACTS_BUCKET], storageKey);
      throw error;
    }
    return structuredClone(deliverable);
  }

  readDeliverableContent(
    studioId: string,
    artifactId: string,
  ): { deliverable: DeliverableArtifact; bytes: Buffer } {
    const validStudioId = StudioIdSchema.safeParse(studioId);
    const validArtifactId = StudioIdSchema.safeParse(artifactId);
    if (!validStudioId.success || !validArtifactId.success) {
      throw badRequest("Invalid studio or deliverable identifier", "invalid_studio_id");
    }
    const deliverable = this.catalog.deliverables.find(
      (d) => d.studioId === validStudioId.data && d.id === validArtifactId.data,
    );
    if (!deliverable) {
      throw notFound(`Deliverable not found: ${artifactId}`, "deliverable_not_found");
    }
    const bytes = this.readContainedFile(
      [validStudioId.data, ARTIFACTS_BUCKET],
      deliverable.storageKey,
      MAX_ARTIFACT_BYTES,
    );
    if (sha256Hex(bytes) !== deliverable.sha256) {
      throw conflict("Deliverable content failed SHA-256 integrity check", "integrity_mismatch");
    }
    return { deliverable: structuredClone(deliverable), bytes };
  }

  listDeliverables(filter?: {
    category?: StudioCategory;
    verification?: VerificationStatus;
    studioId?: string;
    q?: string;
  }): VaultDeliverableEntry[] {
    if (filter?.studioId !== undefined) {
      const validStudioId = StudioIdSchema.safeParse(filter.studioId);
      if (!validStudioId.success) {
        throw badRequest("Invalid studio identifier", "invalid_studio_id");
      }
    }
    const studioMap = new Map<string, StudioChannel>();
    for (const studio of this.catalog.studios) {
      studioMap.set(studio.id, studio);
    }
    const query = filter?.q?.trim().toLowerCase() ?? "";
    const entries: VaultDeliverableEntry[] = [];
    for (const deliverable of this.catalog.deliverables) {
      const studio = studioMap.get(deliverable.studioId);
      if (!studio) continue;
      if (filter?.studioId && deliverable.studioId !== filter.studioId) continue;
      if (filter?.category && studio.category !== filter.category) continue;
      if (filter?.verification && deliverable.verificationStatus !== filter.verification) continue;
      if (query) {
        const haystack = [
          deliverable.filename,
          deliverable.kind,
          deliverable.unverifiedReason ?? "",
          studio.name,
          studio.category,
        ]
          .join(" ")
          .toLowerCase();
        if (!haystack.includes(query)) continue;
      }
      entries.push({
        deliverable: structuredClone(deliverable),
        studioName: studio.name,
        studioCategory: studio.category,
      });
    }
    entries.sort((a, b) => b.deliverable.updatedAt.localeCompare(a.deliverable.updatedAt));
    return entries;
  }

  signOffDeliverable(
    studioId: string,
    artifactId: string,
    rawInput: HumanSignOffRequest,
  ): DeliverableArtifact {
    const validStudioId = StudioIdSchema.safeParse(studioId);
    const validArtifactId = StudioIdSchema.safeParse(artifactId);
    if (!validStudioId.success || !validArtifactId.success) {
      throw badRequest("Invalid studio or deliverable identifier", "invalid_studio_id");
    }
    if ((rawInput as { confirmedHuman?: unknown }).confirmedHuman !== true) {
      throw badRequest(
        "Explicit human confirmation (confirmedHuman: true) is required for sign-off",
        "human_confirmation_required",
      );
    }
    const input = HumanSignOffRequestSchema.parse(rawInput);
    const nextCatalog = cloneCatalog(this.catalog);
    const deliverable = nextCatalog.deliverables.find(
      (d) => d.studioId === validStudioId.data && d.id === validArtifactId.data,
    );
    if (!deliverable) {
      throw notFound(`Deliverable not found: ${artifactId}`, "deliverable_not_found");
    }
    if (input.expectedSha256 && input.expectedSha256 !== deliverable.sha256) {
      throw conflict("Deliverable digest changed since review started", "artifact_digest_mismatch");
    }
    const onDiskBytes = this.readContainedFile(
      [validStudioId.data, ARTIFACTS_BUCKET],
      deliverable.storageKey,
      MAX_ARTIFACT_BYTES,
    );
    if (sha256Hex(onDiskBytes) !== deliverable.sha256) {
      throw conflict("Deliverable content failed SHA-256 integrity check", "integrity_mismatch");
    }
    const iso = this.now().toISOString();
    const record: HumanSignOffRecord = {
      decision: input.decision,
      reviewer: input.reviewer,
      ...(input.note ? { note: input.note } : {}),
      artifactSha256: deliverable.sha256,
      signedAt: iso,
      confirmedHuman: true,
    };
    deliverable.signOffHistory = [...deliverable.signOffHistory, record].slice(
      -MAX_SIGN_OFF_HISTORY,
    );
    if (input.decision === "approved") {
      deliverable.verified = true;
      deliverable.verificationStatus = "verified";
      deliverable.unverifiedReason = null;
    } else {
      deliverable.verified = false;
      deliverable.verificationStatus = "recheck_requested";
      deliverable.unverifiedReason =
        input.recheckReason ??
        input.note ??
        deliverable.unverifiedReason ??
        "재검수가 요청되었습니다.";
    }
    deliverable.updatedAt = iso;
    const studio = nextCatalog.studios.find((s) => s.id === validStudioId.data);
    if (studio) {
      studio.lastActiveAt = iso;
      studio.updatedAt = iso;
    }
    this.commitCatalog(nextCatalog);
    return structuredClone(deliverable);
  }

  attachVisualEvidence(
    studioId: string,
    sessionId: string,
    rawInput: AttachVisualEvidenceRequest,
  ): VisualEvidenceItem {
    const validStudioId = StudioIdSchema.safeParse(studioId);
    const validSessionId = StudioIdSchema.safeParse(sessionId);
    if (!validStudioId.success || !validSessionId.success) {
      throw badRequest("Invalid studio or session identifier", "invalid_studio_id");
    }
    const declaredMime = (rawInput as { mimeType?: unknown }).mimeType;
    if (typeof declaredMime !== "string" || !isAllowedVisualEvidenceMime(declaredMime)) {
      throw new ServiceError(
        415,
        "unsupported_media_type",
        "Visual evidence only allows image/png, image/jpeg, or image/webp",
      );
    }
    if (
      typeof (rawInput as { filename?: unknown }).filename === "string" &&
      !isSafeFilename((rawInput as { filename: string }).filename)
    ) {
      throw badRequest("Unsafe visual evidence filename", "invalid_filename");
    }
    const input = AttachVisualEvidenceRequestSchema.parse(rawInput);
    if (this.catalog.evidence.length >= MAX_TOTAL_EVIDENCE) {
      throw conflict(
        `Total visual evidence limit reached (${MAX_TOTAL_EVIDENCE})`,
        "studio_evidence_limit_exceeded",
      );
    }
    const existingForSession = this.catalog.evidence.filter(
      (e) => e.studioId === validStudioId.data && e.sessionId === validSessionId.data,
    );
    if (existingForSession.length >= MAX_EVIDENCE_PER_SESSION) {
      throw conflict(
        `Visual evidence limit reached for session (${MAX_EVIDENCE_PER_SESSION})`,
        "studio_evidence_limit_exceeded",
      );
    }
    const nextCatalog = cloneCatalog(this.catalog);
    const studio = nextCatalog.studios.find((s) => s.id === validStudioId.data);
    if (!studio) {
      throw notFound(`Studio not found: ${studioId}`, "studio_not_found");
    }
    const session = nextCatalog.sessions.find(
      (s) => s.studioId === validStudioId.data && s.id === validSessionId.data,
    );
    if (!session) {
      throw notFound(`Session not found: ${sessionId}`, "studio_session_not_found");
    }
    const bytes = safeBase64Decode(input.dataBase64, MAX_VISUAL_EVIDENCE_BYTES);
    if (bytes.length === 0) {
      throw badRequest("Visual evidence payload cannot be empty", "empty_evidence");
    }
    if (!matchesVisualMagicBytes(input.mimeType, bytes)) {
      throw new ServiceError(
        415,
        "unsupported_media_type",
        `Image bytes do not match declared MIME type ${input.mimeType}`,
      );
    }
    const evidenceId = input.id ?? makeScopedId("ev");
    if (nextCatalog.evidence.some((e) => e.id === evidenceId)) {
      throw conflict(`Visual evidence already exists: ${evidenceId}`, "evidence_already_exists");
    }
    const storageKey = storageKeyForMime(evidenceId, input.mimeType);
    this.writeContainedFileAtomic([validStudioId.data, EVIDENCE_BUCKET], storageKey, bytes);

    const iso = this.now().toISOString();
    const item: VisualEvidenceItem = {
      id: evidenceId,
      studioId: validStudioId.data,
      sessionId: validSessionId.data,
      filename: input.filename,
      mimeType: input.mimeType,
      sizeBytes: bytes.length,
      sha256: sha256Hex(bytes),
      ...(input.caption ? { caption: input.caption } : {}),
      ...(input.timestampLabel ? { timestampLabel: input.timestampLabel } : {}),
      gridPosition: input.gridPosition ?? existingForSession.length,
      storageKey,
      createdAt: iso,
    };
    nextCatalog.evidence.push(item);
    session.updatedAt = iso;
    studio.lastActiveAt = iso;
    studio.updatedAt = iso;
    try {
      this.commitCatalog(nextCatalog);
    } catch (error) {
      this.unlinkContainedFileBestEffort([validStudioId.data, EVIDENCE_BUCKET], storageKey);
      throw error;
    }
    return structuredClone(item);
  }

  listVisualEvidence(studioId: string, sessionId?: string): VisualEvidenceItem[] {
    const detail = this.getStudio(studioId);
    if (!sessionId) return detail.evidence;
    const validSessionId = StudioIdSchema.safeParse(sessionId);
    if (!validSessionId.success) {
      throw badRequest("Invalid session identifier", "invalid_studio_id");
    }
    return detail.evidence.filter((e) => e.sessionId === validSessionId.data);
  }

  readVisualEvidenceContent(
    studioId: string,
    evidenceId: string,
  ): { item: VisualEvidenceItem; bytes: Buffer } {
    const validStudioId = StudioIdSchema.safeParse(studioId);
    const validEvidenceId = StudioIdSchema.safeParse(evidenceId);
    if (!validStudioId.success || !validEvidenceId.success) {
      throw badRequest("Invalid studio or evidence identifier", "invalid_studio_id");
    }
    const item = this.catalog.evidence.find(
      (e) => e.studioId === validStudioId.data && e.id === validEvidenceId.data,
    );
    if (!item) {
      throw notFound(`Visual evidence not found: ${evidenceId}`, "evidence_not_found");
    }
    const bytes = this.readContainedFile(
      [validStudioId.data, EVIDENCE_BUCKET],
      item.storageKey,
      MAX_VISUAL_EVIDENCE_BYTES,
    );
    if (sha256Hex(bytes) !== item.sha256) {
      throw conflict("Visual evidence failed SHA-256 integrity check", "integrity_mismatch");
    }
    return { item: structuredClone(item), bytes };
  }

  exportBackupManifest(studioId?: string): StudioBackupBundle {
    let scopeStudioId: string | null = null;
    let targetCatalog: StudioCatalog;
    let catalogBytes: Buffer;
    if (studioId !== undefined) {
      const validStudioId = StudioIdSchema.safeParse(studioId);
      if (!validStudioId.success) {
        throw badRequest("Invalid studio identifier", "invalid_studio_id");
      }
      const studio = this.catalog.studios.find((s) => s.id === validStudioId.data);
      if (!studio) {
        throw notFound(`Studio not found: ${studioId}`, "studio_not_found");
      }
      scopeStudioId = validStudioId.data;
      targetCatalog = StudioCatalogSchema.parse({
        schema: 1,
        studios: [structuredClone(studio)],
        sessions: structuredClone(
          this.catalog.sessions.filter((s) => s.studioId === validStudioId.data),
        ),
        deliverables: structuredClone(
          this.catalog.deliverables.filter((d) => d.studioId === validStudioId.data),
        ),
        evidence: structuredClone(
          this.catalog.evidence.filter((e) => e.studioId === validStudioId.data),
        ),
      });
      catalogBytes = Buffer.from(`${JSON.stringify(targetCatalog, null, 2)}\n`, "utf8");
    } else {
      catalogBytes = this.readContainedFile([], CATALOG_FILENAME, this.maxCatalogBytes);
      let diskCatalogJson: unknown;
      try {
        diskCatalogJson = JSON.parse(catalogBytes.toString("utf8"));
      } catch {
        throw conflict("Studio catalog on disk is not valid JSON", "corrupt_catalog");
      }
      const parsedDiskCatalog = StudioCatalogSchema.safeParse(diskCatalogJson);
      if (!parsedDiskCatalog.success) {
        throw conflict("Studio catalog on disk failed schema validation", "corrupt_catalog");
      }
      targetCatalog = parsedDiskCatalog.data;
    }

    const files: BackupFileEntry[] = [];
    let totalBytes = 0;

    const addFile = (relativePath: string, bytes: Buffer): void => {
      if (!isSafeBackupRelativePath(relativePath)) {
        throw badRequest(`Unsafe backup path: ${relativePath}`, "invalid_backup_path");
      }
      if (files.length >= MAX_BACKUP_FILES) {
        throw conflict(
          `Backup exceeds maximum file limit (${MAX_BACKUP_FILES}); export per studio with studioId`,
          "backup_limit_exceeded",
        );
      }
      if (bytes.length > MAX_BACKUP_FILE_BYTES) {
        throw conflict(`Backup file ${relativePath} exceeds maximum size`, "backup_file_too_large");
      }
      if (totalBytes + bytes.length > this.maxBackupTotalBytes) {
        throw conflict(
          `Backup exceeds maximum total size (${this.maxBackupTotalBytes} bytes); export per studio with studioId`,
          "backup_too_large",
        );
      }
      totalBytes += bytes.length;
      files.push({
        relativePath,
        sizeBytes: bytes.length,
        sha256: sha256Hex(bytes),
        contentBase64: bytes.toString("base64"),
      });
    };

    addFile(CATALOG_FILENAME, catalogBytes);

    if (scopeStudioId === null) {
      const recipesPath = join(this.studiosRootDir(), BACKUP_RECIPES_FILENAME);
      let hasRecipesFile = false;
      try {
        const stat = lstatSync(recipesPath);
        if (stat.isSymbolicLink()) {
          throw badRequest("Refusing to follow symbolic link", "invalid_studio_path");
        }
        hasRecipesFile = true;
      } catch (error) {
        if (error instanceof ServiceError) throw error;
        if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
      }
      if (hasRecipesFile) {
        const recipesBytes = this.readContainedFile(
          [],
          BACKUP_RECIPES_FILENAME,
          MAX_BACKUP_RECIPES_BYTES,
        );
        addFile(BACKUP_RECIPES_FILENAME, recipesBytes);
      }
    }

    for (const deliverable of targetCatalog.deliverables) {
      const bytes = this.readContainedFile(
        [deliverable.studioId, ARTIFACTS_BUCKET],
        deliverable.storageKey,
        MAX_ARTIFACT_BYTES,
      );
      if (!safeHexEqual(sha256Hex(bytes), deliverable.sha256)) {
        throw conflict("Deliverable content failed SHA-256 integrity check", "integrity_mismatch");
      }
      addFile(`${deliverable.studioId}/${ARTIFACTS_BUCKET}/${deliverable.storageKey}`, bytes);
    }

    for (const item of targetCatalog.evidence) {
      const bytes = this.readContainedFile(
        [item.studioId, EVIDENCE_BUCKET],
        item.storageKey,
        MAX_VISUAL_EVIDENCE_BYTES,
      );
      if (!safeHexEqual(sha256Hex(bytes), item.sha256)) {
        throw conflict("Visual evidence failed SHA-256 integrity check", "integrity_mismatch");
      }
      addFile(`${item.studioId}/${EVIDENCE_BUCKET}/${item.storageKey}`, bytes);
    }

    files.sort((a, b) => compareAscii(a.relativePath, b.relativePath));
    const manifestSha256 = computeBackupManifestSha256(scopeStudioId, files);
    return StudioBackupBundleSchema.parse({
      schema: 1,
      kind: "agentflow.studio.backup_manifest",
      scopeStudioId,
      createdAt: this.now().toISOString(),
      fileCount: files.length,
      totalBytes,
      files,
      manifestSha256,
    });
  }

  verifyBackupManifest(rawBundle: unknown): BackupVerificationResult {
    return verifyBackupManifest(rawBundle);
  }
}
