import type { McpMarketplaceInstallView, McpOAuthStatus } from "@codeden/contracts";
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
import { refreshMcpOAuthToken, saveMcpOAuthToken } from "@/lib/api/mcp-owner-api";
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
  { key: "expiresIn", label: "mcp.oauth.expiresIn", type: "number" },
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

export function McpOAuthActions({
  install,
  disabled,
  onChanged,
  onError,
}: {
  install: McpMarketplaceInstallView;
  disabled: boolean;
  onChanged: (message: string) => void;
  onError: (message: string) => void;
}) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const name = install.titleKo;
  const refresh = useMutation({
    networkMode: "always",
    mutationFn: () => refreshMcpOAuthToken(install.installId),
    onSuccess: () => onChanged(t("mcp.oauth.refreshed", { name })),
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
          disabled={disabled || refresh.isPending}
          onClick={() => refresh.mutate()}
        >
          {t("mcp.oauth.refresh")}
        </Button>
      ) : null}
      <Button
        type="button"
        size="xs"
        variant="outline"
        disabled={disabled}
        onClick={() => setOpen(true)}
      >
        {t(install.oauth ? "mcp.oauth.replace" : "mcp.oauth.register")}
      </Button>
      {open ? (
        <McpOAuthDialog
          installId={install.installId}
          name={name}
          onClose={() => setOpen(false)}
          onSaved={() => {
            setOpen(false);
            onChanged(t("mcp.oauth.saved", { name }));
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
  onSaved: () => void;
}) {
  const { t } = useI18n();
  const id = useId();
  const [values, setValues] = useState<Partial<Record<FieldKey, string>>>({});
  const [confirmed, setConfirmed] = useState(false);
  const save = useMutation({
    networkMode: "always",
    mutationFn: () => {
      const text = (key: FieldKey) => values[key]?.trim() || undefined;
      const expiresIn = Number(text("expiresIn"));
      return saveMcpOAuthToken(installId, {
        accessToken: text("accessToken") ?? "",
        refreshToken: text("refreshToken"),
        tokenEndpoint: text("tokenEndpoint"),
        clientId: text("clientId"),
        clientSecret: text("clientSecret"),
        expiresIn: Number.isInteger(expiresIn) && expiresIn > 0 ? expiresIn : undefined,
      });
    },
    onSuccess: onSaved,
  });
  const ready = Boolean(values.accessToken?.trim()) && confirmed && !save.isPending;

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
                autoComplete="off"
                value={values[field.key] ?? ""}
                onChange={(e) => {
                  setValues((prev) => ({ ...prev, [field.key]: e.target.value }));
                  setConfirmed(false);
                }}
              />
            </div>
          ))}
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
