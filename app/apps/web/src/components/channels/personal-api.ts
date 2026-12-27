import {
  type Capabilities,
  PersonalAliasSchema,
  PersonalAnswerSchema,
  PersonalBotListSchema,
  type PersonalConnection,
  PersonalConsentSchema,
  PersonalConversationSchema,
  PersonalCountsSchema,
  PersonalLoginSchema,
  type PersonalManagement,
  PersonalManagementSchema,
  PersonalPreviewSchema,
  PersonalRevokedSchema,
  type PersonalTarget,
  PersonalWorkflowsSchema,
} from "@codeden/contracts";
import { z } from "zod";
import { serverOrigin } from "@/lib/api";
import { isCapabilityAvailable } from "@/lib/capabilities";

export type Service = PersonalManagement["services"][number];
export type Scope = {
  botId: string;
  conversationId: string;
  workflows: ReturnType<typeof PersonalWorkflowsSchema.parse>["workflows"];
};
const root = "/personal-connections/";
const path = (account: PersonalConnection, action: string) =>
  `/connectors/${encodeURIComponent(account.connectorId)}/oauth/${action}`;
const bot = (id: string) => `/bots/${encodeURIComponent(id)}`;

const CONNECTOR_READ_CAPABILITY = "personal_assist.connector_read";
export const CONNECTOR_READ_UNAVAILABLE = "connector_read_unavailable";

export const canRead = (capabilities: Capabilities | undefined) =>
  isCapabilityAvailable(capabilities, CONNECTOR_READ_CAPABILITY);

export class PersonalFailure extends Error {}
async function call<T>(
  signal: AbortSignal,
  route: string,
  schema: z.ZodType<T>,
  method = "GET",
  body?: unknown,
) {
  const response = await fetch(`${serverOrigin}/api${route}`, {
    signal,
    method,
    credentials: "include",
    cache: "no-store",
    redirect: "error",
    ...(body !== undefined
      ? { headers: { "content-type": "application/json" }, body: JSON.stringify(body) }
      : {}),
  });
  const data = await response.json().catch(() => null);
  signal.throwIfAborted();
  if (!response.ok) {
    if (
      data?.error?.code === "capability_unavailable" &&
      data?.error?.capability === CONNECTOR_READ_CAPABILITY
    ) {
      throw new PersonalFailure(CONNECTOR_READ_UNAVAILABLE);
    }
    throw new PersonalFailure(data?.error?.reason ?? data?.error?.code ?? "unavailable");
  }
  return schema.parse(data);
}
export const linkImapAccount = (signal: AbortSignal, connectorId: string) =>
  call(signal, `${root}imap-link`, z.unknown(), "POST", { connectorId });
export const loadAccounts = (signal: AbortSignal) =>
  call(signal, `${root}management`, PersonalManagementSchema);
export const loadBots = async (signal: AbortSignal) =>
  (await call(signal, "/bots", PersonalBotListSchema)).bots.filter((b) => b.state === "active");
export const loadConversationId = async (signal: AbortSignal, botId: string) =>
  (await call(signal, `${bot(botId)}/messages?limit=1`, PersonalConversationSchema)).conversationId;
export async function loadScope(
  signal: AbortSignal,
  account: PersonalConnection,
  botId: string,
): Promise<Scope> {
  const conversationId = await loadConversationId(signal, botId);
  const workflows =
    account.kind === "gmail"
      ? (await call(signal, `${bot(botId)}/workflows`, PersonalWorkflowsSchema)).workflows.filter(
          (w) => {
            const read = w.definition.steps[0];
            return (
              w.enabled &&
              read?.kind === "connector_read" &&
              read.operation === "mail.list" &&
              read.connectorId === account.connectionId
            );
          },
        )
      : [];
  return { botId, conversationId, workflows };
}
export const rename = (signal: AbortSignal, a: PersonalConnection, alias: string) =>
  call(
    signal,
    `${root}alias`,
    z.object({ ok: z.literal(true) }),
    "PUT",
    PersonalAliasSchema.parse({ connectionId: a.connectionId, version: a.version, alias }),
  );
export const unlink = (signal: AbortSignal, id: string) =>
  call(
    signal,
    `${root}revoke/${encodeURIComponent(id)}`,
    z.object({ revoked: z.literal(true) }),
    "DELETE",
  );
export const refresh = (signal: AbortSignal, a: PersonalConnection) =>
  call(signal, path(a, "refresh"), z.object({ connectionId: z.literal(a.connectionId) }), "POST", {
    connectionId: a.connectionId,
  });
export const preview = (signal: AbortSignal, a: PersonalConnection) =>
  call(signal, path(a, "revoke-preview"), PersonalPreviewSchema, "POST", {
    connectionId: a.connectionId,
  });
