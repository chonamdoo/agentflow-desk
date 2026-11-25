import {
  closeSync,
  type Dirent,
  constants as fsConstants,
  fstatSync,
  lstatSync,
  openSync,
  readdirSync,
  readSync,
  realpathSync,
  type Stats,
} from "node:fs";
import { basename, isAbsolute, join, relative, sep } from "node:path";
import {
  type BringItOverImport,
  BringItOverImportSchema,
  type BringItOverSource,
  BringItOverSourceSchema,
} from "@codeden/contracts";
import type { ImportBundleFile, InstallIntentPreview } from "@codeden/contracts/bots";
import type { ScenarioImporter } from "../scenarios/scenario-importer";
import { defaultP45SecretScanner, sha256Hex } from "../scenarios/scenario-ports";

const MAX_IMPORT_FILE_BYTES = 64 * 1024;
const MAX_IMPORT_FILES = 16;

const ALLOWLIST_FILENAMES = new Set([
  "soul.md",
  "agent.md",
  "bot.md",
  "readme.md",
  "persona.md",
  "metadata.json",
  "recipe.json",
]);

const DENYLIST_DIR_NAMES = new Set([
  "credentials",
  "sessions",
  "identity",
  "vault",
  "mcp-tokens",
  "logs",
  ".git",
  ".ssh",
  ".gnupg",
]);

const DENYLIST_FILE_RES: readonly RegExp[] = [
  /^\.env(?:\.|$)/i,
  /^auth\.json$/i,
  /^config\.ya?ml$/i,
  /\.(?:pem|key|p12|pfx|crt|der|sqlite|sqlite3|db|db-wal|db-shm)$/i,
  /(?:secret|token|credential|password|apikey|api_key|cookie|keychain)/i,
];

export interface PinnedDirNode {
  readonly path: string;
  readonly dev: number;
  readonly ino: number;
}

export interface BringItOverFsPort {
  lstat(path: string): Stats;
  realpath(path: string): string;
  readdir(path: string): Dirent[];
  readRegularFileNoFollow(
    rootReal: string,
    candidatePath: string,
    maxBytes: number,
    pinnedChain?: readonly PinnedDirNode[],
  ): Buffer | null;
}

function isWithinRoot(rootReal: string, candidateReal: string): boolean {
  if (candidateReal === rootReal) return true;
  const prefix = rootReal.endsWith(sep) ? rootReal : `${rootReal}${sep}`;
  return candidateReal.startsWith(prefix);
}

function verifyPinnedDirChain(chain: readonly PinnedDirNode[]): boolean {
  for (const dir of chain) {
    let st: Stats;
    try {
      st = lstatSync(dir.path);
    } catch {
      return false;
    }
    if (st.isSymbolicLink() || !st.isDirectory() || st.dev !== dir.dev || st.ino !== dir.ino) {
      return false;
    }
  }
  return true;
}

function dirname(filePath: string): string {
  const idx = filePath.lastIndexOf(sep);
  if (idx <= 0) return sep;
  return filePath.slice(0, idx);
}

