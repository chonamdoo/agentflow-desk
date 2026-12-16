import { BrandLogo } from "@/components/ui/brand-logo";

export function Logo({
  className,
  small = false,
  tile = false,
}: {
  className?: string;
  small?: boolean;
  tile?: boolean;
}) {
  return (
    <BrandLogo size={small ? 16 : 24} variant={tile ? "tile" : "ember"} className={className} />
  );
}