export const revoke = (signal: AbortSignal, a: PersonalConnection, previewId: string) =>
  call(signal, path(a, "revoke"), PersonalRevokedSchema, "POST", {
    connectionId: a.connectionId,
    previewId,
    confirm: true,
  });

export async function login(
  signal: AbortSignal,
  service: Service,
  clientId: string,
  remember: boolean,
  open: (url: string) => void,
) {
  const provider = `/connectors/${encodeURIComponent(`personal-${service.kind}`)}/oauth/`;
  const start = await call(signal, `${provider}start`, PersonalLoginSchema, "POST", {
    kind: service.kind,
    personal: true,
    rememberSecrets: remember,
    clientId: clientId.trim() || undefined,
  });
  const url = new URL(start.authorizeUrl);
  if (
    url.origin !== "https://accounts.google.com" ||
    url.username ||
    url.password ||
    url.searchParams.get("state") !== start.state ||
    url.searchParams.get("scope") !== service.scopes.join(" ")
  )
    throw new PersonalFailure("invalid_login");
  open(start.authorizeUrl);
  const cancelServerLogin = () => {
    void fetch(`${serverOrigin}/api${provider}cancel`, {
      method: "POST",
      credentials: "include",
      cache: "no-store",
      keepalive: true,
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ personal: true, state: start.state, session: start.session }),
    }).catch(() => undefined);
  };
  let completed = false;
  signal.addEventListener(
    "abort",
    () => {
      if (!completed) cancelServerLogin();
    },
    { once: true },
  );
  try {
    while (!signal.aborted && Date.now() < start.expiresAt) {
      await new Promise((resolve) => setTimeout(resolve, 1200));
      signal.throwIfAborted();
      const next = await call(signal, `${provider}complete`, PersonalConsentSchema, "POST", {
        personal: true,
        state: start.state,
        session: start.session,
      });
      if ("connectionId" in next) {
        completed = true;
        return next.connectionId;
      }
    }
    throw new PersonalFailure("reauth_required");
  } finally {
    if (!completed && signal.aborted) cancelServerLogin();
  }
}
export function setGrant(
  signal: AbortSignal,
  a: PersonalConnection,
  g: PersonalConnection["grants"][number],
  allow: boolean,
) {
  const direct = g.contextKind === "direct";
  return call(
    signal,
    `${root + (direct ? "chat" : "workflow")}-permission`,
    z.object({ allowed: z.literal(allow) }),
    "PUT",
    {
      connectorId: a.connectionId,
      operation: g.operation,
      botId: g.botId,
      allow,
      ...(direct ? { conversationId: g.contextId } : { workflowId: g.contextId }),
    },
  );
}
export function current(
  page: PersonalManagement,
  a: PersonalConnection,
  expected?: Pick<
    PersonalConnection["grants"][number],
    "botId" | "contextKind" | "contextId" | "operation"
  >,
) {
  const latest = page.connections.find((row) => row.connectionId === a.connectionId);
  if (
    !latest ||
    latest.status === "cleanup_pending" ||
    latest.version !== a.version ||
    latest.status !== a.status ||
    latest.providerStatus === "reauth_required" ||
    JSON.stringify(latest.grants) !== JSON.stringify(a.grants)
  ) {
    return false;
  }
  if (!expected) return true;
  return latest.grants.some(
    (row) =>
      row.valid &&
      row.botId === expected.botId &&
      row.contextKind === expected.contextKind &&
      row.contextId === expected.contextId &&
      row.operation === expected.operation,
  );
}
export async function ask(
  signal: AbortSignal,
  a: PersonalConnection,
  scope: Scope,
  query: Record<string, unknown>,
  target?: PersonalTarget,
) {
  const requestId = crypto.randomUUID();
  const operation =
    a.kind === "google_calendar" ? "calendar.availability" : target ? "mail.read" : "mail.list";
  const args = target ? { search: query, target } : query;
  const answer = await call(signal, `${bot(scope.botId)}/messages`, PersonalAnswerSchema, "POST", {
    conversationId: scope.conversationId,
    content: operation,
    personalRead: { connectorId: a.connectionId, operation, requestId, args },
  });
  if (answer.requestId !== requestId || answer.conversationId !== scope.conversationId)
    throw new PersonalFailure("permission_changed");
  return answer;
}
export const runWorkflow = (signal: AbortSignal, botId: string, workflowId: string) =>
  call(
    signal,
    `${bot(botId)}/workflows/${encodeURIComponent(workflowId)}/run`,
    PersonalCountsSchema,
    "POST",
    { workflowRunId: crypto.randomUUID() },
  );