export function createDefaultBringItOverFsPort(): BringItOverFsPort {
  return {
    lstat: (path) => lstatSync(path),
    realpath: (path) => realpathSync(path),
    readdir: (path) => readdirSync(path, { withFileTypes: true }),
    readRegularFileNoFollow(rootReal, candidatePath, maxBytes, pinnedChain) {
      const rel = relative(rootReal, candidatePath);
      if (!rel || isAbsolute(rel) || rel === ".." || rel.startsWith(`..${sep}`)) {
        return null;
      }
      const segments = rel.split(sep).filter((s) => s.length > 0);
      if (segments.length === 0) return null;

      let rootStat: Stats;
      try {
        rootStat = lstatSync(rootReal);
      } catch {
        return null;
      }
      if (rootStat.isSymbolicLink() || !rootStat.isDirectory()) {
        return null;
      }
      if (pinnedChain && pinnedChain.length > 0) {
        const pinnedRoot = pinnedChain[pinnedChain.length - 1];
        if (
          !pinnedRoot ||
          pinnedRoot.dev !== rootStat.dev ||
          pinnedRoot.ino !== rootStat.ino ||
          !verifyPinnedDirChain(pinnedChain)
        ) {
          return null;
        }
      }

      const traversedDirs: PinnedDirNode[] = [
        { path: rootReal, dev: rootStat.dev, ino: rootStat.ino },
      ];
      let current = rootReal;
      let leafStat: Stats | null = null;
      for (let i = 0; i < segments.length; i += 1) {
        const seg = segments[i];
        if (!seg || seg === "." || seg === "..") return null;
        current = join(current, seg);
        let st: Stats;
        try {
          st = lstatSync(current);
        } catch {
          return null;
        }
        if (st.isSymbolicLink()) return null;
        if (i < segments.length - 1) {
          if (!st.isDirectory()) return null;
          traversedDirs.push({ path: current, dev: st.dev, ino: st.ino });
        } else {
          if (!st.isFile()) return null;
          leafStat = st;
        }
      }
      if (!leafStat) return null;

      let real: string;
      try {
        real = realpathSync(current);
      } catch {
        return null;
      }
      if (!isWithinRoot(rootReal, real)) return null;

      const flags =
        fsConstants.O_RDONLY |
        (typeof fsConstants.O_NOFOLLOW === "number" ? fsConstants.O_NOFOLLOW : 0);
      const dirFlags =
        fsConstants.O_RDONLY |
        (typeof fsConstants.O_DIRECTORY === "number" ? fsConstants.O_DIRECTORY : 0) |
        (typeof fsConstants.O_NOFOLLOW === "number" ? fsConstants.O_NOFOLLOW : 0);
      let fd: number | null = null;
      let parentFd: number | null = null;
      try {
        fd = openSync(real, flags);
        const st = fstatSync(fd);
        if (
          !st.isFile() ||
          st.dev !== leafStat.dev ||
          st.ino !== leafStat.ino ||
          st.size > maxBytes
        ) {
          return null;
        }
        if (pinnedChain && !verifyPinnedDirChain(pinnedChain)) {
          return null;
        }
        if (!verifyPinnedDirChain(traversedDirs)) {
          return null;
        }
        const expectedParent = traversedDirs[traversedDirs.length - 1];
        const parentPath = dirname(real);
        if (!expectedParent || !isWithinRoot(rootReal, parentPath)) {
          return null;
        }
        parentFd = openSync(parentPath, dirFlags);
        const parentStat = fstatSync(parentFd);
        if (
          !parentStat.isDirectory() ||
          parentStat.dev !== expectedParent.dev ||
          parentStat.ino !== expectedParent.ino
        ) {
          return null;
        }
        const chunkSize = Math.min(16_384, maxBytes + 1);
        const chunk = Buffer.allocUnsafe(chunkSize);
        const chunks: Buffer[] = [];
        let total = 0;
        while (true) {
          const budget = maxBytes + 1 - total;
          const toRead = Math.min(chunk.length, budget);
          if (toRead <= 0) {
            return null;
          }
          const bytesRead = readSync(fd, chunk, 0, toRead, null);
          if (bytesRead === 0) break;
          total += bytesRead;
          if (total > maxBytes) {
            return null;
          }
          chunks.push(Buffer.from(chunk.subarray(0, bytesRead)));
        }
        return Buffer.concat(chunks, total);
      } finally {
        if (parentFd !== null) {
          closeSync(parentFd);
        }
        if (fd !== null) {
          closeSync(fd);
        }
      }
    },
  };
}

function isDenylistedSegment(name: string): boolean {
  const lower = name.trim().toLowerCase();
  if (DENYLIST_DIR_NAMES.has(lower)) return true;
  if (lower.startsWith(".claude") || lower.startsWith(".codex")) return true;
  return DENYLIST_FILE_RES.some((re) => re.test(lower));
}

function isAllowlistedRootFile(name: string): boolean {
  const lower = name.trim().toLowerCase();
  if (isDenylistedSegment(lower)) return false;
  return ALLOWLIST_FILENAMES.has(lower);
}

