import type { Project } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useId, useState } from "react";
import { z } from "zod";
import { ActionSheetDialog } from "@/components/ui/action-sheet-dialog";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { serverOrigin, useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useOptionalSnapshotData } from "@/lib/queries";
import { botFetch, explainDeviceRefusal } from "@/lib/view-only";

const DelegationResponse = z.object({
  delegated: z.boolean(),
  afRunId: z.string().nullish(),
  branch: z.string().nullish(),
  reason: z.string().nullish(),
});

const DelegationFailure = z.object({
  error: z.object({ code: z.string().optional(), message: z.string().optional() }),
});

type DelegationResult =
  | { readonly kind: "delegated"; readonly branch: string }
  | { readonly kind: "not-delegated"; readonly reason: string }
  | { readonly kind: "refused"; readonly code: string; readonly message: string };

export interface DelegateMemberOption {
  readonly botId: string;
  readonly name: string;
}

export type DelegateTarget =
  | {
      readonly kind: "bot";
      readonly botId: string;
      readonly conversationId?: string | undefined;
    }
  | {
      readonly kind: "room";
      readonly roomId: string;
      readonly members?: readonly DelegateMemberOption[] | undefined;
    };

interface DelegationRequest {
  readonly task: string;
  readonly projectId: string;
  readonly composition?: string | undefined;
  readonly conversationId?: string | undefined;
  readonly botId?: string | undefined;
}

async function submitAfDelegation(
  target: DelegateTarget,
  body: DelegationRequest,
): Promise<DelegationResult> {
  const endpoint =
    target.kind === "bot"
      ? `${serverOrigin}/api/bots/${encodeURIComponent(target.botId)}/delegate-af`
      : `${serverOrigin}/api/rooms/${encodeURIComponent(target.roomId)}/delegate-af`;
  try {
    const res = await botFetch(endpoint, {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body),
    });
    const payload: unknown = await res.json().catch(() => null);
    if (!res.ok) {
      const failure = DelegationFailure.safeParse(payload);
      const code = failure.data?.error.code ?? "";
      const rawMessage = failure.data?.error.message;
      const explained = explainDeviceRefusal(res, code || undefined, rawMessage);
      return {
        kind: "refused",
        code,
        message: explained ?? rawMessage ?? `HTTP ${res.status}`,
      };
    }
    const done = DelegationResponse.parse(payload);
    return done.delegated
      ? { kind: "delegated", branch: done.branch ?? "" }
      : { kind: "not-delegated", reason: done.reason ?? "" };
  } catch (error) {
    return {
      kind: "refused",
      code: "",
      message: error instanceof Error ? error.message : String(error),
    };
  }
}

function refusalMessage(
  result: Extract<DelegationResult, { readonly kind: "refused" }>,
  targetKind: DelegateTarget["kind"],
  t: ReturnType<typeof useI18n>["t"],
): string {
  if (result.code === "approval_required") {
    return t("bots.delegate.approvalRequired");
  }
  if (targetKind === "room") {
    if (result.code === "tainted_room_confirmation_required" || result.code === "room_tainted") {
      return t("bots.delegate.roomTainted");
    }
    if (result.code === "room_archived") {
      return t("bots.delegate.roomArchived");
    }
    if (result.code === "owner_confirmation_forbidden") {
      return t("bots.delegate.ownerConfirmationForbidden");
    }
  }
  return t("bots.delegate.failed", { reason: result.message });
}

const EMPTY_PROJECTS: readonly Project[] = [];
const EMPTY_MEMBERS: readonly DelegateMemberOption[] = [];

const FIELD_CLASS =
  "min-h-9 w-full min-w-0 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-2.5 text-xs text-foreground";

interface DelegateDialogProps {
  readonly target: DelegateTarget;
  readonly onClose: () => void;
}

