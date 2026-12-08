export type BotDirectWriteScope = { "mode": "read_only", reason: BotWriteScopeReason, } | { "mode": "workspace_write" } | { "mode": "unavailable", reason: BotWriteScopeReason, blockedBy: string, };

export type BotEffectiveWriteScope = { direct: BotDirectWriteScope, };

export type BotWriteScopeReason = "as_configured" | "repo_tree" | "workspace_unverified";
