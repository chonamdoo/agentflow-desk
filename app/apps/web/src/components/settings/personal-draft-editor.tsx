import type { PersonalAssistContext, PersonalDraft } from "@codeden/contracts";
import { useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import {
  isPersonalAccessLost,
  openPersonalDraft,
  type PersonalDraftSession,
} from "@/lib/api/personal-draft-style";
import { useI18n } from "@/lib/i18n";
import {
  getPersonalAssistAuthorityState,
  subscribePersonalAssistAuthority,
} from "@/lib/personal-assist-authority";
import type { DraftNotice } from "@/lib/personal-draft-state";
import { usePersonalAssistScope } from "./personal-assist-scope";

interface PersonalDraftEditorProps {
  draft: PersonalDraft;
  owner: PersonalAssistContext;
}

export function PersonalDraftEditor({
  draft,
  owner,
  shown = true,
}: PersonalDraftEditorProps & { shown?: boolean }) {
  const key = useMemo(
    () => JSON.stringify([owner.accountId, owner.deviceId, draft.requestId]),
    [owner.accountId, owner.deviceId, draft.requestId],
  );
  return <OwnedDraft key={key} draft={draft} owner={owner} shown={shown} />;
}

function OwnedDraft({ draft, owner, shown }: PersonalDraftEditorProps & { shown: boolean }) {
  const { t } = useI18n();
  const scope = usePersonalAssistScope();
  const authorityEpoch = useSyncExternalStore(
    subscribePersonalAssistAuthority,
    () => getPersonalAssistAuthorityState().epoch,
    () => getPersonalAssistAuthorityState().epoch,
  );
  const [source, setSource] = useState<PersonalDraftEditorProps | null>({ draft, owner });
  const [mountedEpoch] = useState(authorityEpoch);
  const [opened, setOpened] = useState(scope);
  const [attempt, setAttempt] = useState(0);
  if (authorityEpoch !== mountedEpoch && source) setSource(null);
  if (opened === null && scope !== null && authorityEpoch === mountedEpoch) setOpened(scope);
  if (opened !== null && scope !== opened && source) setSource(null);
  if (!source) return shown ? <p role="status">{t("settings.personalDraft.ended")}</p> : null;
  if (opened === null) return null;
  return (
    <DraftSession
      key={attempt}
      shown={shown}
      source={source}
      setSource={setSource}
      retry={() => setAttempt((n) => n + 1)}
    />
  );
}

function DraftSession({
  shown,
  source,
  setSource,
  retry,
}: {
  shown: boolean;
  source: PersonalDraftEditorProps;
  setSource: (source: null) => void;
  retry: () => void;
}) {
  const { t } = useI18n();
  const [session, setSession] = useState<PersonalDraftSession | null>(null);
  const [failed, setFailed] = useState(false);

  useLayoutEffect(() => {
    const controller = new AbortController();
    void openPersonalDraft(source.draft, source.owner, controller.signal)
      .then((current) => {
        const watch = () => {
          if (!controller.signal.aborted && current.read().phase === "ended") setSource(null);
        };
        current.subscribe(watch);
        watch();
        if (!controller.signal.aborted) setSession(current);
      })
      .catch((error) => {
        if (controller.signal.aborted) return;
        if (isPersonalAccessLost(error)) setSource(null);
        else setFailed(true);
      });
    return () => controller.abort();
  }, [source, setSource]);

  if (!shown) return null;
  if (failed)
    return (
      <div className="flex flex-wrap items-center gap-[var(--s2u)]">
        <p role="alert">{t("settings.personalDraft.openFailed")}</p>
        <Button type="button" variant="outline" className="min-h-11" onClick={retry}>
          {t("settings.personalDraft.retryOpen")}
        </Button>
      </div>
    );
  return session ? <DraftFields session={session} /> : null;
}

function noticeKey(notice: DraftNotice) {
  switch (notice) {
    case "style_unavailable":
      return "settings.personalDraft.noExamples";
    case "style_changed":
      return "settings.personalDraft.examplesChanged";
    case "style_pending":
    case "draft_pending":
    case "unconfirmed":
      return "settings.personalDraft.unconfirmed";
    case "draft_expired":
    case "draft_not_found":
      return "settings.personalDraft.expired";
    case "style_facts_unverified":
      return "settings.personalDraft.unverified";
    case "cancelled":
      return "settings.personalDraft.cancelled";
    default:
      return "settings.personalDraft.failed";
  }
}

function DraftFields({ session }: { session: PersonalDraftSession }) {
  const { t } = useI18n();
  const state = useSyncExternalStore(session.subscribe, session.read, session.read);
  const confirmed = useSyncExternalStore(
    session.subscribeConfirmed,
    session.isConfirmed,
    session.isConfirmed,
  );
  const input = useRef<HTMLTextAreaElement>(null);
  if (!confirmed) return null;
  const pending = state.phase === "pending";
  return (
    <div className="space-y-[var(--s3u)]">
      <Textarea
        ref={input}
        rows={5}
        value={state.body}
        autoComplete="off"
        spellCheck={false}
        aria-label={t("settings.personalDraft.input")}
        onChange={(event) => session.edit(state.version, event.target.value)}
      />
      <p className="text-2xs ink3">{t("settings.personalDraft.help")}</p>
      <div className="flex flex-wrap items-center gap-[var(--s2u)]">
        <Button
          type="button"
          className="min-h-11"
          pending={pending}
          disabled={state.phase !== "ready"}
          onClick={() => void session.apply(state.version)}
        >
          {t("settings.personalDraft.apply")}
        </Button>
        {pending && (
          <Button
            type="button"
            variant="outline"
            className="min-h-11"
            onClick={() => {
              session.cancel();
              input.current?.focus();
            }}
          >
            {t("settings.personalDraft.cancel")}
          </Button>
        )}
        {state.phase === "applied" && (
          <Button
            type="button"
            variant="outline"
            className="min-h-11"
            onClick={() => {
              session.undo(state.version);
              input.current?.focus();
            }}
          >
            {t("settings.personalDraft.undo")}
          </Button>
        )}
      </div>
      <p role="status">
        {pending
          ? t("settings.personalDraft.pending")
          : state.phase === "applied"
            ? t("settings.personalDraft.applied")
            : state.notice && t(noticeKey(state.notice))}
      </p>
    </div>
  );
}
