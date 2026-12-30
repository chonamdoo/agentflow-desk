import { type ReactNode, type Ref, useRef } from "react";
import { BrandLogo } from "@/components/ui/brand-logo";
import { useComposerBounds } from "@/lib/toast-placement";

const COLUMN = "w-full max-w-[calc(var(--s9u)*8-var(--s1u))]";

export function NaraPage({
  title,
  hint,
  bar,
  progress,
  notice,
  start,
  end,
  testId,
  footerTestId,
  children,
  ref,
}: {
  title: string;
  hint: string;
  bar?: ReactNode;
  progress?: ReactNode;
  notice?: ReactNode;
  start?: ReactNode;
  end: ReactNode;
  testId?: string;
  footerTestId?: string;
  children: ReactNode;
  ref?: Ref<HTMLDivElement>;
}) {
  const footer = useRef<HTMLElement>(null);
  useComposerBounds(footer);
  return (
    <div
      ref={ref}
      data-part="page"
      data-testid={testId}
      className="flex h-dvh flex-col overflow-hidden bg-background font-page text-[length:var(--t-body)] leading-normal tabular-nums tracking-[-0.012em] text-fg"
    >
      {bar ? (
        <div className="flex min-h-[var(--sz-control-lg)] shrink-0 items-center justify-end px-[var(--s4u)] short-page:min-h-[var(--sz-control-md)]">
          {bar}
        </div>
      ) : null}
      <main className="scroll-thin flex min-h-0 flex-1 overflow-auto px-[var(--s6u)] pt-[calc(var(--s6u)_+_var(--s0_5u))] pb-[var(--s6u)] max-[599px]:px-[var(--s4u)] short-page:pt-[var(--s2u)] short-page:pb-[var(--s3u)]">
        <div
          className={`m-auto flex flex-col gap-[var(--s5u)] short-page:gap-[var(--s3u)] ${COLUMN}`}
        >
          <div
            aria-live="polite"
            className="grid justify-items-center gap-[var(--s1_5u)] text-center short-page:grid-cols-[auto_auto] short-page:items-center short-page:justify-center short-page:gap-x-[var(--s2u)]"
          >
            <BrandLogo
              size={48}
              className="mb-[var(--s2u)] short-page:mb-0 short-page:[--n:var(--s6u)]!"
            />
            <h1 className="text-[length:var(--t-display)] leading-[1.3] font-[650] tracking-[inherit] short-page:text-[length:var(--t-h2)]">
              {title}
            </h1>
            <p className="text-[length:var(--t-title)] tracking-[-0.012em] text-fg3 short-page:hidden">
              {hint}
            </p>
          </div>
          {progress}
          {children}
        </div>
      </main>
      <footer
        ref={footer}
        data-testid={footerTestId}
        className="grid shrink-0 justify-items-center gap-[var(--s2_5u)] border-t-[length:var(--border-hairline)] border-line px-[var(--s6u)] py-[var(--s3u)] max-[599px]:px-[var(--s4u)] short-page:py-[var(--s2u)] short-page:[&_[data-part=note]>span:first-child]:self-center"
      >
        {notice ? <div className={COLUMN}>{notice}</div> : null}
        <div className={`flex items-center gap-[var(--s3u)] ${COLUMN}`}>
          {start ? <div className="-ml-[var(--s3u)] flex">{start}</div> : null}
          <span className="flex-1" />
          {end}
        </div>
      </footer>
    </div>
  );
}
