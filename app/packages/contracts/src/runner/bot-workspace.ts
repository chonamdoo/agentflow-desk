import { z } from "zod";
import { NestedRepoScanResultSchema } from "../p45-worktrees";

export const BotWorkspaceCommands = [
  z.object({
    name: z.literal("botWorkspace.scanNestedRepos"),
    workspaceRoot: z.string().min(1),
    forbiddenCodingRoots: z.array(z.string().min(1)).optional(),
    maxDepth: z.int().min(1).max(12).optional(),
  }),
] as const;

export const BotWorkspaceCommandResults = {
  "botWorkspace.scanNestedRepos": NestedRepoScanResultSchema,
} as const;
