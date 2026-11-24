import type {
  ActionClass,
  ActionDescriptor,
  ActionTarget,
  AutonomyLevel,
  BotGuard,
  PolicySnapshot,
  RegisteredTool,
} from "../../../../../packages/contracts/src/bots";

export const SOUL_HASH = "a".repeat(64);
export const MANIFEST_V1 = "1".repeat(64);
export const MANIFEST_V2 = "2".repeat(64);
export const PAYLOAD_HASH_A = "c".repeat(64);
export const PAYLOAD_HASH_B = "d".repeat(64);
export const COMMIT_40 = "e".repeat(40);
export const TREE_HASH_64 = "f".repeat(64);

export const WORKSPACE_GLOB = ["workspace", "**"].join("/");
export const WORKSPACE_REPORTS_GLOB = ["workspace", "reports", "**"].join("/");
export const DOCS_ORIGIN = ["https:", "", "docs.example.com"].join("/");
export const APP_ORIGIN = ["https:", "", "app.example.com"].join("/");
export const LOOPBACK_OLLAMA = ["http:", "", "127.0.0.1:11434"].join("/");
export const LOOPBACK_LMSTUDIO = ["http:", "", "localhost:1234"].join("/");
export const EVIL_ENDPOINT = ["http:", "", "evil.example.com:8080"].join("/");

export const BASE_REGISTERED_TOOLS: readonly RegisteredTool[] = [
  { tool: "fs.read", class: "read_local", reversible: true },
  {
    tool: "mcp.docs.read",
    class: "read_remote_verified",
    reversible: true,
    connectorId: "conn_docs",
  },
  { tool: "net.fetch", class: "read_remote", reversible: true },
  { tool: "doc.draft", class: "draft_local", reversible: true },
  { tool: "fs.write", class: "write_scoped", reversible: true },
  {
    tool: "mcp.notion.write",
    class: "write_external",
    reversible: true,
    connectorId: "conn_notion",
  },
  { tool: "af.delegate", class: "af_delegate", reversible: true },
  { tool: "browser.fill", class: "credential_fill", reversible: true },
  { tool: "mail.send", class: "send", reversible: false, guardKey: "send:email" },
  { tool: "slack.send", class: "send", reversible: false, guardKey: "send:slack" },
  { tool: "room.contact", class: "bot_contact", reversible: true, guardKey: "bot_contact" },
  { tool: "pay.charge", class: "financial", reversible: false, guardKey: "financial" },
  { tool: "sys.delete", class: "destructive", reversible: false, guardKey: "destructive" },
];

export const TOOL_BY_CLASS: Readonly<Record<ActionClass, string>> = {
  read_local: "fs.read",
  read_remote_verified: "mcp.docs.read",
  read_remote: "net.fetch",
  draft_local: "doc.draft",
  write_scoped: "fs.write",
  write_external: "mcp.notion.write",
  af_delegate: "af.delegate",
  credential_fill: "browser.fill",
  send: "mail.send",
  bot_contact: "room.contact",
  financial: "pay.charge",
  destructive: "sys.delete",
};

export const ALL_ACTION_CLASSES: readonly ActionClass[] = [
  "read_local",
  "read_remote_verified",
  "read_remote",
  "draft_local",
  "write_scoped",
  "write_external",
  "af_delegate",
  "credential_fill",
  "send",
  "bot_contact",
  "financial",
  "destructive",
];

export const ALL_LEVELS: readonly AutonomyLevel[] = [0, 1, 2, 3];

export function makeSnapshot(overrides: Partial<PolicySnapshot> = {}): PolicySnapshot {
  const defaultGuards: BotGuard[] = [
    {
      botId: "bot_primary",
      guard: "send:email",
      mode: "ask_every_time",
      dailyCap: null,
      perActionCapMinor: null,
      tz: "UTC",
    },
    {
      botId: "bot_primary",
      guard: "bot_contact",
      mode: "ask_every_time",
      dailyCap: null,
      perActionCapMinor: null,
      tz: "UTC",
    },
    {
      botId: "bot_primary",
      guard: "financial",
      mode: "ask_every_time",
      dailyCap: null,
      perActionCapMinor: null,
      tz: "UTC",
    },
    {
      botId: "bot_primary",
      guard: "destructive",
      mode: "ask_every_time",
      dailyCap: null,
      perActionCapMinor: null,
      tz: "UTC",
    },
  ];
  return {
    botId: "bot_primary",
    botState: "active",
    autonomyLevel: 0,
    policyEpoch: 1,
    estop: false,
    chainAuthorityCeiling: 3,
    capabilities: [
      {
        botId: "bot_primary",
        capability: "fs.write",
        scopeJson: JSON.stringify({ glob: WORKSPACE_GLOB }),
      },
    ],
    connections: [
      {
        botId: "bot_primary",
        connectorId: "conn_docs",
        toolManifestSha256: MANIFEST_V1,
        verifiedReadOnly: true,
        vaultRef: null,
      },
      {
        botId: "bot_primary",
        connectorId: "conn_notion",
        toolManifestSha256: MANIFEST_V1,
        verifiedReadOnly: false,
        vaultRef: "vault:notion-tok",
      },
    ],
    guards: defaultGuards,
    guardRemainingByKey: { "send:email": 5, bot_contact: 5 },
    knownRecipients: ["alice@example.com"],
    scopedWriteExternalTargets: ["notion:page-1"],
    allowedRepos: ["repo-alpha"],
    credentialGrants: [{ botId: "bot_primary", credentialId: "cred_1", origin: APP_ORIGIN }],
    registeredTools: BASE_REGISTERED_TOOLS.map((t) => ({ ...t })),
    ...overrides,
  };
}

export function makeAction(
  cls: ActionClass,
  overrides: Partial<ActionDescriptor> = {},
): ActionDescriptor {
  const defaultTargets: Record<ActionClass, ActionTarget> = {
    read_local: { kind: "path", value: "workspace/notes.md" },
    read_remote_verified: { kind: "connector", value: "conn_docs:doc-1" },
    read_remote: { kind: "origin", value: DOCS_ORIGIN },
    draft_local: { kind: "path", value: "workspace/draft.md" },
    write_scoped: { kind: "path", value: "workspace/out.md" },
    write_external: { kind: "connector", value: "notion:page-1" },
    af_delegate: { kind: "repo", value: "repo-alpha" },
    credential_fill: { kind: "origin", value: APP_ORIGIN },
    send: { kind: "recipient", value: "alice@example.com" },
    bot_contact: { kind: "bot", value: "bot_helper" },
    financial: { kind: "recipient", value: "vendor@example.com" },
    destructive: { kind: "path", value: "workspace/archive.tar" },
  };
  const needsManifest = cls === "read_remote_verified" || cls === "write_external";
  return {
    actionId: `act_${cls}`,
    botId: "bot_primary",
    runId: "run_1",
    chainId: "chain_1",
    tool: TOOL_BY_CLASS[cls],
    class: cls,
    reversible: cls !== "send" && cls !== "financial" && cls !== "destructive",
    target: defaultTargets[cls],
    payloadSha256: PAYLOAD_HASH_A,
    taint: false,
    policyEpoch: 1,
    ...(needsManifest ? { toolManifestSha256: MANIFEST_V1 } : {}),
    ...(cls === "credential_fill" ? { credentialId: "cred_1" } : {}),
    ...overrides,
  };
}
