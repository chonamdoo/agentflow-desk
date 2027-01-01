import {
  type McpCustomSpec,
  McpMarketplaceInstallId,
  type McpMarketplaceInstallView,
  McpMarketplaceTransport,
  type McpVaultWarning,
} from "@codeden/contracts";
import { useMutation } from "@tanstack/react-query";
import { Plus, Trash2 } from "lucide-react";
import { type FormEvent, useId, useState } from "react";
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
import { Textarea } from "@/components/ui/textarea";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useProviderChoices } from "@/lib/provider-choices";
import { useOptionalSnapshotData } from "@/lib/queries";
import { McpBlockedNotice } from "./McpBlockedNotice";

const TRANSPORT_LABELS = {
  stdio: "mcp.custom.stdio",
  "streamable-http": "mcp.custom.http",
  sse: "mcp.custom.sse",
} as const satisfies Record<McpMarketplaceTransport, string>;

interface CustomForm {
  name: string;
  installId: string;
  transport: McpMarketplaceTransport;
  command: string;
  args: string;
  url: string;
  secrets: readonly { key: number; name: string; value: string }[];
  remember: boolean;
  providers: readonly string[] | null;
}

const EMPTY_FORM: CustomForm = {
  name: "",
  installId: "",
  transport: "stdio",
  command: "",
  args: "",
  url: "",
  secrets: [],
  remember: false,
  providers: null,
};

function specOf(form: CustomForm): McpCustomSpec {
  if (form.transport === "streamable-http") return { type: "http", url: form.url.trim() };
  if (form.transport === "sse") return { type: "sse", url: form.url.trim() };
  return {
    type: "stdio",
    command: form.command.trim(),
    args: form.args
      .split("\n")
      .map((line) => line.trim())
      .filter(Boolean),
  };
}

