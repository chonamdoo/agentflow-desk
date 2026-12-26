import { AfIncidentOwnerRepo } from "@codeden/contracts";
import { useMutation } from "@tanstack/react-query";
import { type FormEvent, useId, useRef, useState } from "react";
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
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { describeRequestError } from "@/lib/request-error";

export function AfIncidentReportDialog({
  onClose,
  onCreated,
}: {
  onClose: () => void;
  onCreated: (draftId: string) => Promise<void>;
}) {
  const client = useClient();
  const { t } = useI18n();
  const id = useId();
  const keys = useRef(new Map<string, string>());
  const [title, setTitle] = useState("");
  const [summary, setSummary] = useState("");
  const [ownerRepo, setOwnerRepo] = useState<AfIncidentOwnerRepo>("desk");
  const [sensitive, setSensitive] = useState(false);
  const report = useMutation({
    networkMode: "always",
    mutationFn: () => {
      const draft = { title: title.trim(), summary: summary.trim(), ownerRepo, sensitive };
      const content = JSON.stringify(draft);
      const idempotencyKey =
        keys.current.get(content) ??
        (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function"
          ? `web-${crypto.randomUUID()}`
          : `web-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`);
      keys.current.set(content, idempotencyKey);
      return client.incidents.report({ ...draft, idempotencyKey });
    },
    onSuccess: (created) => onCreated(created.id),
  });
  const blocked = !title.trim() || !summary.trim() || report.isPending;

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!blocked) report.mutate();
  };

  return (
    <Dialog open onOpenChange={(open) => !open && !report.isPending && onClose()}>
      <DialogContent className="sm:max-w-md">
        <form className="contents" onSubmit={submit}>
          <DialogHeader>
            <DialogTitle>{t("incidents.report.title")}</DialogTitle>
            <DialogDescription>{t("incidents.report.description")}</DialogDescription>
          </DialogHeader>
          <div className="flex flex-col gap-[var(--s1_5u)]">
            <Label htmlFor={`${id}-title`}>{t("incidents.report.name")}</Label>
            <Input
              id={`${id}-title`}
              maxLength={200}
              value={title}
              onChange={(event) => setTitle(event.target.value)}
            />
          </div>
          <div className="flex flex-col gap-[var(--s1_5u)]">
            <Label htmlFor={`${id}-summary`}>{t("incidents.report.summary")}</Label>
            <Textarea
              id={`${id}-summary`}
              className="max-h-60"
              maxLength={4000}
              value={summary}
              onChange={(event) => setSummary(event.target.value)}
            />
            <p className="t-2xs text-fg3">{t("incidents.report.summaryHelp")}</p>
          </div>
          <div className="flex flex-col gap-[var(--s1_5u)]">
            <Label htmlFor={`${id}-owner`}>{t("incidents.report.owner")}</Label>
            <Select
              value={ownerRepo}
              onValueChange={(value) => setOwnerRepo(AfIncidentOwnerRepo.parse(value))}
            >
              <SelectTrigger id={`${id}-owner`} className="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {AfIncidentOwnerRepo.options.map((option) => (
                  <SelectItem key={option} value={option}>
                    {t(`incidents.report.owner.${option}`)}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          <div className="flex items-start justify-between gap-[var(--s3u)]">
            <div>
              <Label htmlFor={`${id}-sensitive`}>{t("incidents.report.sensitive")}</Label>
              <p className="t-2xs mt-[var(--s1u)] text-fg3">
                {t("incidents.report.sensitiveHelp")}
              </p>
            </div>
            <Switch id={`${id}-sensitive`} checked={sensitive} onCheckedChange={setSensitive} />
          </div>
          {report.error && (
            <p role="alert" className="text-xs break-words text-failed">
              {describeRequestError(report.error, t)}
            </p>
          )}
          <DialogFooter>
            <Button type="button" variant="outline" disabled={report.isPending} onClick={onClose}>
              {t("incidents.report.cancel")}
            </Button>
            <Button type="submit" disabled={blocked}>
              {t(report.isPending ? "incidents.report.saving" : "incidents.report.submit")}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
