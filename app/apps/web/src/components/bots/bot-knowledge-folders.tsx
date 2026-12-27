import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { type FormEvent, useState } from "react";
import { z } from "zod";
import { ActionSheetDialog } from "@/components/ui/action-sheet-dialog";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { serverOrigin } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { botFetch, explainDeviceRefusal } from "@/lib/view-only";

const Access = z.enum(["none", "read_only", "read_write"]);
type Access = z.infer<typeof Access>;
const ACCESS_LEVELS = Access.options;

const BotFolder = z.object({
  folderId: z.string(),
  label: z.string(),
  rootPath: z.string().optional(),
  access: Access,
  allowedSubpaths: z.array(z.string()).default([]),
});
type BotFolder = z.infer<typeof BotFolder>;

const BotFolderList = z.object({ folders: z.array(BotFolder) });

const RegisteredFolderList = z.object({
  folders: z.array(BotFolder.pick({ folderId: true, label: true, rootPath: true })),
});

const Failure = z.object({
  error: z.object({ code: z.string().optional(), message: z.string().optional() }),
});

async function listFolders(botId: string): Promise<BotFolder[]> {
  const [registered, granted] = await Promise.all([
    request("knowledge-folders"),
    request(`${encodeURIComponent(botId)}/knowledge-folders`),
  ]);
  const own = new Map(
    BotFolderList.parse(granted).folders.map((folder) => [folder.folderId, folder]),
  );
  return RegisteredFolderList.parse(registered).folders.map(
    (folder) => own.get(folder.folderId) ?? { ...folder, access: "none", allowedSubpaths: [] },
  );
}

async function request(path: string, method = "GET", body?: unknown): Promise<unknown> {
  const res = await botFetch(`${serverOrigin}/api/bots/${path}`, {
    method,
    credentials: "include",
    ...(body === undefined
      ? {}
      : { headers: { "content-type": "application/json" }, body: JSON.stringify(body) }),
  });
  const payload: unknown = await res.json().catch(() => null);
  if (!res.ok) {
    const failure = Failure.safeParse(payload).data?.error;
    const explained = explainDeviceRefusal(res, failure?.code, failure?.message);
    throw new Error(explained ?? failure?.message ?? `HTTP ${res.status}`);
  }
  return payload;
}

type Change =
  | { readonly kind: "add"; readonly label: string; readonly rootPath: string }
  | { readonly kind: "access"; readonly folder: BotFolder; readonly access: Access }
  | { readonly kind: "remove"; readonly folder: BotFolder };

function applyChange(botId: string, change: Change): Promise<unknown> {
  if (change.kind === "add") {
    return request("knowledge-folders", "POST", {
      label: change.label,
      rootPath: change.rootPath,
      defaultAccess: "none",
      confirmedByOwner: true,
    });
  }
  const folderId = encodeURIComponent(change.folder.folderId);
  if (change.kind === "remove") {
    return request(`knowledge-folders/${folderId}?confirmedByOwner=true`, "DELETE");
  }
  return request(`${encodeURIComponent(botId)}/knowledge-folders/${folderId}`, "PUT", {
    access: change.access,
    allowedSubpaths: change.folder.allowedSubpaths,
    confirmedByOwner: true,
  });
}

