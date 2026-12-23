import type { McpMarketplaceRemoteRefreshResponse } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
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
import { describeRequestError } from "@/lib/request-error";

const SHA256 = /^[0-9a-f]{64}$/;

export function McpRemoteCatalogDialog({
  open,
  onOpenChange,
  onRefreshed,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onRefreshed: (result: McpMarketplaceRemoteRefreshResponse) => void;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const urlId = useId();
  const digestId = useId();
  const [url, setUrl] = useState("");
  const [digest, setDigest] = useState("");
  const expectedSha256 = digest.trim().toLowerCase();
  const digestInvalid = expectedSha256 !== "" && !SHA256.test(expectedSha256);

  const refresh = useMutation({
    networkMode: "always",
    mutationFn: () =>
      client.mcpMarketplace.refreshRemote({
        url: url.trim(),
        ...(expectedSha256 ? { expectedSha256 } : {}),
      }),
    onSuccess: async (result) => {
      await queryClient.invalidateQueries({ queryKey: ["mcp-marketplace", "catalog"] });
      onRefreshed(result);
      onOpenChange(false);
    },
  });
  const blocked = url.trim() === "" || digestInvalid || refresh.isPending;

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!blocked) refresh.mutate();
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (refresh.isPending) return;
        refresh.reset();
        onOpenChange(next);
      }}
    >
      <DialogContent className="sm:max-w-md">
        <form className="contents" onSubmit={submit} noValidate>
          <DialogHeader>
            <DialogTitle>{t("mcp.remote.title")}</DialogTitle>
            <DialogDescription>{t("mcp.remote.description")}</DialogDescription>
          </DialogHeader>
          <div className="flex flex-col gap-[var(--s1_5u)]">
            <Label htmlFor={urlId}>{t("mcp.remote.url")}</Label>
            <Input
              id={urlId}
              type="url"
              inputMode="url"
              autoComplete="off"
              placeholder="https://"
              value={url}
              onChange={(event) => setUrl(event.target.value)}
            />
          </div>
          <div className="flex flex-col gap-[var(--s1_5u)]">
            <Label htmlFor={digestId}>{t("mcp.remote.digest")}</Label>
            <Input
              id={digestId}
              className="font-mono"
              autoComplete="off"
              spellCheck={false}
              aria-invalid={digestInvalid}
              value={digest}
              onChange={(event) => setDigest(event.target.value)}
            />
            <p className="t-2xs text-fg3">
              {t(digestInvalid ? "mcp.remote.digestInvalid" : "mcp.remote.digestHelp")}
            </p>
          </div>
          {refresh.error && (
            <p role="alert" className="text-xs break-words text-failed">
              {describeRequestError(refresh.error, t, {
                remote_registry_host_not_allowed: "mcp.remote.hostRefused",
                remote_registry_hosts_unreadable: "mcp.remote.hostsUnreadable",
                remote_catalog_hash_mismatch: "mcp.remote.digestMismatch",
                invalid_url: "mcp.remote.urlInvalid",
                remote_catalog_fetch_failed: "mcp.remote.fetchFailed",
                invalid_remote_catalog: "mcp.remote.catalogInvalid",
              })}
            </p>
          )}
          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              disabled={refresh.isPending}
              onClick={() => onOpenChange(false)}
            >
              {t("mcp.remote.cancel")}
            </Button>
            <Button type="submit" disabled={blocked}>
              {t(refresh.isPending ? "mcp.remote.loading" : "mcp.remote.submit")}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
