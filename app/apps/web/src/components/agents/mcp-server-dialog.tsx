import type {
  AgentConfigDiff,
  McpConfigScope,
  McpServerEntry,
  McpServerTarget,
} from "@codeden/contracts";
import { useMutation } from "@tanstack/react-query";
import { Loader2, PlugZap } from "lucide-react";
import { useEffect, useState } from "react";
import { toast } from "sonner";
import { UnsupportedCapabilityReason } from "@/components/common/unsupported-capability";
import { Segmented } from "@/components/settings/settings-ui";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useProviderChoices } from "@/lib/provider-choices";
import { useOptionalSnapshotData } from "@/lib/queries";
import { PROVIDER_LABELS } from "./agent-config-labels";
import { emptyMcpForm, formToSpec, type McpForm, mcpFormValid, specToForm } from "./mcp-form";
import { McpTestResultView, useMcpTest } from "./mcp-test-result";
import { PatchDialog } from "./patch-dialog";

type ScopeOption = { value: McpConfigScope; label: string };
const USER_SCOPE: ScopeOption[] = [{ value: "user", label: "User" }];
const SCOPES: Readonly<Record<string, ScopeOption[]>> = {
  claude: [
    { value: "user", label: "User" },
    { value: "local", label: "Local (this project, private)" },
    { value: "project", label: "Project (.mcp.json)" },
  ],
  codex: [{ value: "user", label: "User (config.toml)" }],
};

function Field({ id, label, children }: { id: string; label: string; children: React.ReactNode }) {
  return (
    <div className="space-y-1.5">
      <Label htmlFor={id} className="text-xs">
        {label}
      </Label>
      {children}
    </div>
  );
}

/**
 * Add or edit one MCP server in the provider's native config (Claude: ~/.claude.json or
 * .mcp.json; Codex: config.toml). Saving goes through a server-side diff preview first.
 */