function resolveSourceSegments(
  sourceId: BringItOverSource["sourceId"],
): { readonly segments: readonly string[]; readonly label: string } | null {
  if (sourceId === "hermes") {
    return { segments: [".hermes"], label: "Hermes" };
  }
  if (sourceId === "local_markdown") {
    return { segments: [".agentflow-desk", "bot-imports"], label: "로컬 마크다운 봇" };
  }
  return null;
}

function verifyRootFromCanonicalHome(
  homeDir: string,
  segments: readonly string[],
  fsPort: BringItOverFsPort,
): { readonly rootReal: string; readonly chain: readonly PinnedDirNode[] } | null {
  let homeReal: string;
  let homeRealStat: Stats;
  try {
    const homePre = fsPort.lstat(homeDir);
    if (homePre.isSymbolicLink() || !homePre.isDirectory()) return null;
    homeReal = fsPort.realpath(homeDir);
    homeRealStat = fsPort.lstat(homeReal);
    if (homeRealStat.isSymbolicLink() || !homeRealStat.isDirectory()) return null;
  } catch {
    return null;
  }

  const chain: PinnedDirNode[] = [{ path: homeReal, dev: homeRealStat.dev, ino: homeRealStat.ino }];
  let current = homeReal;
  for (const seg of segments) {
    current = join(current, seg);
    let st: Stats;
    try {
      st = fsPort.lstat(current);
    } catch {
      return null;
    }
    if (st.isSymbolicLink() || !st.isDirectory()) {
      return null;
    }
    chain.push({ path: current, dev: st.dev, ino: st.ino });
  }

  let rootReal: string;
  let rootRealStat: Stats;
  try {
    rootReal = fsPort.realpath(current);
    rootRealStat = fsPort.lstat(rootReal);
  } catch {
    return null;
  }
  const tailNode = chain[chain.length - 1];
  if (
    !tailNode ||
    rootRealStat.isSymbolicLink() ||
    !rootRealStat.isDirectory() ||
    rootRealStat.dev !== tailNode.dev ||
    rootRealStat.ino !== tailNode.ino ||
    !isWithinRoot(homeReal, rootReal)
  ) {
    return null;
  }
  return { rootReal, chain };
}

export function detectBringItOverCandidates(
  homeDir: string,
  fsPort: BringItOverFsPort = createDefaultBringItOverFsPort(),
): BringItOverSource[] {
  const candidates: Array<BringItOverSource["sourceId"]> = ["hermes", "local_markdown"];
  const results: BringItOverSource[] = [];
  for (const sourceId of candidates) {
    const resolved = resolveSourceSegments(sourceId);
    if (!resolved) continue;
    const detected = verifyRootFromCanonicalHome(homeDir, resolved.segments, fsPort) !== null;
    results.push(
      BringItOverSourceSchema.parse({
        sourceId,
        label: resolved.label,
        detected,
      }),
    );
  }
  return results;
}

export interface BringItOverPreviewInput {
  readonly homeDir: string;
  readonly sourceId: BringItOverSource["sourceId"];
  readonly ownerId: string;
  readonly importer: ScenarioImporter;
  readonly fsPort?: BringItOverFsPort;
}

export type BringItOverPreviewOutcome =
  | {
      readonly ok: true;
      readonly importPreview: BringItOverImport;
      readonly installPreview: InstallIntentPreview;
      readonly files: ImportBundleFile[];
      readonly suggestedName: string;
      readonly suggestedSummary: string;
      readonly suggestedInstructionsMd: string;
    }
  | {
      readonly ok: false;
      readonly code: "source_not_found" | "invalid_source" | "no_importable_metadata";
      readonly messageKo: string;
      readonly skippedPaths: readonly string[];
    };

function scrubSecretLines(raw: string): string {
  const lines = raw.split(/\r?\n/);
  const cleanLines: string[] = [];
  for (const line of lines) {
    const scan = defaultP45SecretScanner.scan(line);
    if (!scan.clean) {
      cleanLines.push("[REDACTED_SECRET]");
    } else {
      cleanLines.push(line);
    }
  }
  return cleanLines.join("\n");
}

