import { cn } from "cn";
import type * as React from "react";

export type BrandLogoVariant = "ember" | "mono" | "inverted" | "tile";

export interface BrandLogoProps
  extends Omit<React.ImgHTMLAttributes<HTMLImageElement>, "alt" | "src" | "children"> {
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
  return (
    <span
      data-slot="brand-mark"
      style={className ? undefined : { width: size, height: size }}
      className={cn("nara-brand-mark relative inline-block shrink-0", className)}
    >
      <img
        src="/favicon.svg"
        alt={label ?? ""}
        aria-hidden={label === undefined ? true : undefined}
        width={size}
        height={size}
        draggable={false}
        data-slot="brand-logo"
        data-variant={variant}
        className={cn("block size-full", className)}
        {...props}
      />
    </span>
  );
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
      <span>Nara</span>
    </span>
  );
}
