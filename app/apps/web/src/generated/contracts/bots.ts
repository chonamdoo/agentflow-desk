import type { CapabilityId } from "./capabilities";

export type BotDirectWriteScope = { mode: BotWriteScopeMode, reason: BotWriteScopeReason, blockedBy?: CapabilityId, };

export type BotEffectiveWriteScope = { direct: BotDirectWriteScope, };

export type BotWriteMode = "read_only" | "workspace_write";

export type BotWriteScopeMode = "read_only" | "workspace_write" | "unavailable";

export type BotWriteScopeReason = "as_configured" | "repo_tree" | "workspace_unverified";
