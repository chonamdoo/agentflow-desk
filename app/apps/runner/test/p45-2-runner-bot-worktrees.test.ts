import { execFileSync } from "node:child_process";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { previewMergeConflicts } from "../src/workspace/bot-worktrees/conflict-preview";
import {
  assertNotCodingCommonRepo,
  buildHardenedGitEnv,
  execHardenedGit,
  HOSTILE_GIT_CONFIG_FLAGS,
  InspectionGitError,
  inspectDirtyState,
  parseGitVersion,
  registerMidScanTestHook,
  resolveGitConfigPath,
  runInspectionGitCommand,
} from "../src/workspace/bot-worktrees/inspection-git";
import {
  createLockedInspectionCheckout,
  ensureDeskPrivateMirror,
  removeLockedInspectionCheckout,
} from "../src/workspace/bot-worktrees/locked-checkout";
import {
  buildBwrapMaskArgsFromScan,
  buildSeatbeltDenyRulesFromScan,
  NestedRepoGuardError,
  scanNestedProtectedRepos,
} from "../src/workspace/bot-worktrees/nested-repo-guard";
import { ShadowGitCheckpointer } from "../src/workspace/bot-worktrees/shadow-git-checkpointer";

const tempDirs: string[] = [];

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) {
      rmSync(dir, { recursive: true, force: true });
    }
  }
});

function makeTempDir(prefix: string): string {
  const dir = realpathSync.native(mkdtempSync(join(tmpdir(), prefix)));
  tempDirs.push(dir);
  return dir;
}

function initCodingRepo(repoDir: string): {
  baseSha: string;
  featureSha: string;
  conflictSha: string;
  modifyDeleteSha: string;
} {
  mkdirSync(repoDir, { recursive: true });
  execFileSync("git", ["init", "-b", "main", repoDir], { stdio: "pipe" });
  execFileSync("git", ["-C", repoDir, "config", "user.email", "dev@example.test"], {
    stdio: "pipe",
  });
  execFileSync("git", ["-C", repoDir, "config", "user.name", "Dev"], { stdio: "pipe" });

  writeFileSync(
    join(repoDir, "app.ts"),
    "export const version = 1;\nexport const name = 'base';\n",
  );
  writeFileSync(join(repoDir, "drop-me.ts"), "export const doomed = true;\n");
  execFileSync("git", ["-C", repoDir, "add", "app.ts", "drop-me.ts"], { stdio: "pipe" });
  execFileSync("git", ["-C", repoDir, "commit", "-m", "base"], { stdio: "pipe" });
  const baseSha = execFileSync("git", ["-C", repoDir, "rev-parse", "HEAD"], {
    encoding: "utf8",
  }).trim();

  execFileSync("git", ["-C", repoDir, "checkout", "-b", "feat-clean"], { stdio: "pipe" });
  writeFileSync(join(repoDir, "feature.ts"), "export const feat = true;\n");
  execFileSync("git", ["-C", repoDir, "add", "feature.ts"], { stdio: "pipe" });
  execFileSync("git", ["-C", repoDir, "commit", "-m", "feat clean"], { stdio: "pipe" });
  const featureSha = execFileSync("git", ["-C", repoDir, "rev-parse", "HEAD"], {
    encoding: "utf8",
  }).trim();

  execFileSync("git", ["-C", repoDir, "checkout", "main"], { stdio: "pipe" });
  writeFileSync(
    join(repoDir, "app.ts"),
    "export const version = 2;\nexport const name = 'main';\n",
  );
  writeFileSync(join(repoDir, "main-only.ts"), "export const onlyOnMain = true;\n");
  writeFileSync(join(repoDir, "drop-me.ts"), "export const editedOnMain = true;\n");
  execFileSync("git", ["-C", repoDir, "add", "app.ts", "main-only.ts", "drop-me.ts"], {
    stdio: "pipe",
  });
  execFileSync("git", ["-C", repoDir, "commit", "-m", "main edit"], { stdio: "pipe" });

  execFileSync("git", ["-C", repoDir, "checkout", "-b", "feat-conflict", baseSha], {
    stdio: "pipe",
  });
  writeFileSync(
    join(repoDir, "app.ts"),
    "export const version = 99;\nexport const name = 'conflict';\n",
  );
  execFileSync("git", ["-C", repoDir, "add", "app.ts"], { stdio: "pipe" });
  execFileSync("git", ["-C", repoDir, "commit", "-m", "conflict edit"], { stdio: "pipe" });
  const conflictSha = execFileSync("git", ["-C", repoDir, "rev-parse", "HEAD"], {
    encoding: "utf8",
  }).trim();

  execFileSync("git", ["-C", repoDir, "checkout", "-b", "feat-mod-del", baseSha], {
    stdio: "pipe",
  });
  execFileSync("git", ["-C", repoDir, "rm", "drop-me.ts"], { stdio: "pipe" });
  execFileSync("git", ["-C", repoDir, "commit", "-m", "delete drop-me"], { stdio: "pipe" });
  const modifyDeleteSha = execFileSync("git", ["-C", repoDir, "rev-parse", "HEAD"], {
    encoding: "utf8",
  }).trim();

  execFileSync("git", ["-C", repoDir, "checkout", "main"], { stdio: "pipe" });
  return { baseSha, featureSha, conflictSha, modifyDeleteSha };
}

