import { BrandLogo } from "@/components/ui/brand-logo";

export function Logo({
  className,
  small = false,
  size,
  tile = false,
}: {
  className?: string;
  small?: boolean;
  size?: number;
  tile?: boolean;
}) {
  return (
    <BrandLogo
      size={size ?? (small ? 16 : 24)}
      variant={tile ? "tile" : "ember"}
      className={className}
    />
  );
}