function tryParseJsonObject(raw: string): Record<string, unknown> | null {
  try {
    const parsed: unknown = JSON.parse(raw);
    return typeof parsed === "object" && parsed !== null && !Array.isArray(parsed)
      ? (parsed as Record<string, unknown>)
      : null;
  } catch {
    return null;
  }
}

function extractNameAndSummary(
  sourceLabel: string,
  docs: ReadonlyArray<{ readonly relPath: string; readonly text: string }>,
): { readonly name: string; readonly summary: string; readonly instructionsMd: string } {
  let name = `${sourceLabel} Imported Bot`;
  let summary = `${sourceLabel}에서 비비밀 메타데이터만 안전하게 가져온 봇입니다.`;
  const instructionChunks: string[] = [];

  for (const doc of docs) {
    const lower = doc.relPath.toLowerCase();
    if (lower.endsWith(".json")) {
      const parsed = tryParseJsonObject(doc.text);
      if (parsed) {
        if (typeof parsed.name === "string" && parsed.name.trim()) {
          name = parsed.name.trim().slice(0, 80);
        }
        if (typeof parsed.description === "string" && parsed.description.trim()) {
          summary = parsed.description.trim().slice(0, 280);
        } else if (typeof parsed.role === "string" && parsed.role.trim()) {
          summary = parsed.role.trim().slice(0, 280);
        }
        if (typeof parsed.soulTemplate === "string" && parsed.soulTemplate.trim()) {
          instructionChunks.push(parsed.soulTemplate.trim());
        } else if (typeof parsed.instructions === "string" && parsed.instructions.trim()) {
          instructionChunks.push(parsed.instructions.trim());
        }
      }
    } else {
      const heading = /^#\s+(.+)$/m.exec(doc.text)?.[1]?.trim();
      if (heading && name === `${sourceLabel} Imported Bot`) {
        name = heading.slice(0, 80);
      }
      instructionChunks.push(doc.text.trim());
    }
  }

  const instructionsMd = instructionChunks.join("\n\n").slice(0, 16_000);
  return { name, summary, instructionsMd };
}

