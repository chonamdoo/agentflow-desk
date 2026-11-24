export interface BotWallViolation {
  file: string;
  line: number;
  rule: string;
  detail: string;
}

export declare const BANNED_WALL_PACKAGES: readonly string[];

export declare function scanPackageJsonForWallViolations(
  jsonText: string,
  relPosix: string,
): BotWallViolation[];

export declare function scanLockfileForWallViolations(
  lockText: string,
  relPosix: string,
): BotWallViolation[];

export declare function scanSourceForWallViolations(
  source: string,
  relPosix: string,
): BotWallViolation[];

export declare function runLintBotWalls(rootDir: string): {
  scannedFiles: number;
  violations: BotWallViolation[];
};
