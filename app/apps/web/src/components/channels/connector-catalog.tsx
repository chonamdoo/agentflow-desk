import type { McpServerEntry, McpServerSpec } from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  CheckCircle2,
  Copy,
  Mail,
  Plug,
  PlugZap,
  Plus,
  ShieldAlert,
  ShieldCheck,
  Webhook,
} from "lucide-react";
import { useEffect, useState } from "react";
import { McpMarketplaceView } from "@/components/mcp-marketplace/McpMarketplaceView";
import { Button } from "@/components/ui/button";
import { Badge, Chip } from "@/components/ui/design-system";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import { serverOrigin, useClient } from "@/lib/api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { useProviderChoices } from "@/lib/provider-choices";
import { useOptionalSnapshotData } from "@/lib/queries";
import { type CatalogCopy, getCatalogCopy } from "./catalog-i18n";
import {
  type ChannelIngressSummaryResponse,
  fetchChannelIngressSummary,
  type NormalizedInboundEmailTriggerView,
  previewInboundEmailTrigger,
} from "./channels-api";

interface McpSlotPreset {
  readonly id: string;
  readonly transport: "http" | "sse" | "stdio";
  readonly defaultName: string;
  readonly defaultUrl: string;
  readonly defaultCommand: string;
  readonly defaultArgs: string;
  readonly title: (copy: CatalogCopy) => string;
  readonly description: (copy: CatalogCopy) => string;
}

const MCP_SLOT_PRESETS: readonly McpSlotPreset[] = [
  {
    id: "remote-https",
    transport: "http",
    defaultName: "owner-https-mcp",
    defaultUrl: "https://mcp.example.com/mcp",
    defaultCommand: "",
    defaultArgs: "",
    title: (c) => c.presetHttpsTitle,
    description: (c) => c.presetHttpsDesc,
  },
  {
    id: "remote-sse",
    transport: "sse",
    defaultName: "owner-sse-mcp",
    defaultUrl: "https://mcp.example.com/sse",
    defaultCommand: "",
    defaultArgs: "",
    title: (c) => c.presetSseTitle,
    description: (c) => c.presetSseDesc,
  },
  {
    id: "local-stdio",
    transport: "stdio",
    defaultName: "owner-stdio-mcp",
    defaultUrl: "",
    defaultCommand: "node",
    defaultArgs: "./mcp-server.js",
    title: (c) => c.presetStdioTitle,
    description: (c) => c.presetStdioDesc,
  },
  {
    id: "readonly-docs",
    transport: "http",
    defaultName: "owner-docs-mcp",
    defaultUrl: "https://docs-mcp.example.com/mcp",
    defaultCommand: "",
    defaultArgs: "",
    title: (c) => c.presetDocsTitle,
    description: (c) => c.presetDocsDesc,
  },
];

const MCP_NAME_RE = /^[A-Za-z0-9_.-]{1,100}$/;

function summarizeMcpSpec(spec: McpServerSpec): string {
  if (spec.type === "stdio") {
    const args = spec.args && spec.args.length > 0 ? ` ${spec.args.join(" ")}` : "";
    return `${spec.command}${args}`;
  }
  return spec.url;
}

function formatByteSize(bytes: number): string {
  if (bytes >= 1024) {
    return `${Math.round(bytes / 1024)} KiB`;
  }
  return `${bytes} B`;
}

function focusEmailFrom(input: HTMLInputElement | null) {
  input?.focus();
}