export function previewBringItOver(input: BringItOverPreviewInput): BringItOverPreviewOutcome {
  const fsPort = input.fsPort ?? createDefaultBringItOverFsPort();
  const resolved = resolveSourceSegments(input.sourceId);
  if (!resolved) {
    return {
      ok: false,
      code: "invalid_source",
      messageKo: "지원하지 않는 가져오기 원본입니다.",
      skippedPaths: [],
    };
  }

  const verifiedRoot = verifyRootFromCanonicalHome(input.homeDir, resolved.segments, fsPort);
  if (!verifiedRoot) {
    const leafName = resolved.segments[resolved.segments.length - 1] ?? input.sourceId;
    return {
      ok: false,
      code: "source_not_found",
      messageKo: "가져올 수 있는 안전한 원본 디렉터리를 찾지 못했습니다.",
      skippedPaths: [basename(leafName)],
    };
  }
  const { rootReal, chain: pinnedChain } = verifiedRoot;

  const skippedPaths: string[] = [];
  const importedDocs: Array<{ readonly relPath: string; readonly text: string }> = [];

  let rootEntries: Dirent[];
  try {
    rootEntries = [...fsPort.readdir(rootReal)].sort((a, b) => a.name.localeCompare(b.name));
  } catch {
    return {
      ok: false,
      code: "source_not_found",
      messageKo: "원본 디렉터리 목록을 읽을 수 없습니다.",
      skippedPaths,
    };
  }

  for (const entry of rootEntries) {
    if (importedDocs.length >= MAX_IMPORT_FILES) break;
    if (entry.isSymbolicLink()) {
      skippedPaths.push(entry.name);
      continue;
    }
    if (isDenylistedSegment(entry.name)) {
      skippedPaths.push(entry.name);
      continue;
    }
    const candidate = join(rootReal, entry.name);
    if (entry.isDirectory()) {
      if (entry.name.toLowerCase() !== "skills") {
        skippedPaths.push(`${entry.name}/`);
        continue;
      }
      let skillDirs: Dirent[] = [];
      try {
        skillDirs = [...fsPort.readdir(candidate)].sort((a, b) => a.name.localeCompare(b.name));
      } catch {
        skippedPaths.push("skills/");
        continue;
      }
      for (const sd of skillDirs) {
        if (importedDocs.length >= MAX_IMPORT_FILES) break;
        const relSkill = `skills/${sd.name}`;
        if (isDenylistedSegment(sd.name) || sd.isSymbolicLink() || !sd.isDirectory()) {
          skippedPaths.push(relSkill);
          continue;
        }
        const skillMdPath = join(candidate, sd.name, "SKILL.md");
        try {
          const bytes = fsPort.readRegularFileNoFollow(
            rootReal,
            skillMdPath,
            MAX_IMPORT_FILE_BYTES,
            pinnedChain,
          );
          if (!bytes || bytes.includes(0)) {
            skippedPaths.push(`${relSkill}/SKILL.md`);
            continue;
          }
          const text = scrubSecretLines(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
          importedDocs.push({ relPath: `${relSkill}/SKILL.md`, text });
        } catch {
          skippedPaths.push(`${relSkill}/SKILL.md`);
        }
      }
      continue;
    }

    if (!entry.isFile() || !isAllowlistedRootFile(entry.name)) {
      skippedPaths.push(entry.name);
      continue;
    }

    try {
      const bytes = fsPort.readRegularFileNoFollow(
        rootReal,
        candidate,
        MAX_IMPORT_FILE_BYTES,
        pinnedChain,
      );
      if (!bytes || bytes.includes(0)) {
        skippedPaths.push(entry.name);
        continue;
      }
      const text = scrubSecretLines(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
      importedDocs.push({ relPath: entry.name, text });
    } catch {
      skippedPaths.push(entry.name);
    }
  }

  if (importedDocs.length === 0) {
    return {
      ok: false,
      code: "no_importable_metadata",
      messageKo: "비밀 정보를 제외하고 가져올 수 있는 안전한 봇 메타데이터 파일이 없습니다.",
      skippedPaths,
    };
  }

  const extracted = extractNameAndSummary(resolved.label, importedDocs);
  const recipe = {
    schema: "agentflow.bot-recipe/2",
    name: extracted.name,
    role: extracted.summary,
    category: "custom",
    execTier: 1,
    soulTemplate: extracted.instructionsMd || extracted.summary,
    capabilityRequests: [],
    connectorRequirements: [],
    routines: [],
    deliverableSpecs: [
      {
        deliverableId: "imported_report",
        type: "research_report",
        required: true,
        signoffRequired: false,
      },
    ],
  };

  const files: ImportBundleFile[] = [
    {
      relPath: `${input.sourceId}-imported.recipe.json`,
      contentUtf8: JSON.stringify(recipe),
    },
  ];
  const installPreview = input.importer.previewInstall({
    ownerId: input.ownerId,
    format: "native_recipe_v2",
    files,
  });

  const bundleSha256 = sha256Hex(installPreview.bundleSha256);
  const importPreview = BringItOverImportSchema.parse({
    sourceId: input.sourceId,
    intentId: installPreview.intentId,
    bundleSha256: installPreview.bundleSha256 || bundleSha256,
    previewSha256: installPreview.previewSha256,
    importedFiles: importedDocs.map((d) => d.relPath),
    skippedPaths,
    autonomyLevel: 0,
    routinesPaused: true,
    scriptsInert: true,
  });

  return {
    ok: true,
    importPreview,
    installPreview,
    files,
    suggestedName: installPreview.pack?.title ?? extracted.name,
    suggestedSummary: installPreview.pack?.summary ?? extracted.summary,
    suggestedInstructionsMd: installPreview.pack?.instructionsMd ?? extracted.instructionsMd,
  };
}