export function BotKnowledgeFolders({
  botId,
  disabled,
}: {
  readonly botId: string;
  readonly disabled: boolean;
}) {
  const { t } = useI18n();
  const queryClient = useQueryClient();
  const queryKey = ["bot-knowledge-folders", botId];
  const list = useQuery({
    queryKey,
    queryFn: () => listFolders(botId),
    retry: false,
  });
  const [label, setLabel] = useState("");
  const [rootPath, setRootPath] = useState("");
  const [asking, setAsking] = useState<Change | null>(null);
  const change = useMutation({
    mutationFn: (next: Change) => applyChange(botId, next),
    onSuccess: (_result, done) => {
      if (done.kind === "add") {
        setLabel("");
        setRootPath("");
      }
      void queryClient.invalidateQueries({ queryKey: ["bot-knowledge-folders"] });
    },
  });
  const locked = disabled || change.isPending;

  const add = (event: FormEvent) => {
    event.preventDefault();
    if (label.trim() && rootPath.trim()) {
      setAsking({ kind: "add", label: label.trim(), rootPath: rootPath.trim() });
    }
  };

  const question = (next: Change) => {
    if (next.kind === "add") return t("bots.folders.confirmAdd", { path: next.rootPath });
    if (next.kind === "remove") {
      return t("bots.folders.confirmRemove", { name: next.folder.label });
    }
    return t("bots.folders.confirmAccess", {
      name: next.folder.label,
      access: t(`bots.folders.access.${next.access}`),
    });
  };

  return (
    <div data-testid="bot-knowledge-folders" className="flex min-w-0 flex-col gap-2 text-xs">
      <p className="text-muted-foreground">{t("bots.folders.description")}</p>
      {list.isError && (
        <p role="alert" className="break-words text-[var(--failed)]">
          {list.error.message}
        </p>
      )}
      {list.data?.length === 0 && <p>{t("bots.folders.empty")}</p>}
      {list.data?.map((folder) => (
        <div
          key={folder.folderId}
          data-testid="bot-knowledge-folder"
          className="flex min-w-0 flex-col gap-1 rounded-[var(--r-md)] border border-[var(--line,var(--border))] p-2"
        >
          <span className="break-words font-semibold">{folder.label}</span>
          {folder.rootPath && (
            <span className="break-all font-mono text-muted-foreground">{folder.rootPath}</span>
          )}
          <div className="flex flex-wrap items-center gap-2">
            <select
              aria-label={t("bots.folders.accessLabel", { name: folder.label })}
              className="min-h-9 min-w-0 flex-1 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-2 text-foreground pointer-coarse:min-h-11"
              value={folder.access}
              disabled={locked}
              onChange={(event) =>
                setAsking({ kind: "access", folder, access: Access.parse(event.target.value) })
              }
            >
              {ACCESS_LEVELS.map((level) => (
                <option key={level} value={level}>
                  {t(`bots.folders.access.${level}`)}
                </option>
              ))}
            </select>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              disabled={locked}
              onClick={() => setAsking({ kind: "remove", folder })}
            >
              {t("bots.folders.remove")}
            </Button>
          </div>
        </div>
      ))}
      <form className="flex min-w-0 flex-col gap-1.5" onSubmit={add}>
        <Input
          aria-label={t("bots.folders.name")}
          placeholder={t("bots.folders.name")}
          value={label}
          disabled={locked}
          onChange={(event) => setLabel(event.target.value)}
        />
        <Input
          aria-label={t("bots.folders.path")}
          placeholder={t("bots.folders.path")}
          value={rootPath}
          disabled={locked}
          onChange={(event) => setRootPath(event.target.value)}
        />
        <Button
          type="submit"
          variant="outline"
          size="sm"
          disabled={locked || !label.trim() || !rootPath.trim()}
        >
          {t("bots.folders.add")}
        </Button>
      </form>
      {change.isError && (
        <p role="alert" className="break-words text-[var(--failed)]">
          {change.error.message}
        </p>
      )}
      {asking && (
        <ActionSheetDialog
          open
          onOpenChange={(open) => {
            if (!open) setAsking(null);
          }}
          title={t("bots.folders.confirmTitle")}
          description={question(asking)}
          testId="bot-knowledge-confirm"
          footer={
            <>
              <Button type="button" variant="ghost" onClick={() => setAsking(null)}>
                {t("bots.folders.cancel")}
              </Button>
              <Button
                type="button"
                data-testid="bot-knowledge-confirm-ok"
                disabled={locked}
                onClick={() => {
                  change.mutate(asking);
                  setAsking(null);
                }}
              >
                {t("bots.folders.ok")}
              </Button>
            </>
          }
        >
          {asking.kind === "remove" && <p className="text-xs">{t("bots.folders.removeNote")}</p>}
        </ActionSheetDialog>
      )}
    </div>
  );
}