function DelegateAfDialog({ target, onClose }: DelegateDialogProps) {
  const { t } = useI18n();
  const client = useClient();
  const projects = useOptionalSnapshotData((s) => s.projects, EMPTY_PROJECTS);
  const taskId = useId();
  const [task, setTask] = useState("");
  const [chosenProjectId, setChosenProjectId] = useState("");
  const [chosenBotId, setChosenBotId] = useState("");
  const [composition, setComposition] = useState("");
  const [pending, setPending] = useState(false);
  const [result, setResult] = useState<DelegationResult | null>(null);
  const isRoom = target.kind === "room";
  const testPrefix = isRoom ? "room-delegate-af" : "bot-delegate-af";
  const members = isRoom ? (target.members ?? EMPTY_MEMBERS) : EMPTY_MEMBERS;
  const selectedBotId =
    chosenBotId && members.some((member) => member.botId === chosenBotId)
      ? chosenBotId
      : (members[0]?.botId ?? "");
  const projectId = chosenProjectId || (projects[0]?.id ?? "");
  const compositions = useQuery({
    queryKey: ["af-compositions", projectId],
    queryFn: () => client.listAfCompositions(projectId),
    enabled: Boolean(projectId),
    retry: false,
  });
  const choices = compositions.data
    ? [...compositions.data.builtins, ...compositions.data.customs].filter((item) => item.valid)
    : [];
  const delegated = result?.kind === "delegated";

  const submit = async () => {
    if (pending || !task.trim() || !projectId) return;
    setPending(true);
    setResult(null);
    const body: DelegationRequest =
      target.kind === "bot"
        ? {
            task: task.trim(),
            projectId,
            composition: composition || undefined,
            conversationId: target.conversationId,
          }
        : {
            task: task.trim(),
            projectId,
            composition: composition || undefined,
            botId: selectedBotId || undefined,
          };
    setResult(await submitAfDelegation(target, body));
    setPending(false);
  };

  return (
    <ActionSheetDialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={t("bots.delegate.title")}
      description={t(isRoom ? "bots.delegate.roomDescription" : "bots.delegate.description")}
      testId={`${testPrefix}-dialog`}
      footer={
        <>
          <Button type="button" variant="ghost" onClick={onClose}>
            {t(delegated ? "bots.delegate.close" : "bots.delegate.cancel")}
          </Button>
          {!delegated && (
            <Button
              type="button"
              data-testid={`${testPrefix}-submit`}
              disabled={pending || !task.trim() || !projectId}
              onClick={() => void submit()}
            >
              {t("bots.delegate.submit")}
            </Button>
          )}
        </>
      }
    >
      <div className="flex min-w-0 flex-col gap-2 text-xs">
        {isRoom && members.length > 0 && (
          <label className="flex flex-col gap-1">
            <span className="font-semibold">{t("bots.delegate.roomBot")}</span>
            <select
              data-testid="room-delegate-af-bot"
              className={FIELD_CLASS}
              value={selectedBotId}
              disabled={pending || delegated}
              onChange={(event) => setChosenBotId(event.target.value)}
            >
              {members.map((member) => (
                <option key={member.botId} value={member.botId}>
                  {member.name}
                </option>
              ))}
            </select>
          </label>
        )}
        <label className="flex flex-col gap-1" htmlFor={taskId}>
          <span className="font-semibold">{t("bots.delegate.task")}</span>
          <Textarea
            id={taskId}
            data-testid={`${testPrefix}-task`}
            value={task}
            maxLength={8000}
            disabled={pending || delegated}
            onChange={(event) => setTask(event.target.value)}
          />
        </label>
        <label className="flex flex-col gap-1">
          <span className="font-semibold">{t("bots.delegate.project")}</span>
          <select
            data-testid={`${testPrefix}-project`}
            className={FIELD_CLASS}
            value={projectId}
            disabled={pending || delegated}
            onChange={(event) => {
              setChosenProjectId(event.target.value);
              setComposition("");
            }}
          >
            {projects.map((project) => (
              <option key={project.id} value={project.id}>
                {project.name}
              </option>
            ))}
          </select>
        </label>
        <label className="flex flex-col gap-1">
          <span className="font-semibold">{t("bots.delegate.composition")}</span>
          <select
            data-testid={`${testPrefix}-composition`}
            className={FIELD_CLASS}
            value={composition}
            disabled={pending || delegated}
            onChange={(event) => setComposition(event.target.value)}
          >
            <option value="">{t("bots.delegate.compositionDefault")}</option>
            {choices.map((item) => (
              <option
                key={item.selector}
                value={item.selector}
                disabled={item.selectable === false}
              >
                {item.label}
              </option>
            ))}
          </select>
        </label>
        {result && (
          <p role="status" data-testid={`${testPrefix}-result`} className="break-words">
            {result.kind === "delegated"
              ? t("bots.delegate.done", { branch: result.branch })
              : result.kind === "not-delegated"
                ? t("bots.delegate.notDelegated", { reason: result.reason })
                : refusalMessage(result, target.kind, t)}
          </p>
        )}
        {result && result.kind !== "refused" && (
          <Link
            to="/projects/$projectId"
            params={{ projectId }}
            className="font-semibold underline underline-offset-2"
          >
            {t("bots.delegate.openProject")}
          </Link>
        )}
      </div>
    </ActionSheetDialog>
  );
}

export function BotDelegateAf({
  botId,
  conversationId,
  disabled,
}: {
  readonly botId: string;
  readonly conversationId?: string | undefined;
  readonly disabled: boolean;
}) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button
        type="button"
        variant="outline"
        size="sm"
        className="w-full pointer-coarse:min-h-11"
        data-testid="bot-delegate-af-open"
        disabled={disabled}
        onClick={() => setOpen(true)}
      >
        {t("bots.delegate.open")}
      </Button>
      {open && (
        <DelegateAfDialog
          target={{ kind: "bot", botId, conversationId }}
          onClose={() => setOpen(false)}
        />
      )}
    </>
  );
}

export function RoomDelegateAf({
  roomId,
  members,
  disabled,
}: {
  readonly roomId: string;
  readonly members?: readonly DelegateMemberOption[] | undefined;
  readonly disabled: boolean;
}) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button
        type="button"
        variant="outline"
        size="sm"
        className="w-auto pointer-coarse:min-h-11"
        data-testid="room-delegate-af-open"
        disabled={disabled}
        onClick={() => setOpen(true)}
      >
        {t("bots.delegate.open")}
      </Button>
      {open && (
        <DelegateAfDialog
          target={{ kind: "room", roomId, members }}
          onClose={() => setOpen(false)}
        />
      )}
    </>
  );
}