export function McpServerDialog({
  open,
  onOpenChange,
  projectId,
  editing,
  existingServers = [],
  onSaved,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  projectId: string | null;
  editing: McpServerEntry | null;
  existingServers?: readonly McpServerEntry[];
  onSaved: () => void;
}) {
  const { lang, t } = useI18n();
  const client = useClient();
  const choices = useProviderChoices(PROVIDER_LABELS);
  const providers = useOptionalSnapshotData((s) => s.providers, undefined) ?? [];
  const supportsMcpSse = (id: string) =>
    providers.find((entry) => entry.id === id)?.capabilities?.mcpSse === true;
  const [picked, setPicked] = useState<string | null>(null);
  const provider = picked ?? choices.first;
  const sseSupported = supportsMcpSse(provider);
  const sseDisabledReason = sseSupported
    ? null
    : lang === "ko"
      ? `${choices.label(provider)}은(는) SSE 방식 외부 MCP 연결을 지원하지 않아요.`
      : `${choices.label(provider)} doesn't support SSE MCP servers.`;
  const [scope, setScope] = useState<McpConfigScope>("user");
  const [name, setName] = useState("");
  const [form, setForm] = useState<McpForm>(emptyMcpForm);
  const [diff, setDiff] = useState<AgentConfigDiff | undefined>();
  const [diffError, setDiffError] = useState<string | null>(null);
  const [review, setReview] = useState(false);

  const test = useMcpTest();
  const resetTest = test.reset;

  useEffect(() => {
    if (!open) return;
    resetTest();
    if (editing && editing.provider !== "codeden") {
      setPicked(editing.provider);
      setScope(editing.scope);
      setName(editing.name);
      setForm(specToForm(editing.spec));
    } else {
      setPicked(null);
      setScope("user");
      setName("");
      setForm(emptyMcpForm);
    }
  }, [open, editing, resetTest]);

  const set = (patch: Partial<McpForm>) => {
    resetTest();
    setForm((f) => ({ ...f, ...patch }));
  };
  const target: McpServerTarget = {
    provider,
    scope,
    name,
    ...(scope !== "user" && projectId ? { projectId } : {}),
  };
  const spec = formToSpec(form, {
    supportsEnabled: provider === "codex",
    previous: editing?.provider === provider ? editing.spec : undefined,
  });
  const needsProject = scope !== "user" && !projectId;
  const nameValid = /^[A-Za-z0-9_.-]+$/.test(name);
  const duplicateEntry =
    editing === null && nameValid
      ? (existingServers.find(
          (entry) =>
            entry.provider === provider &&
            entry.scope === scope &&
            (scope === "user" ? entry.projectId === null : entry.projectId === projectId) &&
            entry.name === name,
        ) ?? null)
      : null;
  const valid = nameValid && mcpFormValid(form) && !needsProject && duplicateEntry === null;
  const testable = mcpFormValid(form) && !needsProject;

  const runTest = () => {
    setPicked(provider);
    void test.run({ ...target, name: nameValid ? name : "unsaved", spec });
  };

  const preview = async () => {
    setPicked(provider);
    setDiff(undefined);
    setDiffError(null);
    setReview(true);
    try {
      setDiff(await client.agentConfig.diffMcp({ ...target, spec }));
    } catch (e) {
      setDiffError(e instanceof Error ? e.message : String(e));
    }
  };
  const save = useMutation({
    mutationFn: () => client.agentConfig.upsertMcp({ ...target, spec }),
    onSuccess: (res) => {
      toast.success(`Saved ${name}`, {
        description: res.backupPath ? `Backup: ${res.backupPath}` : res.file,
      });
      setReview(false);
      onOpenChange(false);
      onSaved();
    },
    onError: (e) => toast.error("Not saved", { description: e.message }),
  });

  const locked = editing !== null;
  return (
    <>
      <Dialog open={open} onOpenChange={onOpenChange}>
        <DialogContent className="sm:max-w-xl" data-testid="mcp-server-dialog">
          <DialogHeader>
            <DialogTitle>{locked ? `Edit ${editing.name}` : "Add MCP server"}</DialogTitle>
            <DialogDescription>{t("agents.mcp.dialogDescription")}</DialogDescription>
            {locked && (
              <p className="t-ui text-muted-foreground" data-testid="mcp-provider-only">
                {t("agents.mcp.providerOnly")}
              </p>
            )}
          </DialogHeader>
          <div className="space-y-4">
            {!locked && (
              <div className="flex flex-wrap items-center gap-3">
                <div data-testid="mcp-provider-choice" className="min-w-0">
                  <Segmented
                    wrap
                    value={provider}
                    onChange={(p) => {
                      resetTest();
                      setPicked(p);
                      setScope("user");
                      if (!supportsMcpSse(p) && form.type === "sse") set({ type: "http" });
                    }}
                    options={choices.ids.map((id) => ({ value: id, label: choices.label(id) }))}
                  />
                </div>
                <Segmented
                  value={scope}
                  onChange={(nextScope) => {
                    resetTest();
                    setScope(nextScope);
                  }}
                  options={(Object.hasOwn(SCOPES, provider) && SCOPES[provider]) || USER_SCOPE}
                />
              </div>
            )}
            {needsProject && (
              <p className="text-2xs text-status-waiting">
                Pick a project above to use this scope.
              </p>
            )}
            {duplicateEntry && (
              <p className="text-2xs text-status-failed" data-testid="mcp-duplicate-server-warning">
                {duplicateEntry.name} ({duplicateEntry.provider} · {duplicateEntry.scope}) is
                already configured. Edit the existing server instead of creating a duplicate.
              </p>
            )}
            <div className="grid grid-cols-[1fr_auto] items-end gap-3">
              <Field id="mcp-name" label="Name">
                <Input
                  id="mcp-name"
                  value={name}
                  disabled={locked}
                  onChange={(e) => setName(e.target.value.trim())}
                  placeholder="playwright"
                  className="font-mono"
                />
              </Field>
              <Segmented
                testId="mcp-transport-choice"
                value={form.type}
                onChange={(type) => {
                  if (type === "sse" && !sseSupported) return;
                  set({ type });
                }}
                options={[
                  { value: "stdio", label: "Command" },
                  { value: "http", label: "HTTP" },
                  {
                    value: "sse" as const,
                    label: "SSE",
                    disabled: !sseSupported,
                    title: sseDisabledReason ?? undefined,
                  },
                ]}
              />
            </div>
            <UnsupportedCapabilityReason
              testId="mcp-sse-unsupported-reason"
              reason={sseDisabledReason}
            />
            {form.type === "stdio" ? (
              <>
                <Field id="mcp-command" label="Command">
                  <Input
                    id="mcp-command"
                    value={form.command}
                    onChange={(e) => set({ command: e.target.value })}
                    placeholder="npx"
                    className="font-mono text-xs"
                  />
                </Field>
                <div className="grid grid-cols-2 gap-3">
                  <Field id="mcp-args" label="Arguments (one per line)">
                    <Textarea
                      id="mcp-args"
                      rows={3}
                      value={form.args}
                      onChange={(e) => set({ args: e.target.value })}
                      placeholder="@playwright/mcp@latest"
                      className="font-mono text-xs"
                    />
                  </Field>
                  <Field id="mcp-env" label="Environment (KEY=value)">
                    <Textarea
                      id="mcp-env"
                      rows={3}
                      value={form.env}
                      onChange={(e) => set({ env: e.target.value })}
                      placeholder="DEBUG=1"
                      className="font-mono text-xs"
                    />
                  </Field>
                </div>
              </>
            ) : (
              <>
                <Field id="mcp-url" label="URL">
                  <Input
                    id="mcp-url"
                    value={form.url}
                    onChange={(e) => set({ url: e.target.value })}
                    placeholder="https://example.com/mcp"
                    className="font-mono text-xs"
                  />
                </Field>
                <Field id="mcp-headers" label="Headers (Name: value)">
                  <Textarea
                    id="mcp-headers"
                    rows={2}
                    value={form.headers}
                    onChange={(e) => set({ headers: e.target.value })}
                    placeholder="Authorization: Bearer ${TOKEN}"
                    className="font-mono text-xs"
                  />
                </Field>
                {provider === "codex" && (
                  <Field id="mcp-bearer" label="Bearer token environment variable">
                    <Input
                      id="mcp-bearer"
                      value={form.bearerTokenEnvVar}
                      onChange={(e) => set({ bearerTokenEnvVar: e.target.value })}
                      placeholder="MY_SERVICE_TOKEN"
                      className="font-mono text-xs"
                    />
                  </Field>
                )}
              </>
            )}
            {provider === "codex" && (
              <div className="flex items-center gap-2 text-xs">
                <Switch
                  id="mcp-enabled"
                  checked={form.enabled}
                  onCheckedChange={(enabled) => set({ enabled })}
                />
                <Label htmlFor="mcp-enabled" className="text-xs">
                  Enabled
                </Label>
              </div>
            )}
            {test.state && <McpTestResultView state={test.state} onDismiss={test.reset} />}
          </div>
          <DialogFooter>
            <Button
              variant="outline"
              className="sm:mr-auto"
              disabled={!testable || test.state?.status === "running"}
              title="Start or reach the server with these values and list its tools"
              onClick={runTest}
            >
              {test.state?.status === "running" ? (
                <Loader2 className="animate-spin" />
              ) : (
                <PlugZap />
              )}
              Test
            </Button>
            <Button variant="ghost" onClick={() => onOpenChange(false)}>
              {t("ambient.cancel")}
            </Button>
            <Button disabled={!valid} onClick={() => void preview()}>
              Review & save
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
      <PatchDialog
        open={review}
        onOpenChange={setReview}
        title={`Review ${name || "server"}`}
        diff={diff}
        error={diffError}
        onConfirm={() => save.mutate()}
        saving={save.isPending}
      />
    </>
  );
}
