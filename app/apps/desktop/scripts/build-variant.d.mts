export type BuildVariant = "release" | "test";

export interface VariantArgs {
  variant: BuildVariant;
  dir: boolean;
  distOnly: boolean;
  publish: string;
  arch: string[];
  outDir: string | undefined;
}

export interface BundleTreeDiff {
  releaseCount: number;
  testCount: number;
  missingInTest: string[];
  missingInRelease: string[];
  differingFiles: string[];
  unexpectedDiffs: string[];
  ok: boolean;
}

export function parseVariantArgs(argv: string[]): VariantArgs;
export function variantArtifactSuffix(variant: BuildVariant): string;
export function buildVariantEnv(
  variant: BuildVariant,
  baseEnv?: NodeJS.ProcessEnv,
): NodeJS.ProcessEnv;
export function scanBundleForString(dir: string, needle: string): string[];
export function isAllowedVariantDiffFile(relPath: string): boolean;
export function diffBundleTrees(releaseDir: string, testDir: string): BundleTreeDiff;
export function checkBuildLogForMissingPaths(logText: string): string[];
export function runVariantBuild(argv?: string[]): void;
