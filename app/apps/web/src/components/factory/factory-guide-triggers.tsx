import { CircleHelp } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { useFactoryGuideStore } from "@/stores/factory-guide";

export function FactoryGuideButton({
  section,
  className,
}: {
  section?: string;
  className?: string;
}) {
  const show = useFactoryGuideStore((s) => s.show);
  return (
    <Button
      size="sm"
      variant="ghost"
      onClick={(e) => show(section, e.currentTarget)}
      title="How the factory loop works"
      aria-label="How it works"
      className={className}
      data-testid="factory-guide-open"
    >
      <CircleHelp />
      <span className="hidden sm:inline">How it works</span>
    </Button>
  );
}

export function FactoryGuideLink({
  section,
  children,
  className,
}: {
  section?: string;
  children: ReactNode;
  className?: string;
}) {
  const show = useFactoryGuideStore((s) => s.show);
  return (
    <button
      type="button"
      onClick={(e) => show(section, e.currentTarget)}
      className={cn(
        "text-primary/90 underline decoration-primary/30 underline-offset-2 hover:text-primary hover:decoration-primary",
        className,
      )}
      data-testid="factory-guide-link"
    >
      {children}
    </button>
  );
}
