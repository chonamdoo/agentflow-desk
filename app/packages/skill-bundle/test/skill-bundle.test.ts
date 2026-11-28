import { execFileSync } from "node:child_process";
import {
  cpSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { extname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";
import { parseSkillMarkdown } from "../../../apps/server/src/bots/scenarios/skill-frontmatter";
import {
  DeskSkillDocumentError,
  deskBodyDigest,
  generateReviewedReleasesModule,
  getReviewedRelease,
  listReviewedReleases,
  lockSkillsRepo,
  materializeSkill,
  parseAndValidateSkillLock,
  REVIEWED_RELEASES,
  readSingleSkillMdNoFollow,
  sha256Hex,
  validateDeskSkillDocument,
  verifyEmbeddedReleases,
  verifyLock,
  verifyMaterialized,
} from "../src";

const tempDirs: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), prefix)));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

const REPO_ROOT = fileURLToPath(new URL("../../../../", import.meta.url));
const BASE_COMMIT = "4c74f1885b21c5440cfb7eb2562b8dd2f66a9cf0";

function collectSourceFiles(dir: string, out: string[] = []): string[] {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.name === "node_modules" || entry.name === "dist") continue;
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      collectSourceFiles(full, out);
    } else if (entry.isFile() && /\.(?:[cm]?ts|[cm]?js|tsx|jsx)$/.test(entry.name)) {
      out.push(full);
    }
  }
  return out;
}

function getAstParser(): (filename: string, source: string) => { program: unknown } {
  const requireFromVitest = createRequire(import.meta.resolve("vitest"));
  const viteEntry = requireFromVitest.resolve("vite");
  const requireFromVite = createRequire(viteEntry);
  const rolldownExp = requireFromVite("rolldown/experimental");
  if (typeof rolldownExp?.parseSync !== "function") {
    throw new Error("rolldown/experimental parseSync unavailable");
  }
  return rolldownExp.parseSync;
}

function walkEstree(node: unknown, visitor: (n: Record<string, unknown>) => void): void {
  if (!node || typeof node !== "object") return;
  if (Array.isArray(node)) {
    for (const item of node) walkEstree(item, visitor);
    return;
  }
  const obj = node as Record<string, unknown>;
  if (typeof obj.type !== "string") return;
  visitor(obj);
  for (const [k, v] of Object.entries(obj)) {
    if (k === "start" || k === "end" || k === "loc" || k === "range") continue;
    if (v && typeof v === "object") walkEstree(v, visitor);
  }
}

function extractModuleSpecifiers(source: string, filename: string): string[] {
  const parseSync = getAstParser();
  const ext = extname(filename).toLowerCase();
  const parseName = ext === ".mts" || ext === ".cts" ? `${filename}.ts` : filename;
  const ast = parseSync(parseName, source);
  const specifiers: string[] = [];

  walkEstree(ast.program, (node) => {
    if (
      (node.type === "ImportDeclaration" ||
        node.type === "ExportNamedDeclaration" ||
        node.type === "ExportAllDeclaration") &&
      node.source &&
      typeof (node.source as Record<string, unknown>).value === "string"
    ) {
      specifiers.push((node.source as Record<string, unknown>).value as string);
    }
    if (
      node.type === "ImportExpression" &&
      node.source &&
      (node.source as Record<string, unknown>).type === "Literal" &&
      typeof (node.source as Record<string, unknown>).value === "string"
    ) {
      specifiers.push((node.source as Record<string, unknown>).value as string);
    }
    if (node.type === "CallExpression") {
      const callee = node.callee as Record<string, unknown> | undefined;
      const args = node.arguments as Array<Record<string, unknown>> | undefined;
      if (
        callee?.type === "Identifier" &&
        callee.name === "require" &&
        args?.[0]?.type === "Literal" &&
        typeof args[0].value === "string"
      ) {
        specifiers.push(args[0].value);
      }
    }
  });

  return specifiers;
}

