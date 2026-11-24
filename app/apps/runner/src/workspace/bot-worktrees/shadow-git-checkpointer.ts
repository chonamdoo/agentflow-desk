import { createHash, randomUUID } from "node:crypto";
import { existsSync, lstatSync, mkdirSync, readdirSync, realpathSync, rmSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import {
  GitCommitShaSchema,
  SafeIdentifierSchema,
  SHADOW_CHECKPOINT_LARGE_FILE_BYTES,
  type ShadowCheckpointReceipt,
  type SkippedLargeFile,
} from "../../../../../packages/contracts/src/p45-worktrees";
import { execHardenedGit, InspectionGitError } from "./inspection-git";

const PROTECTED_METADATA_NAMES = new Set([".git", ".agent-flow", "agent-flow"]);

export interface ShadowGitCheckpointerOptions {
  deskHome: string;
  botId: string;
  runId: string;
  scratchDir: string;
  maxFileBytes?: number;
  clock?: () => number;
}

export interface ShadowRestoreResult {
  restoredCommitSha: string;
  completeUndoGuaranteed: boolean;
  skippedLargeFiles: SkippedLargeFile[];
}

export class ShadowGitCheckpointer {
  private readonly botId: string;
  private readonly runId: string;
  private readonly scratchDir: string;
  private readonly shadowGitDir: string;
  private readonly maxFileBytes: number;
  private readonly clock: () => number;
  private readonly receipts = new Map<string, ShadowCheckpointReceipt>();

  constructor(options: ShadowGitCheckpointerOptions) {
    this.botId = SafeIdentifierSchema.parse(options.botId);
    this.runId = SafeIdentifierSchema.parse(options.runId);
    const realHome = existsSync(options.deskHome)
      ? realpathSync.native(options.deskHome)
      : resolve(options.deskHome);
    this.scratchDir = existsSync(options.scratchDir)
      ? realpathSync.native(options.scratchDir)
      : resolve(options.scratchDir);
    this.shadowGitDir = join(realHome, "bots", this.botId, "runs", this.runId, "shadow.git");
    this.maxFileBytes = options.maxFileBytes ?? SHADOW_CHECKPOINT_LARGE_FILE_BYTES;
    if (!Number.isInteger(this.maxFileBytes) || this.maxFileBytes < 1) {
      throw new InspectionGitError("E_INVALID_COMMAND", "maxFileBytes must be a positive integer");
    }
    this.clock = options.clock ?? (() => Date.now());
  }

  getShadowGitDir(): string {
    return this.shadowGitDir;
  }

  private assertScratchHasNoCodingMetadata(): void {
    let cursor = existsSync(this.scratchDir)
      ? realpathSync.native(this.scratchDir)
      : resolve(this.scratchDir);
    while (true) {
      for (const marker of PROTECTED_METADATA_NAMES) {
        if (existsSync(join(cursor, marker))) {
          throw new InspectionGitError(
            "E_CODING_COMMON_MUTATION_FORBIDDEN",
            `ShadowGitCheckpointer refuses scratch directory inside repository containing "${marker}" at "${cursor}"`,
          );
        }
      }
      const parent = dirname(cursor);
      if (parent === cursor) {
        break;
      }
      cursor = parent;
    }
  }

  private async ensureShadowRepo(): Promise<void> {
    this.assertScratchHasNoCodingMetadata();
    if (!existsSync(this.scratchDir)) {
      mkdirSync(this.scratchDir, { recursive: true });
    }
    this.assertScratchHasNoCodingMetadata();
    if (!existsSync(join(this.shadowGitDir, "HEAD"))) {
      mkdirSync(this.shadowGitDir, { recursive: true });
      await execHardenedGit(["init", "--bare", this.shadowGitDir]);
    }
  }

  private scanScratchFiles(): { stageable: string[]; skippedLargeFiles: SkippedLargeFile[] } {
    const stageable: string[] = [];
    const skippedLargeFiles: SkippedLargeFile[] = [];

    const walk = (currentDir: string): void => {
      const entries = readdirSync(currentDir, { withFileTypes: true });
      entries.sort((a, b) => a.name.localeCompare(b.name));
      for (const entry of entries) {
        if (PROTECTED_METADATA_NAMES.has(entry.name.toLowerCase())) {
          continue;
        }
        const full = join(currentDir, entry.name);
        const st = lstatSync(full);
        if (st.isSymbolicLink()) {
          continue;
        }
        if (st.isDirectory()) {
          walk(full);
          continue;
        }
        if (!st.isFile()) {
          continue;
        }
        const rel = relative(this.scratchDir, full).replace(/\\/g, "/");
        if (st.size > this.maxFileBytes) {
          skippedLargeFiles.push({ relativePath: rel, sizeBytes: st.size });
        } else {
          stageable.push(rel);
        }
      }
    };

    walk(this.scratchDir);
    return { stageable, skippedLargeFiles };
  }

  async createCheckpoint(label = "checkpoint"): Promise<ShadowCheckpointReceipt> {
    await this.ensureShadowRepo();
    const { stageable, skippedLargeFiles } = this.scanScratchFiles();

    const gitPrefix = [`--git-dir=${this.shadowGitDir}`, `--work-tree=${this.scratchDir}`];
    await execHardenedGit([...gitPrefix, "read-tree", "--empty"]);
    if (stageable.length > 0) {
      await execHardenedGit([...gitPrefix, "add", "--force", "--", ...stageable]);
    }

    const treeRes = await execHardenedGit([...gitPrefix, "write-tree"]);
    const treeOid = treeRes.stdout.trim();
    const parentRes = await execHardenedGit([...gitPrefix, "rev-parse", "--verify", "HEAD"], {
      allowNonZeroExit: true,
    });
    const commitArgs = [
      ...gitPrefix,
      "-c",
      "user.name=AgentFlow Shadow",
      "-c",
      "user.email=shadow@agentflow.local",
      "commit-tree",
      treeOid,
    ];
    if (parentRes.exitCode === 0 && /^[0-9a-f]{40}$/.test(parentRes.stdout.trim())) {
      commitArgs.push("-p", parentRes.stdout.trim());
    }
    commitArgs.push("-m", label);
    const commitRes = await execHardenedGit(commitArgs);
    const commitSha = GitCommitShaSchema.parse(commitRes.stdout.trim());
    await execHardenedGit([...gitPrefix, "update-ref", "HEAD", commitSha]);

    const treeSha256 = createHash("sha256")
      .update(JSON.stringify([treeOid, stageable, skippedLargeFiles]))
      .digest("hex");

    const receipt: ShadowCheckpointReceipt = {
      checkpointId: `chk_${randomUUID().slice(0, 12)}`,
      botId: this.botId,
      runId: this.runId,
      commitSha,
      createdAt: this.clock(),
      fileCount: stageable.length,
      skippedLargeFiles,
      completeUndoGuaranteed: skippedLargeFiles.length === 0,
      treeSha256,
    };
    this.receipts.set(commitSha, receipt);
    return receipt;
  }

  listCheckpoints(): ShadowCheckpointReceipt[] {
    return Array.from(this.receipts.values());
  }

  async restoreCheckpoint(commitSha: string): Promise<ShadowRestoreResult> {
    const safeCommit = GitCommitShaSchema.parse(commitSha);
    await this.ensureShadowRepo();
    const gitPrefix = [`--git-dir=${this.shadowGitDir}`, `--work-tree=${this.scratchDir}`];

    const trackedRes = await execHardenedGit([
      ...gitPrefix,
      "ls-tree",
      "-r",
      "--name-only",
      safeCommit,
    ]);
    const trackedInTarget = new Set(
      trackedRes.stdout
        .split(/\r?\n/)
        .map((line) => line.trim())
        .filter((line) => line.length > 0),
    );
    const preRestoreScan = this.scanScratchFiles();
    const largePathSet = new Set(preRestoreScan.skippedLargeFiles.map((f) => f.relativePath));

    await execHardenedGit([...gitPrefix, "read-tree", "--reset", "-u", safeCommit]);
    await execHardenedGit([...gitPrefix, "update-ref", "HEAD", safeCommit]);

    for (const relPath of preRestoreScan.stageable) {
      if (!trackedInTarget.has(relPath) && !largePathSet.has(relPath)) {
        rmSync(join(this.scratchDir, relPath), { force: true });
      }
    }

    const priorReceipt = this.receipts.get(safeCommit);
    const combinedLarge = new Map<string, SkippedLargeFile>();
    for (const item of priorReceipt?.skippedLargeFiles ?? []) {
      combinedLarge.set(item.relativePath, item);
    }
    for (const item of preRestoreScan.skippedLargeFiles) {
      combinedLarge.set(item.relativePath, item);
    }
    const skippedLargeFiles = Array.from(combinedLarge.values()).sort((a, b) =>
      a.relativePath.localeCompare(b.relativePath),
    );

    return {
      restoredCommitSha: safeCommit,
      completeUndoGuaranteed:
        Boolean(priorReceipt?.completeUndoGuaranteed) && skippedLargeFiles.length === 0,
      skippedLargeFiles,
    };
  }
}
