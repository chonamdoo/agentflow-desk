import type {
  McpMarketplaceInstallView,
  McpOAuthStatus,
  McpVaultWarning,
} from "@codeden/contracts";
import { useMutation } from "@tanstack/react-query";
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
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";

const STATUS_KEYS = {
  connected: "mcp.oauth.connected",
  expiring: "mcp.oauth.expiring",
  expired: "mcp.oauth.expired",
  needs_reauth: "mcp.oauth.needsReauth",
} as const satisfies Record<McpOAuthStatus["authStatus"], string>;

const FIELDS = [
  { key: "accessToken", label: "mcp.oauth.accessToken", type: "password" },
  { key: "refreshToken", label: "mcp.oauth.refreshToken", type: "password" },
  { key: "tokenEndpoint", label: "mcp.oauth.tokenEndpoint", type: "url" },
  { key: "clientId", label: "mcp.oauth.clientId", type: "text" },
  { key: "clientSecret", label: "mcp.oauth.clientSecret", type: "password" },
  { key: "expiresIn", label: "mcp.oauth.expiresIn", type: "text" },
] as const;

type FieldKey = (typeof FIELDS)[number]["key"];

export function McpOAuthBadge({ install }: { install: McpMarketplaceInstallView }) {
  const { t } = useI18n();
  if (!install.oauth) return null;
  const { authStatus } = install.oauth;
  return (
    <span
      className={`badge text-2xs ${authStatus === "connected" ? "text-[var(--done)]" : "text-[var(--needs)]"}`}
      data-testid={`mcp-oauth-status-${install.installId}`}
    >
      {t(STATUS_KEYS[authStatus])}
    </span>
  );
}

function expirySeconds(raw: string): number | null | undefined {
  const text = raw.trim();
  if (!text) return undefined;
  const seconds = Number(text);
  return /^\d+$/.test(text) && Number.isSafeInteger(seconds) ? seconds : null;
}

export function McpOAuthActions({
  install,
  disabled,
  owner,
  onChanged,
  onError,
}: {
  install: McpMarketplaceInstallView;
  disabled: boolean;
  owner: { blocked: boolean; viewOnly: boolean; reason: string | null };
  onChanged: (message: string, warnings: readonly McpVaultWarning[]) => void;
  onError: (message: string) => void;
}) {
  const client = useClient();
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const name = install.titleKo;
  const refresh = useMutation({
    networkMode: "always",
    mutationFn: () => client.mcpMarketplace.refreshOAuthToken(install.installId),
    onSuccess: () => onChanged(t("mcp.oauth.refreshed", { name }), []),
    onError: (e) => onError(e.message),
  });
  if (install.transport === "stdio") return null;
  return (
    <>
      {install.oauth?.hasRefreshToken ? (
        <Button
          type="button"
          size="xs"
          variant="outline"
          disabled={disabled || refresh.isPending || owner.viewOnly}
          onClick={() => refresh.mutate()}
        >
          {t("mcp.oauth.refresh")}
        </Button>
      ) : null}
      <Button
        type="button"
        size="xs"
        variant="outline"
        disabled={disabled || owner.blocked}
        title={owner.reason ?? undefined}
        onClick={() => setOpen(true)}
      >
        {t(install.oauth ? "mcp.oauth.replace" : "mcp.oauth.register")}
      </Button>
      {open ? (
        <McpOAuthDialog
          installId={install.installId}
          name={name}
          onClose={() => setOpen(false)}
          onSaved={(warnings) => {
            setOpen(false);
            onChanged(t("mcp.oauth.saved", { name }), warnings);
          }}
        />
      ) : null}
    </>
  );
}

function McpOAuthDialog({
  installId,
  name,
  onClose,
  onSaved,
}: {
  installId: string;
  name: string;
  onClose: () => void;
  onSaved: (warnings: readonly McpVaultWarning[]) => void;
}) {
  const client = useClient();
  const { t } = useI18n();
  const id = useId();
  const [remember, setRemember] = useState(false);
  const [values, setValues] = useState<Partial<Record<FieldKey, string>>>({});
  const [confirmed, setConfirmed] = useState(false);
  const save = useMutation({
    networkMode: "always",
    mutationFn: () => {
      const text = (key: FieldKey) => values[key]?.trim() || undefined;
      return client.mcpMarketplace.saveOAuthToken(installId, {
        confirmedByOwner: true,
        oauth: {
          accessToken: text("accessToken") ?? "",
          refreshToken: text("refreshToken"),
          tokenEndpoint: text("tokenEndpoint"),
          clientId: text("clientId"),
          clientSecret: text("clientSecret"),
          expiresIn: expiry ?? undefined,
        },
        rememberSecrets: remember ? true : undefined,
      });
    },
    onSuccess: (res) => onSaved(res.vaultWarnings ?? []),
  });
  const expiry = expirySeconds(values.expiresIn ?? "");
  const ready =
    Boolean(values.accessToken?.trim()) && confirmed && expiry !== null && !save.isPending;

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (ready) save.mutate();
  };

  return (
    <Dialog open onOpenChange={(open) => !open && !save.isPending && onClose()}>
      <DialogContent className="max-h-[90vh] overflow-y-auto sm:max-w-md">
        <form className="contents" onSubmit={submit} noValidate>
          <DialogHeader>
            <DialogTitle>{t("mcp.oauth.title", { name })}</DialogTitle>
            <DialogDescription>{t("mcp.oauth.description")}</DialogDescription>
          </DialogHeader>
          {FIELDS.map((field) => (
            <div key={field.key} className="flex flex-col gap-[var(--s1_5u)]">
              <Label htmlFor={`${id}-${field.key}`}>{t(field.label)}</Label>
              <Input
                id={`${id}-${field.key}`}
                type={field.type}
                inputMode={field.key === "expiresIn" ? "numeric" : undefined}
                aria-invalid={field.key === "expiresIn" && expiry === null}
                autoComplete="off"
                value={values[field.key] ?? ""}
                onChange={(e) => {
                  setValues((prev) => ({ ...prev, [field.key]: e.target.value }));
                  setConfirmed(false);
                }}
              />
              {field.key === "expiresIn" && expiry === null ? (
                <p role="alert" className="text-2xs text-[var(--failed)]">
                  {t("mcp.oauth.expiresInvalid")}
                </p>
              ) : null}
            </div>
          ))}
          <p className="text-2xs text-fg3">{t("mcp.secrets.memoryOnly")}</p>
          <label className="flex cursor-pointer items-center gap-[var(--s2u)] text-xs text-fg2">
            <input
              type="checkbox"
              checked={remember}
              onChange={(e) => setRemember(e.target.checked)}
            />
            <span>{t("mcp.secrets.remember")}</span>
          </label>
          <label className="well flex cursor-pointer items-center gap-[var(--s2u)] p-[var(--s3u)] text-xs font-semibold text-fg">
            <input
              type="checkbox"
              checked={confirmed}
              onChange={(e) => setConfirmed(e.target.checked)}
            />
            <span>{t("mcp.oauth.confirm")}</span>
          </label>
          {save.error ? (
            <p role="alert" className="break-words text-xs text-[var(--failed)]">
              {save.error.message}
            </p>
          ) : null}
          <DialogFooter>
            <Button type="submit" variant="action" disabled={!ready}>
              {t("mcp.oauth.save")}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
