import { cn } from "cn";
import type * as React from "react";

const BRAND_A_PATH =
  "M478 190h68a44 44 0 0 1 41 28l196 520a40 40 0 0 1-37 54h-40a44 44 0 0 1-41-28L512 400 359 764a44 44 0 0 1-41 28h-40a40 40 0 0 1-37-54l196-520a44 44 0 0 1 41-28Z";

export type BrandLogoVariant = "ember" | "mono" | "inverted" | "tile";

export interface BrandLogoProps extends Omit<React.SVGProps<SVGSVGElement>, "children"> {
  size?: number;
  variant?: BrandLogoVariant;
  label?: string;
}

export function BrandLogo({
  size = 24,
  variant = "ember",
  label,
  className,
  ...props
}: BrandLogoProps) {
  const isSmallMaster = size <= 20;
  const decorative = label === undefined;
  const fill =
    variant === "mono"
      ? "currentColor"
      : variant === "inverted"
        ? "var(--bg)"
        : variant === "tile"
          ? "#F5A93C"
          : "var(--ember)";

  const svg = (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 1024 1024"
      width={variant === "tile" || variant === "inverted" ? Math.round(size * 0.62) : size}
      height={variant === "tile" || variant === "inverted" ? Math.round(size * 0.62) : size}
      role={decorative ? undefined : "img"}
      aria-label={decorative ? undefined : label}
      aria-hidden={decorative ? true : undefined}
      focusable="false"
      data-slot="brand-logo"
      data-variant={variant}
      data-master={isSmallMaster ? "small" : "standard"}
      className={cn("block shrink-0", variant !== "tile" && variant !== "inverted" && className)}
      {...props}
    >
      {!decorative && <title>{label}</title>}
      {isSmallMaster ? (
        <g fill={fill} stroke={fill} strokeLinejoin="round">
          <path d={BRAND_A_PATH} strokeWidth={36} />
          <rect x="358" y="574" width="308" height="118" rx="59" stroke="none" />
        </g>
      ) : (
        <g fill={fill}>
          <path d={BRAND_A_PATH} />
          <rect x="372" y="588" width="280" height="90" rx="45" />
        </g>
      )}
    </svg>
  );

  if (variant === "tile" || variant === "inverted") {
    return (
      <span
        data-slot="brand-logo-tile"
        data-variant={variant}
        style={{ width: size, height: size }}
        className={cn(
          "inline-grid shrink-0 place-items-center rounded-[var(--r-lg)]",
          variant === "tile"
            ? "bg-[#0b0d12] shadow-[inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line-2)]"
            : "bg-fg",
          className,
        )}
      >
        {svg}
      </span>
    );
  }

  return svg;
}

export function BrandWordmark({
  size = 22,
  variant = "ember",
  className,
}: {
  size?: number;
  variant?: BrandLogoVariant;
  className?: string;
}) {
  return (
    <span
      data-slot="brand-wordmark"
      className={cn(
        "inline-flex items-center gap-2 font-semibold tracking-tight text-fg",
        className,
      )}
    >
      <BrandLogo size={size} variant={variant} />
      <span>AgentFlow</span>
    </span>
  );
}