export function McpCustomDialog({
  existingIds,
  onClose,
  onInstalled,
}: {
  existingIds: ReadonlySet<string> | null;
  onClose: () => void;
  onInstalled: (install: McpMarketplaceInstallView, warnings: readonly McpVaultWarning[]) => void;
}) {
  const client = useClient();
  const { t } = useI18n();
  const id = useId();
  const providerChoices = useProviderChoices({});
  const [form, setForm] = useState<CustomForm>(EMPTY_FORM);
  const [confirmed, setConfirmed] = useState(false);
  const snapshotProviders = useOptionalSnapshotData((s) => s.providers, undefined) ?? [];
  const providers = form.providers ?? [providerChoices.first];
  const sseBlocked =
    form.transport === "sse"
      ? snapshotProviders
          .filter((p) => providers.includes(p.id) && p.capabilities?.mcpSseInstalls === false)
          .map((p) => p.id)
      : [];
  const secrets = Object.fromEntries(
    form.secrets
      .map((row) => [row.name.trim(), row.value.trim()] as const)
      .filter(([name, value]) => name && value),
  );

  const test = useMutation({
    networkMode: "always",
    mutationFn: () =>
      client.mcpMarketplace.testCustom({
        catalogId: "custom",
        spec: specOf(form),
        secrets,
        confirmedByOwner: true,
      }),
  });
  const add = useMutation({
    networkMode: "always",
    mutationFn: () =>
      client.mcpMarketplace.installCustom({
        catalogId: "custom",
        installId: form.installId,
        name: form.name.trim(),
        transport: form.transport,
        pinnedVersion: "custom",
        specWithoutSecrets: specOf(form),
        secrets,
        confirmedByOwner: true,
        targetProviders: [...providers],
        rememberSecrets: form.remember && Object.keys(secrets).length > 0 ? true : undefined,
      }),
    onSuccess: (res) => onInstalled(res.install, res.vaultWarnings ?? []),
  });

  const patch = (next: Partial<CustomForm>) => {
    setForm((prev) => ({ ...prev, ...next }));
    setConfirmed(false);
    test.reset();
    add.reset();
  };
  const idValid = McpMarketplaceInstallId.safeParse(form.installId).success;
  const duplicate = existingIds?.has(form.installId) ?? false;
  const target = form.transport === "stdio" ? form.command : form.url;
  const complete =
    existingIds !== null &&
    !duplicate &&
    Boolean(form.name.trim() && idValid && target.trim() && providers.length > 0);
  const busy = test.isPending || add.isPending;
  const testFailed = test.data?.ok === false || test.isError;
  const error = add.error ?? test.error;

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (complete && confirmed && !busy && !testFailed) add.mutate();
  };

  return (
    <Dialog open onOpenChange={(open) => !open && !busy && onClose()}>
      <DialogContent className="max-h-[90vh] overflow-y-auto sm:max-w-lg">
        <form className="contents" onSubmit={submit} noValidate>
          <DialogHeader>
            <DialogTitle>{t("mcp.custom.title")}</DialogTitle>
            <DialogDescription>{t("mcp.custom.description")}</DialogDescription>
          </DialogHeader>
          <div className="grid gap-[var(--s3u)] sm:grid-cols-2">
            <div className="flex min-w-0 flex-col gap-[var(--s1_5u)]">
              <Label htmlFor={`${id}-name`}>{t("mcp.custom.name")}</Label>
              <Input
                id={`${id}-name`}
                value={form.name}
                onChange={(e) => patch({ name: e.target.value })}
              />
            </div>
            <div className="flex min-w-0 flex-col gap-[var(--s1_5u)]">
              <Label htmlFor={`${id}-id`}>{t("mcp.custom.id")}</Label>
              <Input
                id={`${id}-id`}
                value={form.installId}
                autoComplete="off"
                aria-invalid={form.installId !== "" && (!idValid || duplicate)}
                aria-describedby={`${id}-id-help`}
                onChange={(e) => patch({ installId: e.target.value.trim() })}
              />
              <p id={`${id}-id-help`} className="text-2xs text-fg3">
                {t("mcp.custom.idHelp")}
              </p>
              {duplicate ? (
                <p role="alert" className="text-2xs text-[var(--failed)]">
                  {t("mcp.custom.duplicate")}
                </p>
              ) : null}
            </div>
          </div>
          <fieldset className="flex flex-col gap-[var(--s1_5u)]">
            <legend className="mb-[var(--s1_5u)] text-xs font-semibold text-fg2">
              {t("mcp.custom.transport")}
            </legend>
            <div className="flex flex-wrap gap-[var(--s2u)]">
              {McpMarketplaceTransport.options.map((value) => (
                <button
                  key={value}
                  type="button"
                  aria-pressed={form.transport === value}
                  className={
                    form.transport === value
                      ? "chip border-fg/30 bg-s3 font-semibold text-fg"
                      : "chip bg-s2 text-fg3"
                  }
                  onClick={() => {
                    if (value !== form.transport) {
                      patch({ transport: value, secrets: [], remember: false });
                    }
                  }}
                >
                  {t(TRANSPORT_LABELS[value])}
                </button>
              ))}
            </div>
          </fieldset>
          {form.transport === "stdio" ? (
            <>
              <div className="flex flex-col gap-[var(--s1_5u)]">
                <Label htmlFor={`${id}-command`}>{t("mcp.custom.command")}</Label>
                <Input
                  id={`${id}-command`}
                  value={form.command}
                  className="font-mono"
                  onChange={(e) => patch({ command: e.target.value })}
                />
              </div>
              <div className="flex flex-col gap-[var(--s1_5u)]">
                <Label htmlFor={`${id}-args`}>{t("mcp.custom.args")}</Label>
                <Textarea
                  id={`${id}-args`}
                  value={form.args}
                  className="min-h-16 font-mono"
                  onChange={(e) => patch({ args: e.target.value })}
                />
              </div>
            </>
          ) : (
            <div className="flex flex-col gap-[var(--s1_5u)]">
              <Label htmlFor={`${id}-url`}>{t("mcp.custom.url")}</Label>
              <Input
                id={`${id}-url`}
                type="url"
                inputMode="url"
                value={form.url}
                className="font-mono"
                onChange={(e) => patch({ url: e.target.value })}
              />
            </div>
          )}
          <div className="flex flex-col items-start gap-[var(--s2u)]">
            {form.secrets.map((row, index) => (
              <div key={row.key} className="flex w-full items-center gap-[var(--s2u)]">
                <Input
                  aria-label={t("mcp.custom.secretName", { index: index + 1 })}
                  placeholder={t(
                    form.transport === "stdio" ? "mcp.custom.envName" : "mcp.custom.headerName",
                  )}
                  value={row.name}
                  autoComplete="off"
                  className="min-w-0 font-mono"
                  onChange={(e) =>
                    patch({
                      secrets: form.secrets.map((s) =>
                        s.key === row.key ? { ...s, name: e.target.value } : s,
                      ),
                    })
                  }
                />
                <Input
                  aria-label={t("mcp.custom.secretValue", { index: index + 1 })}
                  type="password"
                  autoComplete="off"
                  value={row.value}
                  className="min-w-0"
                  onChange={(e) =>
                    patch({
                      secrets: form.secrets.map((s) =>
                        s.key === row.key ? { ...s, value: e.target.value } : s,
                      ),
                    })
                  }
                />
                <Button
                  type="button"
                  size="icon-sm"
                  variant="ghost"
                  aria-label={t("mcp.custom.secretRemove", { index: index + 1 })}
                  onClick={() => patch({ secrets: form.secrets.filter((s) => s.key !== row.key) })}
                >
                  <Trash2 />
                </Button>
              </div>
            ))}
            <Button
              type="button"
              size="xs"
              variant="outline"
              onClick={() =>
                patch({
                  secrets: [
                    ...form.secrets,
                    { key: (form.secrets.at(-1)?.key ?? 0) + 1, name: "", value: "" },
                  ],
                })
              }
            >
              <Plus /> {t("mcp.custom.secretAdd")}
            </Button>
            {form.secrets.length > 0 ? (
              <>
                <p className="text-2xs text-fg3">{t("mcp.secrets.memoryOnly")}</p>
                <label className="flex cursor-pointer items-center gap-[var(--s2u)] text-xs text-fg2">
                  <input
                    type="checkbox"
                    checked={form.remember}
                    onChange={(e) => {
                      const remember = e.target.checked;
                      setForm((prev) => ({ ...prev, remember }));
                    }}
                  />
                  <span>{t("mcp.secrets.remember")}</span>
                </label>
              </>
            ) : null}
          </div>
          <fieldset className="flex flex-col gap-[var(--s1_5u)]">
            <legend className="mb-[var(--s1_5u)] text-xs font-semibold text-fg2">
              {t("mcp.custom.providers")}
            </legend>
            <div className="flex flex-wrap gap-[var(--s2u)]">
              {providerChoices.ids.map((provider) => {
                const active = providers.includes(provider);
                return (
                  <button
                    key={provider}
                    type="button"
                    aria-pressed={active}
                    className={
                      active
                        ? "chip border-fg/30 bg-s3 font-semibold text-fg"
                        : "chip bg-s2 text-fg3"
                    }
                    onClick={() =>
                      patch({
                        providers: active
                          ? providers.filter((p) => p !== provider)
                          : [...providers, provider],
                      })
                    }
                  >
                    {providerChoices.label(provider)}
                  </button>
                );
              })}
            </div>
            <McpBlockedNotice providers={sseBlocked} />
          </fieldset>
          <label className="well flex cursor-pointer items-center gap-[var(--s2u)] p-[var(--s3u)] text-xs font-semibold text-fg">
            <input
              type="checkbox"
              checked={confirmed}
              onChange={(e) => setConfirmed(e.target.checked)}
            />
            <span>{t("mcp.custom.confirm")}</span>
          </label>
          {test.data ? (
            <p
              role="status"
              className={`break-words text-xs ${test.data.ok ? "text-[var(--done)]" : "text-[var(--failed)]"}`}
            >
              {test.data.ok
                ? t("mcp.custom.testOk", { count: test.data.toolCount })
                : t("mcp.custom.testFailed", { error: test.data.error ?? "" })}
            </p>
          ) : null}
          {error ? (
            <p role="alert" className="break-words text-xs text-[var(--failed)]">
              {error.message}
            </p>
          ) : null}
          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              disabled={!complete || !confirmed || busy}
              onClick={() => test.mutate()}
            >
              {t(test.isPending ? "mcp.custom.testing" : "mcp.custom.test")}
            </Button>
            <Button
              type="submit"
              variant="action"
              disabled={!complete || !confirmed || busy || testFailed}
            >
              {t(add.isPending ? "mcp.custom.adding" : "mcp.custom.add")}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