describe("P4.5-2 Runner Desk-Private Inspection Git, Hostile Guards, Shadow Checkpointer & Nested Repo Guard", () => {
  it("uses Desk-private bare mirror with zero mutations to coding <common>, proves hostile diff.external fires only when unhardened, and validates botId/worktreePath boundaries", async () => {
    const root = makeTempDir("p45-2-mirror-");
    const codingRepo = join(root, "coding-repo");
    const deskHome = join(root, "desk-home");
    const markerFile = join(root, "hostile-hook-ran.txt");
    const evilScript = join(root, "evil-diff.sh");
    writeFileSync(evilScript, `#!/bin/sh\necho DIFF_RAN > "${markerFile}"\nexit 0\n`);
    chmodSync(evilScript, 0o755);

    const { featureSha } = initCodingRepo(codingRepo);

    const afLedgerDir = join(codingRepo, ".git", "agent-flow", "runs", "run-1");
    mkdirSync(afLedgerDir, { recursive: true });
    const afLedgerFile = join(afLedgerDir, "events.jsonl");
    writeFileSync(afLedgerFile, '{"type":"run.done"}\n');

    const hostileConfigPath = join(codingRepo, ".git", "config");
    const originalConfig = readFileSync(hostileConfigPath, "utf8");
    const hostileAdditions = [
      "[core]",
      `\tfsmonitor = "${evilScript}"`,
      `\tpager = "${evilScript}"`,
      "[diff]",
      `\texternal = "${evilScript}"`,
    ].join("\n");
    writeFileSync(hostileConfigPath, `${originalConfig}\n${hostileAdditions}\n`);

    const beforeRefs = execFileSync("git", ["-C", codingRepo, "show-ref"], {
      encoding: "utf8",
    });
    const beforeCommonMtime = statSync(join(codingRepo, ".git")).mtimeMs;
    const beforeAfMtime = statSync(afLedgerFile).mtimeMs;
    const beforeWorktreesExists = existsSync(join(codingRepo, ".git", "worktrees"));

    expect(HOSTILE_GIT_CONFIG_FLAGS).toContain("protocol.file.allow=never");
    expect(HOSTILE_GIT_CONFIG_FLAGS).toContain("core.fsmonitor=");
    expect(HOSTILE_GIT_CONFIG_FLAGS).toContain("core.hooksPath=/dev/null");
    expect(HOSTILE_GIT_CONFIG_FLAGS).toContain("diff.external=");
    expect(HOSTILE_GIT_CONFIG_FLAGS).toContain("core.pager=cat");
    expect(HOSTILE_GIT_CONFIG_FLAGS).toContain("core.excludesFile=/dev/null");
    expect(HOSTILE_GIT_CONFIG_FLAGS).toContain("core.ignoreStat=false");
    expect(HOSTILE_GIT_CONFIG_FLAGS).toContain("core.checkStat=default");
    expect(HOSTILE_GIT_CONFIG_FLAGS).toContain("core.trustctime=true");
    expect(HOSTILE_GIT_CONFIG_FLAGS).toContain("log.showSignature=false");
    expect(HOSTILE_GIT_CONFIG_FLAGS).toContain("--no-replace-objects");
    expect(buildHardenedGitEnv().GIT_OPTIONAL_LOCKS).toBe("0");

    const hardenedDiff = await execHardenedGit([
      "-C",
      codingRepo,
      "diff",
      "--no-ext-diff",
      "HEAD~1",
      "HEAD",
    ]);
    expect(hardenedDiff.exitCode).toBe(0);
    expect(existsSync(markerFile)).toBe(false);
    await execHardenedGit(["-C", codingRepo, "diff", "HEAD~1", "HEAD"], {
      allowNonZeroExit: true,
    });
    expect(existsSync(markerFile)).toBe(false);

    const checkout = await createLockedInspectionCheckout({
      deskHome,
      botId: "bot-alpha",
      repoIdSlug: "repo-alpha",
      slug: "wt_inspect_1",
      sourceRepoDir: codingRepo,
      commitSha: featureSha,
      lockReason: "desk-inspection",
    });

    expect(existsSync(join(checkout.checkoutPath, "feature.ts"))).toBe(true);
    expect(existsSync(markerFile)).toBe(false);
    expect(existsSync(join(codingRepo, ".git", "worktrees"))).toBe(beforeWorktreesExists);
    expect(execFileSync("git", ["-C", codingRepo, "show-ref"], { encoding: "utf8" })).toBe(
      beforeRefs,
    );
    expect(statSync(join(codingRepo, ".git")).mtimeMs).toBe(beforeCommonMtime);
    expect(statSync(afLedgerFile).mtimeMs).toBe(beforeAfMtime);

    expect(() => assertNotCodingCommonRepo(codingRepo, [codingRepo])).toThrow(InspectionGitError);
    await expect(
      runInspectionGitCommand(
        checkout.mirrorRepoPath,
        { kind: "init_bare_mirror" },
        { deskHome, botId: "../escape", forbiddenCodingRepoRoots: [codingRepo] },
      ),
    ).rejects.toThrow();
    await expect(
      runInspectionGitCommand(
        checkout.mirrorRepoPath,
        { kind: "worktree_prune_expire_now" } as never,
        { deskHome, botId: "bot-alpha", forbiddenCodingRepoRoots: [codingRepo] },
      ),
    ).rejects.toThrow();
    await expect(
      runInspectionGitCommand(
        checkout.mirrorRepoPath,
        { kind: "status_porcelain", worktreePath: codingRepo },
        { deskHome, botId: "bot-alpha", forbiddenCodingRepoRoots: [codingRepo] },
      ),
    ).rejects.toMatchObject({ code: "E_OUTSIDE_DESK_PRIVATE_ROOT" });
    await expect(
      runInspectionGitCommand(
        checkout.mirrorRepoPath,
        { kind: "rev_list_ahead_count", worktreePath: codingRepo, upstreamRef: "HEAD" },
        { deskHome, botId: "bot-alpha", forbiddenCodingRepoRoots: [codingRepo] },
      ),
    ).rejects.toMatchObject({ code: "E_OUTSIDE_DESK_PRIVATE_ROOT" });

    writeFileSync(join(checkout.checkoutPath, "dirty.txt"), "uncommitted\n");
    const dirtyRemoval = await removeLockedInspectionCheckout({
      deskHome,
      botId: "bot-alpha",
      mirrorRepoPath: checkout.mirrorRepoPath,
      checkoutPath: checkout.checkoutPath,
      expectedBaseCommitSha: featureSha,
      forbiddenCodingRepoRoots: [codingRepo],
    });
    expect(dirtyRemoval.removed).toBe(false);
    expect(dirtyRemoval.inspection.reason).toBe("untracked_or_modified_files");
    expect(existsSync(checkout.checkoutPath)).toBe(true);

    rmSync(join(checkout.checkoutPath, "dirty.txt"));
    const cleanRemoval = await removeLockedInspectionCheckout({
      deskHome,
      botId: "bot-alpha",
      mirrorRepoPath: checkout.mirrorRepoPath,
      checkoutPath: checkout.checkoutPath,
      expectedBaseCommitSha: featureSha,
      forbiddenCodingRepoRoots: [codingRepo],
    });
    expect(cleanRemoval.removed).toBe(true);
    expect(cleanRemoval.inspection.reason).toBe("clean");
    expect(existsSync(checkout.checkoutPath)).toBe(false);
    expect(existsSync(markerFile)).toBe(false);
    expect(existsSync(join(codingRepo, ".git", "worktrees"))).toBe(beforeWorktreesExists);
    expect(execFileSync("git", ["-C", codingRepo, "show-ref"], { encoding: "utf8" })).toBe(
      beforeRefs,
    );
    expect(statSync(join(codingRepo, ".git")).mtimeMs).toBe(beforeCommonMtime);
    expect(statSync(afLedgerFile).mtimeMs).toBe(beforeAfMtime);

    execFileSync("git", ["-C", codingRepo, "diff", "HEAD~1", "HEAD"], { stdio: "pipe" });
    expect(existsSync(markerFile)).toBe(true);
  });

  it("blocks removal on detached-HEAD local commit, tampered .git pointer, mid-scan config TOCTOU mutation, or unsupported git version", async () => {
    const root = makeTempDir("p45-2-toctou-");
    const codingRepo = join(root, "coding-repo");
    const deskHome = join(root, "desk-home");
    const { featureSha } = initCodingRepo(codingRepo);

    const checkout = await createLockedInspectionCheckout({
      deskHome,
      botId: "bot-toctou",
      repoIdSlug: "repo-toctou",
      slug: "wt_toctou_1",
      sourceRepoDir: codingRepo,
      commitSha: featureSha,
      lockReason: "toctou-check",
    });

    const cfgPath = resolveGitConfigPath(checkout.checkoutPath);
    expect(cfgPath).not.toBeNull();

    const token = {};
    const carrier = registerMidScanTestHook(token, () => {
      if (cfgPath) {
        const current = readFileSync(cfgPath, "utf8");
        writeFileSync(cfgPath, `${current}\n[p45]\n\tmutated = true\n`);
      }
    });

    const toctouOutcome = await removeLockedInspectionCheckout({
      deskHome,
      botId: "bot-toctou",
      mirrorRepoPath: checkout.mirrorRepoPath,
      checkoutPath: checkout.checkoutPath,
      expectedBaseCommitSha: featureSha,
      dirtyOptions: { testHookCarrier: carrier },
    });
    expect(toctouOutcome.removed).toBe(false);
    expect(toctouOutcome.inspection.reason).toBe("config_mutated_mid_scan");
    expect(toctouOutcome.inspection.configSha256Before).not.toBe(
      toctouOutcome.inspection.configSha256After,
    );

    const oldGit = await inspectDirtyState(checkout.checkoutPath, {
      mirrorRepoPath: checkout.mirrorRepoPath,
      expectedBaseCommitSha: featureSha,
      gitVersionOverride: "git version 2.34.1",
    });
    expect(oldGit.safeToRemove).toBe(false);
    expect(oldGit.reason).toBe("git_version_unsupported");
    expect(parseGitVersion("git version 2.36.0").supported).toBe(true);
    expect(parseGitVersion("git version 2.35.9").supported).toBe(false);

    writeFileSync(join(checkout.checkoutPath, "bot-local.txt"), "local commit\n");
    execFileSync("git", ["-C", checkout.checkoutPath, "add", "bot-local.txt"], { stdio: "pipe" });
    execFileSync(
      "git",
      [
        "-C",
        checkout.checkoutPath,
        "-c",
        "user.name=Bot",
        "-c",
        "user.email=bot@test",
        "commit",
        "-m",
        "local detached commit",
      ],
      { stdio: "pipe" },
    );
    const localCommitOutcome = await removeLockedInspectionCheckout({
      deskHome,
      botId: "bot-toctou",
      mirrorRepoPath: checkout.mirrorRepoPath,
      checkoutPath: checkout.checkoutPath,
      expectedBaseCommitSha: featureSha,
    });
    expect(localCommitOutcome.removed).toBe(false);
    expect(localCommitOutcome.inspection.reason).toBe("unpushed_commits");
    expect(localCommitOutcome.inspection.unpushedCommitCount).toBe(1);

    writeFileSync(join(checkout.checkoutPath, ".git"), `gitdir: ${join(codingRepo, ".git")}\n`);
    const tamperedPointerOutcome = await removeLockedInspectionCheckout({
      deskHome,
      botId: "bot-toctou",
      mirrorRepoPath: checkout.mirrorRepoPath,
      checkoutPath: checkout.checkoutPath,
      expectedBaseCommitSha: featureSha,
    });
    expect(tamperedPointerOutcome.removed).toBe(false);
    expect(tamperedPointerOutcome.inspection.reason).toBe("gitdir_tampered");
  });

  it("previews clean three-dot diffs, content conflicts, and modify/delete conflicts via git merge-tree --write-tree and rejects git errors", async () => {
    const root = makeTempDir("p45-2-merge-");
    const codingRepo = join(root, "coding-repo");
    const deskHome = join(root, "desk-home");
    const { featureSha, conflictSha, modifyDeleteSha } = initCodingRepo(codingRepo);
    const mainSha = execFileSync("git", ["-C", codingRepo, "rev-parse", "main"], {
      encoding: "utf8",
    }).trim();

    const mirrorPath = await ensureDeskPrivateMirror({
      deskHome,
      botId: "bot-merge",
      repoIdSlug: "repo-merge",
      forbiddenCodingRepoRoots: [codingRepo],
    });
    const gitOptions = {
      deskHome,
      botId: "bot-merge",
      forbiddenCodingRepoRoots: [codingRepo],
    };

    for (const sha of [mainSha, featureSha, conflictSha, modifyDeleteSha]) {
      await runInspectionGitCommand(
        mirrorPath,
        { kind: "transfer_pinned_commit", sourceRepoDir: codingRepo, commitSha: sha },
        gitOptions,
      );
    }

    const cleanPreview = await previewMergeConflicts({
      mirrorRepoPath: mirrorPath,
      baseCommitSha: mainSha,
      headCommitSha: featureSha,
      gitOptions,
    });
    expect(cleanPreview.hasConflicts).toBe(false);
    expect(cleanPreview.conflictingPaths).toEqual([]);
    expect(cleanPreview.treeSha).toMatch(/^[0-9a-f]{40}$/);
    expect(cleanPreview.files.some((f) => f.filePath === "feature.ts")).toBe(true);
    expect(cleanPreview.files.some((f) => f.filePath === "main-only.ts")).toBe(false);

    const conflictPreview = await previewMergeConflicts({
      mirrorRepoPath: mirrorPath,
      baseCommitSha: mainSha,
      headCommitSha: conflictSha,
      gitOptions,
    });
    expect(conflictPreview.hasConflicts).toBe(true);
    expect(conflictPreview.conflictingPaths).toContain("app.ts");
    expect(conflictPreview.hunks.some((h) => h.filePath === "app.ts")).toBe(true);

    const modDelPreview = await previewMergeConflicts({
      mirrorRepoPath: mirrorPath,
      baseCommitSha: mainSha,
      headCommitSha: modifyDeleteSha,
      gitOptions,
    });
    expect(modDelPreview.hasConflicts).toBe(true);
    expect(modDelPreview.conflictingPaths).toEqual(["drop-me.ts"]);

    await expect(
      previewMergeConflicts({
        mirrorRepoPath: mirrorPath,
        baseCommitSha: mainSha,
        headCommitSha: "f".repeat(40),
        gitOptions,
      }),
    ).rejects.toMatchObject({ code: "E_GIT_EXEC_FAILED" });
  });

  it("checkpoints and restores non-coding scratch runs, cleans untracked files, flags unremoved large files honestly, and refuses coding-repo descendants", async () => {
    const root = makeTempDir("p45-2-shadow-");
    const deskHome = join(root, "desk-home");
    const scratchDir = join(root, "scratch");
    mkdirSync(scratchDir, { recursive: true });
    const koreanName = "보고서 요약.md";
    const spacedName = "  spaced name.txt ";
    writeFileSync(join(scratchDir, "notes.md"), "v1 content\n");
    writeFileSync(join(scratchDir, koreanName), "한글 본문 v1\n");
    writeFileSync(join(scratchDir, spacedName), "spaced v1\n");

    const checkpointer = new ShadowGitCheckpointer({
      deskHome,
      botId: "bot-shadow",
      runId: "run-shadow-1",
      scratchDir,
      maxFileBytes: 1024,
      clock: () => 1_700_000_000_000,
    });

    const chk1 = await checkpointer.createCheckpoint("step-1");
    expect(chk1.completeUndoGuaranteed).toBe(true);
    expect(chk1.skippedLargeFiles).toEqual([]);
    expect(chk1.fileCount).toBe(3);

    writeFileSync(join(scratchDir, "notes.md"), "v2 modified\n");
    writeFileSync(join(scratchDir, koreanName), "한글 본문 v2\n");
    writeFileSync(join(scratchDir, spacedName), "spaced v2\n");
    writeFileSync(join(scratchDir, "temp-extra.txt"), "untracked small file\n");
    writeFileSync(join(scratchDir, "huge.bin"), Buffer.alloc(2048, 0x41));

    const chk2 = await checkpointer.createCheckpoint("step-2");
    expect(chk2.completeUndoGuaranteed).toBe(false);
    expect(chk2.skippedLargeFiles).toEqual([{ relativePath: "huge.bin", sizeBytes: 2048 }]);

    const restoredWithHuge = await checkpointer.restoreCheckpoint(chk1.commitSha);
    expect(restoredWithHuge.restoredCommitSha).toBe(chk1.commitSha);
    expect(restoredWithHuge.completeUndoGuaranteed).toBe(false);
    expect(restoredWithHuge.skippedLargeFiles).toEqual([
      { relativePath: "huge.bin", sizeBytes: 2048 },
    ]);
    expect(readFileSync(join(scratchDir, "notes.md"), "utf8")).toBe("v1 content\n");
    expect(readFileSync(join(scratchDir, koreanName), "utf8")).toBe("한글 본문 v1\n");
    expect(readFileSync(join(scratchDir, spacedName), "utf8")).toBe("spaced v1\n");
    expect(existsSync(join(scratchDir, "temp-extra.txt"))).toBe(false);
    expect(existsSync(join(scratchDir, "huge.bin"))).toBe(true);

    rmSync(join(scratchDir, "huge.bin"));
    const restoredClean = await checkpointer.restoreCheckpoint(chk1.commitSha);
    expect(restoredClean.completeUndoGuaranteed).toBe(true);
    expect(restoredClean.skippedLargeFiles).toEqual([]);

    const repoRoot = join(root, "nested-coding-repo");
    const nestedScratch = join(repoRoot, "apps", "scratch-sub");
    mkdirSync(join(repoRoot, ".git"), { recursive: true });
    mkdirSync(nestedScratch, { recursive: true });
    const badCheckpointer = new ShadowGitCheckpointer({
      deskHome,
      botId: "bot-shadow",
      runId: "run-shadow-2",
      scratchDir: nestedScratch,
    });
    await expect(badCheckpointer.createCheckpoint("bad")).rejects.toMatchObject({
      code: "E_CODING_COMMON_MUTATION_FORBIDDEN",
    });
  });

  it("discovers nested .git dirs, gitdir pointer files + targets, and agent-flow dirs, failing closed on caps and symlinks", async () => {
    const root = makeTempDir("p45-2-nested-");
    const ws = join(root, "ws");
    mkdirSync(join(ws, "pkg-a", ".git"), { recursive: true });
    mkdirSync(join(ws, "pkg-b"), { recursive: true });
    mkdirSync(join(ws, "internal-gitdir"), { recursive: true });
    writeFileSync(join(ws, "pkg-b", ".git"), "gitdir: ../internal-gitdir\n");
    mkdirSync(join(ws, "common-mirror", "agent-flow", "runs"), { recursive: true });
    mkdirSync(join(ws, "deep", "level2", "level3"), { recursive: true });

    const scan = await scanNestedProtectedRepos(ws);
    expect(scan.complete).toBe(true);
    const kinds = new Set(scan.findings.map((f) => f.kind));
    expect(kinds.has("git_dir")).toBe(true);
    expect(kinds.has("git_file")).toBe(true);
    expect(kinds.has("git_file_target")).toBe(true);
    expect(kinds.has("agent_flow_dir")).toBe(true);

    const bwrapArgs = buildBwrapMaskArgsFromScan(scan);
    expect(bwrapArgs).toContain("--tmpfs");
    expect(bwrapArgs).toContain("--ro-bind");
    expect(bwrapArgs).toContain("/dev/null");
    expect(bwrapArgs).toContain(join(ws, "common-mirror", "agent-flow"));

    const seatbeltRules = buildSeatbeltDenyRulesFromScan(scan);
    expect(seatbeltRules.some((r) => r.includes("agent-flow"))).toBe(true);
    expect(seatbeltRules.some((r) => r.includes("internal-gitdir"))).toBe(true);

    await expect(scanNestedProtectedRepos(ws, { maxDepth: 1 })).rejects.toBeInstanceOf(
      NestedRepoGuardError,
    );
    await expect(scanNestedProtectedRepos(ws, { maxEntries: 2 })).rejects.toMatchObject({
      code: "E_NESTED_SCAN_ENTRIES_EXCEEDED",
    });
    await expect(scanNestedProtectedRepos(ws, { maxFindings: 1 })).rejects.toMatchObject({
      code: "E_NESTED_SCAN_FINDINGS_EXCEEDED",
    });

    const symWs = join(root, "sym-ws");
    mkdirSync(join(symWs, "sub"), { recursive: true });
    symlinkSync(ws, join(symWs, "sub", ".git"));
    await expect(scanNestedProtectedRepos(symWs)).rejects.toMatchObject({
      code: "E_NESTED_SCAN_SYMLINK_PROTECTED",
    });
  });

  it("removes a locked inspection checkout without pruning an unmounted sibling worktree in the same mirror", async () => {
    const root = makeTempDir("p45-2-no-prune-");
    const codingRepo = join(root, "coding-repo");
    const deskHome = join(root, "desk-home");
    const { featureSha } = initCodingRepo(codingRepo);

    const sibling = await createLockedInspectionCheckout({
      deskHome,
      botId: "bot-noprune",
      repoIdSlug: "repo-noprune",
      slug: "wt_keep_sibling",
      sourceRepoDir: codingRepo,
      commitSha: featureSha,
      lockReason: "keep-sibling",
    });
    const target = await createLockedInspectionCheckout({
      deskHome,
      botId: "bot-noprune",
      repoIdSlug: "repo-noprune",
      slug: "wt_remove_target",
      sourceRepoDir: codingRepo,
      commitSha: featureSha,
      lockReason: "remove-target",
    });

    execFileSync(
      "git",
      ["-C", sibling.mirrorRepoPath, "worktree", "unlock", sibling.checkoutPath],
      {
        stdio: "pipe",
      },
    );
    rmSync(sibling.checkoutPath, { recursive: true, force: true });

    const outcome = await removeLockedInspectionCheckout({
      deskHome,
      botId: "bot-noprune",
      mirrorRepoPath: target.mirrorRepoPath,
      checkoutPath: target.checkoutPath,
      expectedBaseCommitSha: featureSha,
      forbiddenCodingRepoRoots: [codingRepo],
    });
    expect(outcome.removed).toBe(true);
    expect(existsSync(target.checkoutPath)).toBe(false);
    expect(existsSync(join(target.mirrorRepoPath, "worktrees", "wt_remove_target"))).toBe(false);
    expect(existsSync(join(sibling.mirrorRepoPath, "worktrees", "wt_keep_sibling"))).toBe(true);
    const worktreeList = execFileSync(
      "git",
      ["-C", target.mirrorRepoPath, "worktree", "list", "--porcelain"],
      { encoding: "utf8" },
    );
    expect(worktreeList).not.toContain("wt_remove_target");
    expect(worktreeList).toContain("wt_keep_sibling");
  });

  it("refuses to delete dirty files when worktree_unlock_remove lacks force and cleans .git-less metadata by exact gitdir match", async () => {
    const root = makeTempDir("p45-2-dirty-half-");
    const codingRepo = join(root, "coding-repo");
    const deskHome = join(root, "desk-home");
    const { featureSha } = initCodingRepo(codingRepo);

    const sibling = await createLockedInspectionCheckout({
      deskHome,
      botId: "bot-dirty-half",
      repoIdSlug: "repo-dirty-half",
      slug: "wt_keep_sibling",
      sourceRepoDir: codingRepo,
      commitSha: featureSha,
      lockReason: "keep-sibling",
    });
    const dirtyCheckout = await createLockedInspectionCheckout({
      deskHome,
      botId: "bot-dirty-half",
      repoIdSlug: "repo-dirty-half",
      slug: "wt_dirty_target",
      sourceRepoDir: codingRepo,
      commitSha: featureSha,
      lockReason: "dirty-target",
    });

    const dirtyFile = join(dirtyCheckout.checkoutPath, "unsaved-work.txt");
    writeFileSync(dirtyFile, "must not be deleted\n");

    await expect(
      runInspectionGitCommand(
        dirtyCheckout.mirrorRepoPath,
        { kind: "worktree_unlock_remove", worktreePath: dirtyCheckout.checkoutPath },
        { deskHome, botId: "bot-dirty-half", forbiddenCodingRepoRoots: [codingRepo] },
      ),
    ).rejects.toMatchObject({ code: "E_GIT_EXEC_FAILED" });
    expect(existsSync(dirtyFile)).toBe(true);
    expect(readFileSync(dirtyFile, "utf8")).toBe("must not be deleted\n");
    expect(existsSync(join(dirtyCheckout.mirrorRepoPath, "worktrees", "wt_dirty_target"))).toBe(
      true,
    );

    rmSync(join(dirtyCheckout.checkoutPath, ".git"), { force: true });
    await expect(
      runInspectionGitCommand(
        dirtyCheckout.mirrorRepoPath,
        { kind: "worktree_unlock_remove", worktreePath: dirtyCheckout.checkoutPath },
        { deskHome, botId: "bot-dirty-half", forbiddenCodingRepoRoots: [codingRepo] },
      ),
    ).rejects.toMatchObject({ code: "E_GIT_EXEC_FAILED" });
    expect(existsSync(dirtyFile)).toBe(true);

    await runInspectionGitCommand(
      dirtyCheckout.mirrorRepoPath,
      { kind: "worktree_unlock_remove", worktreePath: dirtyCheckout.checkoutPath, force: true },
      { deskHome, botId: "bot-dirty-half", forbiddenCodingRepoRoots: [codingRepo] },
    );
    expect(existsSync(dirtyCheckout.checkoutPath)).toBe(false);
    expect(existsSync(join(dirtyCheckout.mirrorRepoPath, "worktrees", "wt_dirty_target"))).toBe(
      false,
    );
    expect(existsSync(join(sibling.mirrorRepoPath, "worktrees", "wt_keep_sibling"))).toBe(true);
  });
});
