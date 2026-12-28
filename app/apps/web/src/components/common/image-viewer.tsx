import { createContext, type ReactNode, useContext, useRef, useState } from "react";
import { MediaLightbox, type MediaLightboxItem } from "@/components/ui/media-lightbox";
import { cn } from "@/lib/utils";

export interface ViewerImage {
  src: string;
  name: string;
  caption?: string;
  downloadName?: string;
}

interface GalleryContextValue {
  images: ViewerImage[];
  open: (index: number) => void;
  register: (index: number, el: HTMLButtonElement | null) => void;
}

const GalleryContext = createContext<GalleryContextValue | null>(null);

export function ImageGallery({ images, children }: { images: ViewerImage[]; children: ReactNode }) {
  const [open, setOpen] = useState(false);
  const [index, setIndex] = useState(0);
  const thumbnails = useRef(new Map<number, HTMLButtonElement>());
  const value: GalleryContextValue = {
    images,
    open: (i) => {
      setIndex(i);
      setOpen(true);
    },
    register: (i, el) => {
      if (el) thumbnails.current.set(i, el);
      else thumbnails.current.delete(i);
    },
  };
  const lightboxItems: MediaLightboxItem[] = images.map((img) => ({
    src: img.src,
    name: img.name,
    caption: img.caption,
    downloadName: img.downloadName,
    mediaKind: "image",
  }));
  const clamped = images.length > 0 ? Math.min(index, images.length - 1) : 0;
  return (
    <GalleryContext.Provider value={value}>
      {children}
      <MediaLightbox
        items={lightboxItems}
        index={clamped}
        open={open && images.length > 0}
        onIndexChange={setIndex}
        onOpenChange={setOpen}
        returnFocus={() => thumbnails.current.get(clamped)?.focus()}
      />
    </GalleryContext.Provider>
  );
}

export function ImageThumbnail({
  index,
  className,
  children,
}: {
  index: number;
  className?: string;
  children: ReactNode;
}) {
  const gallery = useContext(GalleryContext);
  if (!gallery) throw new Error("ImageThumbnail must be inside an ImageGallery");
  const image = gallery.images[index];
  return (
    <button
      type="button"
      ref={(el) => gallery.register(index, el)}
      aria-label={`View ${image?.name ?? "image"}`}
      title="View full screen"
      onClick={() => gallery.open(index)}
      className={cn(
        "cursor-zoom-in outline-none focus-visible:ring-3 focus-visible:ring-ring/50",
        className,
      )}
    >
      {children}
    </button>
  );
}