const FORBIDDEN_SPECIFIER_RE =
  /(?:^|\/)apps\/|^@codeden\/(?:server|runner|web|cli)(?:\/|$)|^@modelcontextprotocol\/|skills-mcp|^(?:node:)?sqlite$|^(?:node:)?net$|^(?:node:)?https?$/;

function findForbiddenImportSpecifiers(source: string, filename: string): string[] {
  return extractModuleSpecifiers(source, filename).filter((spec) =>
    FORBIDDEN_SPECIFIER_RE.test(spec),
  );
}

describe("@codeden/skill-bundle", () => {
  it("verifies the canonical repo skills.lock.json and embedded release registry", () => {
    const verify = verifyLock({
      repoRoot: REPO_ROOT,
      checkGenerated: true,
    });
    expect(verify.ok).toBe(true);
    if (verify.ok) {
      expect(verify.releaseCount).toBeGreaterThanOrEqual(1);
    }

    const embeddedCheck = verifyEmbeddedReleases();
    expect(embeddedCheck).toEqual({ ok: true, count: REVIEWED_RELEASES.length });

    const release = getReviewedRelease("qa-summary", "1.0.0");
    expect(release).not.toBeNull();
    expect(release?.toolPolicy).toEqual(["get_qa_request"]);
    expect(release?.revoked).toBe(false);

    const diskBytes = readFileSync(join(REPO_ROOT, "skills/desk/qa-summary/1.0.0/SKILL.md"));
    expect(release?.rawBytes.equals(diskBytes)).toBe(true);

    const parsedByServer = parseSkillMarkdown(diskBytes);
    expect(deskBodyDigest(parsedByServer.instructionsMd)).toEqual(release?.body);
    expect(listReviewedReleases().some((r) => r.id === "qa-summary" && r.version === "1.0.0")).toBe(
      true,
    );
  });

  it("B1: fails verifyLock when canonical SKILL.md is modified after locking", () => {
    const root = makeTempDir("skill-b1-");
    cpSync(join(REPO_ROOT, "skills"), join(root, "skills"), { recursive: true });
    expect(verifyLock({ repoRoot: root }).ok).toBe(true);

    const skillPath = join(root, "skills/desk/qa-summary/1.0.0/SKILL.md");
    writeFileSync(skillPath, `${readFileSync(skillPath, "utf8")}\nModified line.\n`, "utf8");

    const res = verifyLock({ repoRoot: root });
    expect(res.ok).toBe(false);
    if (!res.ok) {
      expect(res.code).toBe("digest_mismatch");
    }
  });

  it("B2: fails verifyLock --base-lock with release_rewritten if existing id@version changes", () => {
    const root = makeTempDir("skill-b2-");
    cpSync(join(REPO_ROOT, "skills"), join(root, "skills"), { recursive: true });
    const baseLockPath = join(root, "base-skills.lock.json");
    cpSync(join(root, "skills/skills.lock.json"), baseLockPath);

    const skillPath = join(root, "skills/desk/qa-summary/1.0.0/SKILL.md");
    writeFileSync(skillPath, `${readFileSync(skillPath, "utf8")}\nRewritten release.\n`, "utf8");
    const relock = lockSkillsRepo({
      repoRoot: root,
      baseCommit: BASE_COMMIT,
      writeFiles: false,
    });
    writeFileSync(join(root, "skills/skills.lock.json"), relock.lockJson, "utf8");

    const res = verifyLock({ repoRoot: root, baseLockPath });
    expect(res.ok).toBe(false);
    if (!res.ok) {
      expect(res.code).toBe("release_rewritten");
    }

    const baseLock = parseAndValidateSkillLock(readFileSync(baseLockPath, "utf8"));
    const firstSkill = baseLock.skills[0];
    const firstRel = firstSkill?.releases[0];
    if (!firstSkill || !firstRel) throw new Error("Expected qa-summary release");
    writeFileSync(
      join(root, "skills/skills.lock.json"),
      JSON.stringify(
        {
          schema: 1,
          skills: [
            {
              ...firstSkill,
              releases: [{ ...firstRel, toolPolicy: ["get_qa_request", "extra_tool"] }],
            },
          ],
        },
        null,
        2,
      ),
      "utf8",
    );
    cpSync(join(REPO_ROOT, "skills/desk"), join(root, "skills/desk"), { recursive: true });
    const policyTamper = verifyLock({ repoRoot: root, baseLockPath });
    expect(policyTamper.ok).toBe(false);
    if (!policyTamper.ok) {
      expect(policyTamper.code).toBe("release_rewritten");
    }
  });

  it("refuses symlinks on every segment and non-single-file desk directories", () => {
    const root = makeTempDir("skill-symlink-");
    mkdirSync(join(root, "skills/desk/qa-summary/1.0.0"), { recursive: true });
    const targetOutside = join(root, "outside.md");
    writeFileSync(
      targetOutside,
      readFileSync(join(REPO_ROOT, "skills/desk/qa-summary/1.0.0/SKILL.md")),
    );
    symlinkSync(targetOutside, join(root, "skills/desk/qa-summary/1.0.0/SKILL.md"));

    const fileSymlink = readSingleSkillMdNoFollow(root, "skills/desk/qa-summary/1.0.0");
    expect(fileSymlink.ok).toBe(false);
    if (!fileSymlink.ok) {
      expect(fileSymlink.code).toBe("symlink");
    }

    const dirRoot = makeTempDir("skill-dir-symlink-");
    mkdirSync(join(dirRoot, "real-release"), { recursive: true });
    writeFileSync(
      join(dirRoot, "real-release/SKILL.md"),
      readFileSync(join(REPO_ROOT, "skills/desk/qa-summary/1.0.0/SKILL.md")),
    );
    mkdirSync(join(dirRoot, "skills/desk/qa-summary"), { recursive: true });
    symlinkSync(join(dirRoot, "real-release"), join(dirRoot, "skills/desk/qa-summary/1.0.0"));

    const dirSymlink = readSingleSkillMdNoFollow(dirRoot, "skills/desk/qa-summary/1.0.0");
    expect(dirSymlink.ok).toBe(false);
    if (!dirSymlink.ok) {
      expect(dirSymlink.code).toBe("symlink");
    }

    const extraRoot = makeTempDir("skill-extra-file-");
    mkdirSync(join(extraRoot, "skills/desk/qa-summary/1.0.0"), { recursive: true });
    writeFileSync(
      join(extraRoot, "skills/desk/qa-summary/1.0.0/SKILL.md"),
      readFileSync(join(REPO_ROOT, "skills/desk/qa-summary/1.0.0/SKILL.md")),
    );
    writeFileSync(
      join(extraRoot, "skills/desk/qa-summary/1.0.0/helper.sh"),
      "#!/bin/sh\necho hi\n",
    );

    const extraRes = readSingleSkillMdNoFollow(extraRoot, "skills/desk/qa-summary/1.0.0");
    expect(extraRes.ok).toBe(false);
    if (!extraRes.ok) {
      expect(extraRes.code).toBe("not_single_skill_file");
    }
  });

  it("rejects allowed-tools, CRLF, hidden unicode, byte-limit violations, and dynamic syntax", () => {
    const validBase = (body: string, extraFrontmatter = "") =>
      Buffer.from(
        `---\nname: qa-summary\ndescription: Read-only QA summary.\nlicense: MIT\n${extraFrontmatter}metadata:\n  version: "1.0.0"\n---\n\n${body}\n`,
        "utf8",
      );

    expect(() =>
      validateDeskSkillDocument(
        validBase("Static instructions.", "allowed-tools: get_qa_request\n"),
        "qa-summary",
        "1.0.0",
      ),
    ).toThrowError(DeskSkillDocumentError);

    expect(() =>
      validateDeskSkillDocument(
        Buffer.from(
          '---\r\nname: qa-summary\r\ndescription: Desc\r\nlicense: MIT\r\nmetadata:\r\n  version: "1.0.0"\r\n---\r\n\r\nBody\r\n',
          "utf8",
        ),
      ),
    ).toThrowError(/LF-only/);

    expect(() =>
      validateDeskSkillDocument(validBase("Hidden\u200b character."), "qa-summary", "1.0.0"),
    ).toThrowError(/Hidden or control unicode/);

    expect(() =>
      validateDeskSkillDocument(validBase("Hidden\u202e bidi."), "qa-summary", "1.0.0"),
    ).toThrowError(/Hidden or control unicode/);

    expect(() =>
      validateDeskSkillDocument(validBase("Run with $ARGUMENTS now."), "qa-summary", "1.0.0"),
    ).toThrowError(/dynamic syntax/i);

    expect(() =>
      validateDeskSkillDocument(validBase("Exec !`whoami` now."), "qa-summary", "1.0.0"),
    ).toThrowError(/dynamic syntax/i);

    expect(() =>
      validateDeskSkillDocument(validBase(`Expand ${"$"}{HOME} now.`), "qa-summary", "1.0.0"),
    ).toThrowError(/dynamic syntax/i);

    expect(() =>
      validateDeskSkillDocument(validBase("hooks:\n  PreToolUse: bad"), "qa-summary", "1.0.0"),
    ).toThrowError(/dynamic syntax/i);

    const longBody = "a".repeat(32_769);
    expect(() =>
      validateDeskSkillDocument(validBase(longBody), "qa-summary", "1.0.0"),
    ).toThrowError(/exceeds 32768/);
  });

  it("detects tampering in embedded releases and ensures generated module matches lock", () => {
    const first = REVIEWED_RELEASES[0];
    expect(first).toBeDefined();
    if (!first) return;

    const tamperedBytes = Buffer.from(first.skillMdBase64, "base64");
    tamperedBytes[tamperedBytes.length - 2] =
      tamperedBytes[tamperedBytes.length - 2] === 65 ? 66 : 65;

    const res = verifyEmbeddedReleases([
      {
        ...first,
        skillMdBase64: tamperedBytes.toString("base64"),
      },
    ]);
    expect(res.ok).toBe(false);
    if (!res.ok) {
      expect(res.reason).toContain("embedded_file_digest_mismatch");
    }

    const lock = parseAndValidateSkillLock(
      readFileSync(join(REPO_ROOT, "skills/skills.lock.json"), "utf8"),
    );
    const map = new Map<string, Buffer>([
      ["qa-summary@1.0.0", readFileSync(join(REPO_ROOT, "skills/desk/qa-summary/1.0.0/SKILL.md"))],
    ]);
    const regenerated = generateReviewedReleasesModule(lock, map);
    const committed = readFileSync(
      join(REPO_ROOT, "app/packages/skill-bundle/src/generated/reviewed-releases.ts"),
      "utf8",
    );
    expect(regenerated).toBe(committed);
  });

  it("materializes per client and detects drift and parent/sibling/user-folder shadowing", () => {
    const root = makeTempDir("skill-mat-");
    const fakeHome = join(root, "home");
    const parentDir = join(root, "org");
    const projectDir = join(parentDir, "repo");
    mkdirSync(fakeHome, { recursive: true });
    mkdirSync(projectDir, { recursive: true });

    const matClaude = materializeSkill({ client: "claude", cwd: projectDir });
    expect(matClaude.activePath).toBe(join(projectDir, ".claude/skills/qa-summary/SKILL.md"));
    const verifiedClean = verifyMaterialized({
      client: "claude",
      cwd: projectDir,
      clientVersion: "2.1.331",
      homeDir: fakeHome,
    });
    expect(verifiedClean).toEqual({
      ok: true,
      client: "claude",
      clientVersion: "2.1.331",
      cwd: projectDir,
      activePath: join(projectDir, ".claude/skills/qa-summary/SKILL.md"),
      selectedSha256: matClaude.sha256,
      release: "qa-summary@1.0.0",
      shadowedBy: [],
    });

    const parentShadow = join(parentDir, ".claude/skills/qa-summary/SKILL.md");
    mkdirSync(join(parentDir, ".claude/skills/qa-summary"), { recursive: true });
    writeFileSync(parentShadow, "shadow\n", "utf8");

    const userShadow = join(fakeHome, ".claude/skills/qa-summary/SKILL.md");
    mkdirSync(join(fakeHome, ".claude/skills/qa-summary"), { recursive: true });
    writeFileSync(userShadow, "user-shadow\n", "utf8");

    const shadowed = verifyMaterialized({
      client: "claude",
      cwd: projectDir,
      homeDir: fakeHome,
    });
    expect(shadowed.ok).toBe(false);
    expect(shadowed.shadowedBy).toContain(parentShadow);
    expect(shadowed.shadowedBy).toContain(userShadow);

    rmSync(parentShadow);
    rmSync(userShadow);

    writeFileSync(matClaude.activePath, "drifted\n", "utf8");
    const drifted = verifyMaterialized({
      client: "claude",
      cwd: projectDir,
      homeDir: fakeHome,
    });
    expect(drifted.ok).toBe(false);
    expect(drifted.reason).toBe("active_skill_digest_drift");
    expect(drifted.selectedSha256).toBe(sha256Hex("drifted\n"));

    const codexProject = makeTempDir("skill-codex-");
    const matCodex = materializeSkill({ client: "codex", cwd: codexProject });
    expect(matCodex.activePath).toBe(join(codexProject, ".agents/skills/qa-summary/SKILL.md"));
    expect(verifyMaterialized({ client: "codex", cwd: codexProject, homeDir: fakeHome }).ok).toBe(
      true,
    );

    const cliOut = execFileSync(
      process.execPath,
      [
        "--import",
        fileURLToPath(import.meta.resolve("tsx")),
        join(REPO_ROOT, "app/packages/skill-bundle/src/bin.ts"),
        "verify",
        "--materialized",
        "--client",
        "codex",
        "--cwd",
        codexProject,
        "--home",
        fakeHome,
      ],
      { encoding: "utf8" },
    );
    expect(JSON.parse(cliOut).ok).toBe(true);
  });

  it("enforces §2.4 AST dependency direction for skill-bundle and contracts/src/skill-bundle.ts", () => {
    const skillBundleFiles = collectSourceFiles(join(REPO_ROOT, "app/packages/skill-bundle/src"));
    const targetFiles = [
      ...skillBundleFiles,
      join(REPO_ROOT, "app/packages/contracts/src/skill-bundle.ts"),
    ];

    for (const filePath of targetFiles) {
      const source = readFileSync(filePath, "utf8");
      const forbidden = findForbiddenImportSpecifiers(source, filePath);
      expect(forbidden, filePath).toEqual([]);
    }

    expect(
      findForbiddenImportSpecifiers(
        'import { Server } from "@modelcontextprotocol/sdk/server";',
        "synthetic.ts",
      ),
    ).toEqual(["@modelcontextprotocol/sdk/server"]);
    expect(
      findForbiddenImportSpecifiers('import { DatabaseSync } from "node:sqlite";', "synthetic.ts"),
    ).toEqual(["node:sqlite"]);
    expect(
      findForbiddenImportSpecifiers('import { createServer } from "node:http";', "synthetic.ts"),
    ).toEqual(["node:http"]);
    expect(
      findForbiddenImportSpecifiers(
        'import { foo } from "../../../apps/server/src/index";',
        "synthetic.ts",
      ),
    ).toEqual(["../../../apps/server/src/index"]);
  });
});
