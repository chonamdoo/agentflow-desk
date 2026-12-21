import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { Flag } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { ApiRequestError, useClient } from "@/lib/api";
import type { WebTriageReport } from "@/lib/api/automations-api";
import { automationKeys } from "@/lib/automations";
import { useI18n } from "@/lib/i18n";

type TriageDecisionKind = WebTriageReport["decision"];

const TRIAGE_DECISIONS: readonly TriageDecisionKind[] = [
  "ready",
  "needs_info",
  "unsafe",
  "out_of_scope",
  "duplicate",
];

function parsePositiveInt(raw: string): number | null {
  const trimmed = raw.trim();
  if (!/^[1-9]\d*$/.test(trimmed)) return null;
  const num = Number.parseInt(trimmed, 10);
  return Number.isSafeInteger(num) && num > 0 ? num : null;
}

export function TriageReportDialog({ projectId }: { projectId: string }) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [open, setOpen] = useState(false);
  const [issueNumberRaw, setIssueNumberRaw] = useState("");
  const [title, setTitle] = useState("");
  const [decision, setDecision] = useState<TriageDecisionKind>("ready");
  const [summary, setSummary] = useState("");
  const [duplicateOfRaw, setDuplicateOfRaw] = useState("");
  const [policyAllowStart, setPolicyAllowStart] = useState(false);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  const issueNumber = parsePositiveInt(issueNumberRaw);
  const duplicateOf = decision === "duplicate" ? parsePositiveInt(duplicateOfRaw) : null;
  const trimmedSummary = summary.trim();
  const canSubmit =
    issueNumber !== null &&
    trimmedSummary.length > 0 &&
    (decision !== "duplicate" || duplicateOf !== null);

  function resetForm() {
    setIssueNumberRaw("");
    setTitle("");
    setDecision("ready");
    setSummary("");
    setDuplicateOfRaw("");
    setPolicyAllowStart(false);
    setErrorMessage(null);
  }

  const report = useMutation({
    mutationFn: (input: WebTriageReport) => client.automations.reportTriage(input),
    onSuccess: (res, input) => {
      void queryClient.invalidateQueries({ queryKey: automationKeys.all });
      setOpen(false);
      resetForm();
      if (res.status === "recorded") {
        toast.success(t("automations.triage.recorded"));
        return;
      }
      if (res.status === "inbox") {
        toast.success(t("automations.triage.inbox"), {
          action: {
            label: t("automations.triage.openInbox"),
            onClick: () => void navigate({ to: "/inbox", search: { item: res.item.id } }),
          },
        });
        return;
      }
      if (res.status === "already_running") {
        toast.info(t("automations.triage.alreadyRunning"), {
          action: {
            label: t("automations.triage.openSession"),
            onClick: () =>
              void navigate({
                to: "/sessions/$sessionId",
                params: { sessionId: res.existing.id },
              }),
          },
        });
        return;
      }
      toast.success(t("automations.triage.started", { issue: input.issueNumber }), {
        action: {
          label: t("automations.triage.openSession"),
          onClick: () =>
            void navigate({
              to: "/sessions/$sessionId",
              params: { sessionId: res.session.id },
            }),
        },
      });
    },
    onError: (err) => {
      const description = err instanceof ApiRequestError ? err.message : String(err);
      setErrorMessage(description);
      toast.error(t("automations.triage.failed"), { description });
    },
  });

  function handleSubmit() {
    if (!canSubmit || issueNumber === null || report.isPending) return;
    setErrorMessage(null);
    const payload: WebTriageReport = {
      projectId,
      issueNumber,
      ...(title.trim() ? { title: title.trim() } : {}),
      decision,
      summary: trimmedSummary,
      ...(decision === "duplicate" && duplicateOf !== null ? { duplicateOf } : {}),
      policyAllowStart: decision === "ready" ? policyAllowStart : false,
    };
    report.mutate(payload);
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        setOpen(next);
        if (!next) resetForm();
      }}
    >
      <DialogTrigger asChild>
        <Button
          size="sm"
          variant="ghost"
          className="btn ghost sm"
          data-testid="automation-triage-report-trigger"
        >
          <Flag className="size-3.5" /> {t("automations.triage.report")}
        </Button>
      </DialogTrigger>
      <DialogContent data-testid="automation-triage-report-dialog">
        <DialogHeader>
          <DialogTitle>{t("automations.triage.title")}</DialogTitle>
          <DialogDescription>{t("automations.triage.description")}</DialogDescription>
        </DialogHeader>
        <div className="space-y-[var(--s3u)]">
          <div className="space-y-1">
            <label htmlFor="triage-issue-number" className="t-2xs font-medium text-fg">
              {t("automations.triage.issueNumber")}
            </label>
            <Input
              id="triage-issue-number"
              type="number"
              min={1}
              step={1}
              value={issueNumberRaw}
              onChange={(e) => {
                setIssueNumberRaw(e.target.value);
                setErrorMessage(null);
              }}
              data-testid="triage-issue-number-input"
            />
          </div>
          <div className="space-y-1">
            <label htmlFor="triage-issue-title" className="t-2xs font-medium text-fg">
              {t("automations.triage.issueTitle")}
            </label>
            <Input
              id="triage-issue-title"
              type="text"
              value={title}
              onChange={(e) => setTitle(e.target.value)}
              data-testid="triage-issue-title-input"
            />
          </div>
          <div className="space-y-1">
            <label htmlFor="triage-decision" className="t-2xs font-medium text-fg">
              {t("automations.triage.decision")}
            </label>
            <select
              id="triage-decision"
              value={decision}
              onChange={(e) => {
                const next = e.target.value as TriageDecisionKind;
                setDecision(next);
                if (next !== "ready") setPolicyAllowStart(false);
                setErrorMessage(null);
              }}
              className="w-full rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] px-2.5 py-1.5 t-ui text-fg"
              data-testid="triage-decision-select"
            >
              {TRIAGE_DECISIONS.map((option) => (
                <option key={option} value={option}>
                  {t(`automations.triage.decision.${option}`)}
                </option>
              ))}
            </select>
          </div>
          {decision === "duplicate" && (
            <div className="space-y-1">
              <label htmlFor="triage-duplicate-of" className="t-2xs font-medium text-fg">
                {t("automations.triage.duplicateOf")}
              </label>
              <Input
                id="triage-duplicate-of"
                type="number"
                min={1}
                step={1}
                value={duplicateOfRaw}
                onChange={(e) => {
                  setDuplicateOfRaw(e.target.value);
                  setErrorMessage(null);
                }}
                data-testid="triage-duplicate-of-input"
              />
            </div>
          )}
          <div className="space-y-1">
            <label htmlFor="triage-summary" className="t-2xs font-medium text-fg">
              {t("automations.triage.summary")}
            </label>
            <Textarea
              id="triage-summary"
              rows={3}
              value={summary}
              onChange={(e) => {
                setSummary(e.target.value);
                setErrorMessage(null);
              }}
              data-testid="triage-summary-input"
            />
          </div>
          {decision === "ready" && (
            <label className="flex items-start gap-2 t-2xs text-fg">
              <input
                type="checkbox"
                checked={policyAllowStart}
                onChange={(e) => setPolicyAllowStart(e.target.checked)}
                data-testid="triage-allow-start-checkbox"
              />
              <span className="space-y-0.5">
                <span className="block font-medium">{t("automations.triage.allowStart")}</span>
                <span className="block ink3">{t("automations.triage.allowStartHint")}</span>
              </span>
            </label>
          )}
          {errorMessage && (
            <p
              role="alert"
              className="t-2xs text-[var(--failed)]"
              data-testid="triage-report-error"
            >
              {errorMessage}
            </p>
          )}
        </div>
        <DialogFooter>
          <Button
            type="button"
            variant="outline"
            size="sm"
            onClick={() => setOpen(false)}
            disabled={report.isPending}
          >
            {t("automations.triage.cancel")}
          </Button>
          <Button
            type="button"
            variant="action"
            size="sm"
            disabled={!canSubmit || report.isPending}
            onClick={handleSubmit}
            data-testid="triage-report-submit"
          >
            {t("automations.triage.submit")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