export function ConnectorCatalog({
  previewEmail = false,
  onManageChannels,
}: {
  previewEmail?: boolean;
  onManageChannels?: () => void;
}) {
  const { lang } = useI18n();
  const copy = getCatalogCopy(lang);
  const client = useClient();
  const queryClient = useQueryClient();

  const [ingress, setIngress] = useState<ChannelIngressSummaryResponse | null>(null);
  const [ingressError, setIngressError] = useState<string | null>(null);
  const [copiedWebhook, setCopiedWebhook] = useState(false);

  const [emailSimOpen, setEmailSimOpen] = useState(previewEmail);
  const [emailFrom, setEmailFrom] = useState("alerts@example.com");
  const [emailTo, setEmailTo] = useState("inbox@agentflow.local");
  const [emailSubject, setEmailSubject] = useState("Daily status digest");
  const [emailBody, setEmailBody] = useState("Build summary attached for review.");
  const [emailBusy, setEmailBusy] = useState(false);
  const [emailPreview, setEmailPreview] = useState<NormalizedInboundEmailTriggerView | null>(null);
  const [emailError, setEmailError] = useState<string | null>(null);

  const [selectedPreset, setSelectedPreset] = useState<McpSlotPreset | null>(null);
  const [mcpName, setMcpName] = useState("");
  const [mcpProvider, setMcpProvider] = useState<string | null>(null);
  const mcpProviderChoices = useProviderChoices({});
  const snapshotProviders = useOptionalSnapshotData((s) => s.providers, undefined) ?? [];
  const sseProviderIds = snapshotProviders
    .filter((provider) => provider.capabilities?.mcpSse === true)
    .map((provider) => provider.id);
  const sseUnsupported = selectedPreset?.transport === "sse" && sseProviderIds.length === 0;
  const effectiveSseProvider =
    mcpProvider && sseProviderIds.includes(mcpProvider) ? mcpProvider : (sseProviderIds[0] ?? "");
  const mcpProviderId = mcpProvider ?? mcpProviderChoices.first;
  const [mcpUrl, setMcpUrl] = useState("");
  const [mcpCommand, setMcpCommand] = useState("");
  const [mcpArgs, setMcpArgs] = useState("");
  const [mcpFormError, setMcpFormError] = useState<string | null>(null);
  const [mcpSavedNotice, setMcpSavedNotice] = useState<string | null>(null);
  const [testingKey, setTestingKey] = useState<string | null>(null);
  const [testOutcomeByKey, setTestOutcomeByKey] = useState<
    Record<string, { readonly ok: boolean; readonly detail: string }>
  >({});

  useEffect(() => {
    const controller = new AbortController();
    setIngressError(null);
    void fetchChannelIngressSummary(controller.signal)
      .then((data) => {
        if (!controller.signal.aborted) {
          setIngress(data);
        }
      })
      .catch((error: unknown) => {
        if (!controller.signal.aborted) {
          setIngressError(error instanceof Error ? error.message : copy.ingressLoadError);
        }
      });
    return () => controller.abort();
  }, [copy.ingressLoadError]);

  const mcpQuery = useQuery({
    queryKey: ["channels-catalog-mcp"],
    queryFn: () => client.agentConfig.listMcp(null),
  });

  const upsertMutation = useMutation({
    mutationFn: (input: { name: string; provider: string; spec: McpServerSpec }) =>
      client.agentConfig.upsertMcp({
        provider: input.provider,
        scope: "user",
        name: input.name,
        spec: input.spec,
      }),
    onSuccess: () => {
      setMcpSavedNotice(copy.mcpFormSavedMessage);
      setMcpFormError(null);
      setSelectedPreset(null);
      void mcpQuery.refetch();
      void queryClient.invalidateQueries({ queryKey: ["agent-config-mcp"] });
    },
    onError: (err: Error) => {
      setMcpFormError(err.message);
    },
  });

  const webhook = ingress?.webhookIngress;
  const email = ingress?.inboundEmail;
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const webhookBotWakeAvailable = isCapabilityAvailable(capabilities, "channels.webhook_bot_wake");
  const webhookEndpointUrl = `${serverOrigin}${webhook?.endpointBasePath ?? "/api/webhooks"}/:provider`;

  const handleCopyWebhook = async () => {
    try {
      await navigator.clipboard?.writeText(webhookEndpointUrl);
      setCopiedWebhook(true);
    } catch {
      setCopiedWebhook(false);
    }
  };

  const handlePreviewEmail = async () => {
    setEmailBusy(true);
    setEmailError(null);
    setEmailPreview(null);
    try {
      const res = await previewInboundEmailTrigger({
        messageId: `email_${Date.now()}`,
        from: emailFrom.trim(),
        to: emailTo.trim(),
        subject: emailSubject,
        bodyText: emailBody,
      });
      setEmailPreview(res.trigger);
    } catch (err) {
      setEmailError(err instanceof Error ? err.message : copy.ingressLoadError);
    } finally {
      setEmailBusy(false);
    }
  };

  const openPresetForm = (preset: McpSlotPreset) => {
    setSelectedPreset(preset);
    if (preset.transport === "sse") {
      setMcpProvider(null);
    }
    setMcpName(preset.defaultName);
    setMcpUrl(preset.defaultUrl);
    setMcpCommand(preset.defaultCommand);
    setMcpArgs(preset.defaultArgs);
    setMcpFormError(null);
    setMcpSavedNotice(null);
  };

  const handleSavePreset = () => {
    if (!selectedPreset) return;
    const trimmedName = mcpName.trim();
    if (!MCP_NAME_RE.test(trimmedName)) {
      setMcpFormError(copy.mcpFormInvalidName);
      return;
    }
    if (selectedPreset.transport === "stdio") {
      const trimmedCmd = mcpCommand.trim();
      if (!trimmedCmd) {
        setMcpFormError(copy.mcpFormInvalidCommand);
        return;
      }
      const args = mcpArgs
        .trim()
        .split(/\s+/)
        .filter((part) => part.length > 0);
      upsertMutation.mutate({
        name: trimmedName,
        provider: mcpProviderId,
        spec: {
          type: "stdio",
          command: trimmedCmd,
          ...(args.length > 0 ? { args } : {}),
        },
      });
      return;
    }
    const trimmedUrl = mcpUrl.trim();
    let parsedUrl: URL;
    try {
      parsedUrl = new URL(trimmedUrl);
    } catch {
      setMcpFormError(copy.mcpFormInvalidUrl);
      return;
    }
    if (parsedUrl.protocol !== "https:") {
      setMcpFormError(copy.mcpFormInvalidUrl);
      return;
    }
    const effectiveProvider =
      selectedPreset.transport === "sse" ? effectiveSseProvider : mcpProviderId;
    if (!effectiveProvider) {
      if (selectedPreset.transport === "sse") {
        setMcpFormError(copy.mcpFormNoSseProvider);
      }
      return;
    }
    upsertMutation.mutate({
      name: trimmedName,
      provider: effectiveProvider,
      spec: {
        type: selectedPreset.transport,
        url: trimmedUrl,
      },
    });
  };

  const handleTestMcp = async (entry: McpServerEntry) => {
    if (entry.provider === "codeden") return;
    const key = `${entry.provider}:${entry.scope}:${entry.name}`;
    setTestingKey(key);
    try {
      const res = await client.agentConfig.testMcp({
        provider: entry.provider,
        scope: entry.scope,
        name: entry.name,
        ...(entry.projectId ? { projectId: entry.projectId } : {}),
      });
      setTestOutcomeByKey((prev) => ({
        ...prev,
        [key]: {
          ok: res.ok,
          detail: res.ok ? copy.mcpTestOk : (res.error ?? copy.mcpTestFail),
        },
      }));
    } catch (err) {
      setTestOutcomeByKey((prev) => ({
        ...prev,
        [key]: {
          ok: false,
          detail: err instanceof Error ? err.message : copy.mcpTestFail,
        },
      }));
    } finally {
      setTestingKey(null);
    }
  };

  const configuredServers = mcpQuery.data?.servers ?? [];

  return (
    <section className="flex flex-col gap-4" data-testid="channels-catalog-section">
      {ingressError ? (
        <div
          className="rounded-lg border border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] px-3.5 py-2.5 text-xs text-[var(--failed)]"
          data-testid="catalog-ingress-error"
        >
          {ingressError}
        </div>
      ) : null}

      <div
        className={
          webhookBotWakeAvailable
            ? "grid grid-cols-1 gap-3.5 lg:grid-cols-2"
            : "grid grid-cols-1 gap-3.5"
        }
      >
        {webhookBotWakeAvailable ? (
          <div className="card flex flex-col gap-3 p-4" data-testid="catalog-webhook-ingress-card">
            <div className="flex items-start justify-between gap-2">
              <div className="flex flex-col gap-1">
                <div className="flex items-center gap-2">
                  <Webhook className="size-4 text-fg3" />
                  <h2 className="t-ui font-semibold text-fg">{copy.webhookTitle}</h2>
                  <Badge
                    data-testid="catalog-webhook-status"
                    tone={webhook?.configured ? "done" : "idle"}
                    icon={webhook?.configured ? "check" : "idle"}
                  >
                    {webhook?.configured ? copy.webhookConfigured : copy.webhookUnconfigured}
                  </Badge>
                </div>
                <p className="text-xs text-fg3">{copy.webhookSubtitle}</p>
              </div>
            </div>

            <div className="well flex flex-col gap-2 p-3 text-xs">
              <div className="flex items-center justify-between gap-2">
                <span className="text-fg3">{copy.webhookEndpointLabel}</span>
                <div className="flex items-center gap-1.5">
                  <code
                    className="font-mono text-2xs text-fg2"
                    data-testid="catalog-webhook-endpoint"
                  >
                    {webhookEndpointUrl}
                  </code>
                  <Button
                    type="button"
                    size="xs"
                    variant="ghost"
                    onClick={() => void handleCopyWebhook()}
                    aria-label={copy.copyLabel}
                  >
                    {copiedWebhook ? (
                      <CheckCircle2 className="size-3 text-[var(--done)]" />
                    ) : (
                      <Copy className="size-3" />
                    )}
                  </Button>
                </div>
              </div>
              <div className="flex items-center justify-between gap-2 border-t border-line pt-2">
                <span className="text-fg3">{copy.webhookSignatureLabel}</span>
                <span className="font-mono text-2xs text-fg2">
                  {webhook?.signatureHeader ?? "x-webhook-signature"} ·{" "}
                  {webhook?.signatureAlgorithm ?? "HMAC-SHA256"}
                </span>
              </div>
              <div className="flex items-center justify-between gap-2 border-t border-line pt-2">
                <span className="text-fg3">{copy.webhookLimitsLabel}</span>
                <span className="font-mono text-2xs text-fg2">
                  {formatByteSize(webhook?.maxBodyBytes ?? 262_144)} ·{" "}
                  {`${webhook?.maxReplaySkewSeconds ?? 300}s`}
                </span>
              </div>
            </div>

            <div className="flex flex-col gap-2 text-xs">
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="text-2xs text-fg4">{copy.webhookProvidersLabel}:</span>
                {(webhook?.supportedProviders ?? []).map((provider) => {
                  const isActive = webhook?.configuredProviders.includes(provider) ?? false;
                  return (
                    <Chip key={provider} className={isActive ? "border-[var(--done)] text-fg" : ""}>
                      {provider}
                    </Chip>
                  );
                })}
              </div>
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="text-2xs text-fg4">{copy.webhookAllowedActionsLabel}:</span>
                {(webhook?.allowedActions ?? ["inbox_proposal", "board_read", "record_signal"]).map(
                  (action) => (
                    <code
                      key={action}
                      className="rounded bg-s2 px-1.5 py-0.5 font-mono text-3xs text-fg2"
                    >
                      {action}
                    </code>
                  ),
                )}
              </div>
            </div>
          </div>
        ) : null}

        <div className="card flex flex-col gap-3 p-4" data-testid="catalog-inbound-email-card">
          <div className="flex items-start justify-between gap-2">
            <div className="flex flex-col gap-1">
              <div className="flex items-center gap-2">
                <Mail className="size-4 text-fg3" />
                <h2 className="t-ui font-semibold text-fg">{copy.emailTitle}</h2>
                <Badge tone="idle" data-testid="catalog-email-readonly-badge">
                  {copy.emailReadOnlyBadge}
                </Badge>
              </div>
              <p className="text-xs text-fg3">{copy.emailSubtitle}</p>
            </div>
          </div>

          <div className="well grid grid-cols-1 gap-2 p-3 text-xs">
            <div className="flex items-center justify-between gap-2">
              <span className="text-fg3">{copy.emailTaintLabel}</span>
              <code className="font-mono text-2xs text-fg2" data-testid="catalog-email-taint">
                {`taint=${email?.taint ?? 1}`}
              </code>
            </div>
            <div className="flex items-center justify-between gap-2 border-t border-line pt-2">
              <span className="text-fg3">{copy.emailAuthorityLabel}</span>
              <code className="font-mono text-2xs text-fg2" data-testid="catalog-email-ceiling">
                {`authorityCeiling=${email?.authorityCeiling ?? 1} (${email?.maxAutonomyMode ?? "read_and_draft"})`}
              </code>
            </div>
            <div className="flex items-center justify-between gap-2 border-t border-line pt-2">
              <span className="text-fg3">{copy.emailApprovalPolicyLabel}</span>
              <span className="inline-flex items-center gap-1 text-[var(--refusal)]">
                <ShieldAlert className="size-3.5" />
                {copy.emailApprovalForbidden}
              </span>
            </div>
            <div className="flex items-center justify-between gap-2 border-t border-line pt-2">
              <span className="text-fg3">{copy.emailOutboundPolicyLabel}</span>
              <span className="inline-flex items-center gap-1 text-fg2">
                <ShieldCheck className="size-3.5 text-[var(--done)]" />
                {copy.emailOutboundDisabled}
              </span>
            </div>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="text-2xs text-fg4">{copy.emailRejectedCommandsLabel}:</span>
              {(email?.rejectedCommandClasses ?? ["approve", "ticket", "resume", "signoff"]).map(
                (cmd) => (
                  <code
                    key={cmd}
                    className="rounded bg-s2 px-1.5 py-0.5 font-mono text-3xs text-fg2"
                  >
                    {cmd}
                  </code>
                ),
              )}
            </div>
            <Button
              type="button"
              size="xs"
              variant="outline"
              data-testid="catalog-email-sim-toggle"
              onClick={() => setEmailSimOpen((prev) => !prev)}
            >
              {emailSimOpen ? copy.emailTestToggleClose : copy.emailTestToggleOpen}
            </Button>
          </div>

          {emailSimOpen ? (
            <div className="well flex flex-col gap-2.5 p-3" data-testid="catalog-email-sim-panel">
              <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                <div className="flex flex-col gap-1">
                  <Label htmlFor="catalog-email-from" className="text-xs">
                    {copy.emailFromLabel}
                  </Label>
                  <Input
                    ref={previewEmail ? focusEmailFrom : undefined}
                    id="catalog-email-from"
                    data-testid="catalog-email-from-input"
                    value={emailFrom}
                    onChange={(e) => setEmailFrom(e.target.value)}
                  />
                </div>
                <div className="flex flex-col gap-1">
                  <Label htmlFor="catalog-email-to" className="text-xs">
                    {copy.emailToLabel}
                  </Label>
                  <Input
                    id="catalog-email-to"
                    data-testid="catalog-email-to-input"
                    value={emailTo}
                    onChange={(e) => setEmailTo(e.target.value)}
                  />
                </div>
              </div>
              <div className="flex flex-col gap-1">
                <Label htmlFor="catalog-email-subject" className="text-xs">
                  {copy.emailSubjectLabel}
                </Label>
                <Input
                  id="catalog-email-subject"
                  data-testid="catalog-email-subject-input"
                  value={emailSubject}
                  onChange={(e) => setEmailSubject(e.target.value)}
                />
              </div>
              <div className="flex flex-col gap-1">
                <Label htmlFor="catalog-email-body" className="text-xs">
                  {copy.emailBodyLabel}
                </Label>
                <Textarea
                  id="catalog-email-body"
                  data-testid="catalog-email-body-input"
                  rows={2}
                  value={emailBody}
                  onChange={(e) => setEmailBody(e.target.value)}
                />
              </div>
              <div className="flex justify-end">
                <Button
                  type="button"
                  size="sm"
                  data-testid="catalog-email-preview-btn"
                  disabled={emailBusy}
                  onClick={() => void handlePreviewEmail()}
                >
                  {copy.emailPreviewButton}
                </Button>
              </div>
              {emailError ? (
                <div
                  className="rounded-lg border border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] px-3 py-2 text-xs text-[var(--failed)]"
                  data-testid="catalog-email-preview-error"
                >
                  {emailError}
                </div>
              ) : null}
              {emailPreview ? (
                <div
                  className="rounded-lg border border-[color-mix(in_oklch,var(--done)_35%,transparent)] bg-[color-mix(in_oklch,var(--done)_8%,transparent)] px-3 py-2 text-xs text-fg2"
                  data-testid="catalog-email-preview-ok"
                >
                  <div className="font-medium text-fg">{copy.emailPreviewOk}</div>
                  <div className="mt-1 font-mono text-2xs text-fg3">
                    {`taint=${emailPreview.taint} · authorityCeiling=${emailPreview.authorityCeiling} · canApprove=${String(emailPreview.canApprove)} · canSendOutbound=${String(emailPreview.canSendOutbound)}`}
                  </div>
                </div>
              ) : null}
            </div>
          ) : null}
        </div>
      </div>

      <div className="card flex flex-col gap-4 p-4" data-testid="catalog-mcp-section">
        <div className="flex flex-col gap-1">
          <div className="flex items-center gap-2">
            <Plug className="size-4 text-fg3" />
            <h2 className="t-ui font-semibold text-fg">{copy.mcpTitle}</h2>
          </div>
          <p className="text-xs text-fg3">{copy.mcpSubtitle}</p>
        </div>

        {mcpSavedNotice ? (
          <div
            className="rounded-lg border border-[color-mix(in_oklch,var(--done)_35%,transparent)] bg-[color-mix(in_oklch,var(--done)_8%,transparent)] px-3 py-2 text-xs text-fg"
            data-testid="catalog-mcp-saved-banner"
          >
            {mcpSavedNotice}
          </div>
        ) : null}

        <div className="mb-3">
          <McpMarketplaceView onManageChannels={onManageChannels} />
        </div>

        <div className="flex flex-col gap-2">
          <h3 className="text-xs font-semibold text-fg2">{copy.mcpConfiguredHeading}</h3>
          {mcpQuery.error ? (
            <div className="text-xs text-[var(--failed)]">{mcpQuery.error.message}</div>
          ) : null}
          {configuredServers.length === 0 ? (
            <div className="well p-3 text-xs text-fg3" data-testid="catalog-mcp-empty">
              <div className="font-medium text-fg2">{copy.mcpEmptyTitle}</div>
              <div className="mt-0.5">{copy.mcpEmptyBody}</div>
            </div>
          ) : (
            <div className="flex flex-col gap-2" data-testid="catalog-mcp-list">
              {configuredServers.map((entry) => {
                const key = `${entry.provider}:${entry.scope}:${entry.name}`;
                const outcome = testOutcomeByKey[key];
                const isTesting = testingKey === key;
                return (
                  <div
                    key={key}
                    data-testid={`catalog-mcp-row-${entry.name}`}
                    className="well flex flex-wrap items-center justify-between gap-2 p-3 text-xs"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="font-semibold text-fg">{entry.name}</span>
                        <code className="rounded bg-s2 px-1.5 py-0.5 font-mono text-3xs text-fg3">
                          {entry.spec.type}
                        </code>
                        <Chip>{entry.scope}</Chip>
                        <Chip>{entry.provider}</Chip>
                      </div>
                      <div className="mt-1 truncate font-mono text-2xs text-fg3">
                        {summarizeMcpSpec(entry.spec)}
                      </div>
                    </div>
                    <div className="flex items-center gap-2">
                      {outcome ? (
                        <span
                          className={
                            outcome.ok
                              ? "font-mono text-2xs text-[var(--done)]"
                              : "font-mono text-2xs text-[var(--failed)]"
                          }
                          data-testid={`catalog-mcp-test-result-${entry.name}`}
                        >
                          {outcome.detail}
                        </span>
                      ) : null}
                      {entry.provider !== "codeden" ? (
                        <Button
                          type="button"
                          size="xs"
                          variant="outline"
                          disabled={isTesting}
                          data-testid={`catalog-mcp-test-btn-${entry.name}`}
                          onClick={() => void handleTestMcp(entry)}
                        >
                          <PlugZap className="mr-1 size-3" />
                          {isTesting ? copy.mcpTestingButton : copy.mcpTestButton}
                        </Button>
                      ) : null}
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>

        <div className="flex flex-col gap-2 border-t border-line pt-3">
          <div>
            <h3 className="text-xs font-semibold text-fg2">{copy.mcpPresetsHeading}</h3>
            <p className="text-2xs text-fg4">{copy.mcpPresetsSubtitle}</p>
          </div>
          <div
            className="grid grid-cols-1 gap-2.5 md:grid-cols-2"
            data-testid="catalog-mcp-presets"
          >
            {MCP_SLOT_PRESETS.map((preset) => (
              <div
                key={preset.id}
                data-testid={`catalog-mcp-preset-${preset.id}`}
                className="well flex items-start justify-between gap-3 p-3"
              >
                <div className="flex flex-col gap-1">
                  <div className="flex items-center gap-1.5">
                    <span className="text-xs font-semibold text-fg">{preset.title(copy)}</span>
                    <code className="rounded bg-s2 px-1.5 py-0.5 font-mono text-3xs text-fg3">
                      {preset.transport}
                    </code>
                  </div>
                  <p className="text-2xs text-fg3">{preset.description(copy)}</p>
                </div>
                <Button
                  type="button"
                  size="xs"
                  variant="outline"
                  data-testid={`catalog-mcp-preset-btn-${preset.id}`}
                  onClick={() => openPresetForm(preset)}
                >
                  <Plus className="mr-1 size-3" />
                  {copy.mcpPresetAddButton}
                </Button>
              </div>
            ))}
          </div>

          {selectedPreset ? (
            <div
              className="well mt-1 flex flex-col gap-2.5 p-3.5"
              data-testid="catalog-mcp-preset-form"
            >
              <div className="text-xs font-semibold text-fg">
                {`${copy.mcpFormTitle} (${selectedPreset.transport})`}
              </div>
              {mcpFormError ? (
                <div
                  className="rounded-lg border border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] px-3 py-2 text-xs text-[var(--failed)]"
                  data-testid="catalog-mcp-form-error"
                >
                  {mcpFormError}
                </div>
              ) : null}
              <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                <div className="flex flex-col gap-1">
                  <Label htmlFor="catalog-mcp-name" className="text-xs">
                    {copy.mcpFormNameLabel}
                  </Label>
                  <Input
                    id="catalog-mcp-name"
                    data-testid="catalog-mcp-name-input"
                    value={mcpName}
                    onChange={(e) => setMcpName(e.target.value)}
                  />
                </div>
                <div className="flex flex-col gap-1">
                  <Label htmlFor="catalog-mcp-provider" className="text-xs">
                    {copy.mcpFormProviderLabel}
                  </Label>
                  <select
                    id="catalog-mcp-provider"
                    data-testid="catalog-mcp-provider-select"
                    disabled={sseUnsupported}
                    value={
                      selectedPreset.transport === "sse" ? effectiveSseProvider : mcpProviderId
                    }
                    onChange={(e) => setMcpProvider(e.target.value)}
                    className="h-9 rounded-md border border-line bg-bg px-2.5 text-xs text-fg disabled:opacity-60"
                  >
                    {(selectedPreset.transport === "sse"
                      ? sseProviderIds
                      : mcpProviderChoices.ids
                    ).map((id) => (
                      <option key={id} value={id}>
                        {id}
                      </option>
                    ))}
                  </select>
                  {sseUnsupported ? (
                    <p
                      role="alert"
                      data-testid="catalog-mcp-sse-unsupported"
                      className="text-2xs text-[var(--failed)]"
                    >
                      {copy.mcpFormNoSseProvider}
                    </p>
                  ) : null}
                </div>
              </div>

              {selectedPreset.transport === "stdio" ? (
                <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                  <div className="flex flex-col gap-1">
                    <Label htmlFor="catalog-mcp-command" className="text-xs">
                      {copy.mcpFormCommandLabel}
                    </Label>
                    <Input
                      id="catalog-mcp-command"
                      data-testid="catalog-mcp-command-input"
                      value={mcpCommand}
                      onChange={(e) => setMcpCommand(e.target.value)}
                    />
                  </div>
                  <div className="flex flex-col gap-1">
                    <Label htmlFor="catalog-mcp-args" className="text-xs">
                      {copy.mcpFormArgsLabel}
                    </Label>
                    <Input
                      id="catalog-mcp-args"
                      data-testid="catalog-mcp-args-input"
                      value={mcpArgs}
                      onChange={(e) => setMcpArgs(e.target.value)}
                    />
                  </div>
                </div>
              ) : (
                <div className="flex flex-col gap-1">
                  <Label htmlFor="catalog-mcp-url" className="text-xs">
                    {copy.mcpFormUrlLabel}
                  </Label>
                  <Input
                    id="catalog-mcp-url"
                    data-testid="catalog-mcp-url-input"
                    value={mcpUrl}
                    onChange={(e) => setMcpUrl(e.target.value)}
                    placeholder="https://mcp.example.com/mcp"
                  />
                </div>
              )}

              <div className="flex justify-end gap-2 pt-1">
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  onClick={() => setSelectedPreset(null)}
                >
                  {copy.mcpFormCancelButton}
                </Button>
                <Button
                  type="button"
                  size="sm"
                  data-testid="catalog-mcp-save-btn"
                  disabled={upsertMutation.isPending || sseUnsupported}
                  onClick={handleSavePreset}
                >
                  {copy.mcpFormSaveButton}
                </Button>
              </div>
            </div>
          ) : null}
        </div>
      </div>
    </section>
  );
}
