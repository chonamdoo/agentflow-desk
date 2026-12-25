import {
  PERSONAL_TEXT_LIMIT,
  type PersonalAssistContext,
  type PersonalDraft,
  PersonalStyleText,
} from "@codeden/contracts";
import { useCallback, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import {
  createPersonalDraft,
  isDraftRequestSettled,
  isPersonalAccessLost,
} from "@/lib/api/personal-draft-style";
import { StyleChangeRejected } from "@/lib/api/personal-reply-style";
import { useI18n } from "@/lib/i18n";
import { randomUuid } from "@/lib/random-uuid";
import { PersonalDraftEditor } from "./personal-draft-editor";
import { SettingRow } from "./settings-ui";

type RequestNotice = "requestRejected" | "requestFailed" | "requestUnconfirmed";

export function PersonalDraftEntry({
  owner,
  shown,
  onAccessLost,
  onDraftCreated,
}: {
  owner: PersonalAssistContext;
  shown: boolean;
  onAccessLost: () => void;
  onDraftCreated?: (requestId: string) => void;
}) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const [input, setInput] = useState("");
  const [draft, setDraft] = useState<PersonalDraft | null>(null);
  const [pending, setPending] = useState(false);
  const [notice, setNotice] = useState<RequestNotice | null>(null);
  const run = useRef<AbortController | null>(null);
  const requestId = useRef<string | null>(null);

  const attachField = useCallback((field: HTMLTextAreaElement) => {
    field.focus();
    function leave() {
      if (!run.current) return;
      run.current.abort();
      run.current = null;
      setPending(false);
      setNotice("requestUnconfirmed");
    }
    document.addEventListener("visibilitychange", leave);
    return () => {
      document.removeEventListener("visibilitychange", leave);
      run.current?.abort();
      run.current = null;
    };
  }, []);

  function reset(nextOpen: boolean) {
    run.current?.abort();
    run.current = null;
    requestId.current = null;
    setPending(false);
    setNotice(null);
    setInput("");
    setDraft(null);
    setOpen(nextOpen);
  }

  async function create() {
    if (run.current) return;
    const controller = new AbortController();
    run.current = controller;
    setPending(true);
    setNotice(null);
    try {
      requestId.current ??= randomUuid();
      const next = await createPersonalDraft(
        { clientRequestId: requestId.current, input },
        owner,
        controller.signal,
      );
      if (run.current !== controller) return;
      requestId.current = null;
      setInput("");
      setDraft(next);
      onDraftCreated?.(next.requestId);
    } catch (error) {
      if (run.current !== controller) return;
      if (isPersonalAccessLost(error)) {
        reset(false);
        onAccessLost();
        return;
      }
      const settled = isDraftRequestSettled(error);
      if (settled) requestId.current = null;
      if (error instanceof StyleChangeRejected) setNotice("requestRejected");
      else setNotice(settled ? "requestFailed" : "requestUnconfirmed");
    }
    run.current = null;
    setPending(false);
  }

  if (!shown && !draft) return null;
  const valid = PersonalStyleText.safeParse(input).success;
  return (
    <div hidden={!shown}>
      <SettingRow
        label={shown ? t("settings.personalDraft.title") : ""}
        help={shown && t("settings.personalDraft.requestHelp", { max: PERSONAL_TEXT_LIMIT })}
        stacked
      >
        {draft ? (
          <div className="space-y-[var(--s3u)]">
            <PersonalDraftEditor draft={draft} owner={owner} shown={shown} />
            {shown && (
              <Button
                type="button"
                variant="outline"
                className="min-h-11"
                onClick={() => reset(true)}
              >
                {t("settings.personalDraft.another")}
              </Button>
            )}
          </div>
        ) : open ? (
          <div className="space-y-[var(--s3u)]">
            <Textarea
              ref={attachField}
              rows={3}
              value={input}
              disabled={pending}
              autoComplete="off"
              spellCheck={false}
              aria-label={t("settings.personalDraft.request")}
              placeholder={t("settings.personalDraft.request")}
              aria-invalid={!!input && !valid}
              onChange={(event) => {
                requestId.current = null;
                setInput(event.target.value);
                setNotice(null);
              }}
            />
            <div className="flex flex-wrap items-center gap-[var(--s2u)]">
              <Button
                type="button"
                className="min-h-11"
                pending={pending}
                disabled={pending || !valid}
                onClick={() => void create()}
              >
                {t("settings.personalDraft.create")}
              </Button>
              <Button
                type="button"
                variant="outline"
                className="min-h-11"
                onClick={() => reset(false)}
              >
                {t("settings.personalDraft.closeRequest")}
              </Button>
            </div>
            {pending && <p role="status">{t("settings.personalDraft.creating")}</p>}
            {notice && <p role="alert">{t(`settings.personalDraft.${notice}`)}</p>}
          </div>
        ) : (
          <Button
            type="button"
            variant="outline"
            className="min-h-11"
            onClick={() => setOpen(true)}
          >
            {t("settings.personalDraft.start")}
          </Button>
        )}
      </SettingRow>
    </div>
  );
}
