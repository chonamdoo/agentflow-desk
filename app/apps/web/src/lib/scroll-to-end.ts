const SHOW_DISTANCE_PX = 160;
const HIDE_DISTANCE_PX = 48;
const MIN_VIEWPORT_PX = 160;
const WAITING_CARD = '[data-part="ask"][data-state="waiting"]';

export function jumpToEnd(scroller: HTMLElement, scroll: (behavior: ScrollBehavior) => void) {
  if (window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) {
    scroll("auto");
    return;
  }
  const controller = new AbortController();
  const { signal } = controller;
  const stop = () => controller.abort();
  for (const input of ["wheel", "touchstart", "pointerdown", "keydown"]) {
    scroller.addEventListener(input, stop, { signal, passive: true });
  }
  scroller.addEventListener(
    "scrollend",
    () => {
      stop();
      scroll("auto");
    },
    { signal },
  );
  scroll("smooth");
}

export function observeScrollEnd({
  scroller,
  content,
  distanceToEnd,
  isFollowing,
  onChange,
}: {
  scroller: HTMLElement;
  content: HTMLElement;
  distanceToEnd: () => number;
  isFollowing: () => boolean;
  onChange: (visible: boolean) => void;
}): () => void {
  let visible = false;
  const watched = new Set<Element>();
  const onScreen = new Set<Element>();

  const update = (allowFollowingDistance = false) => {
    const distance = distanceToEnd();
    const far = visible ? distance > HIDE_DISTANCE_PX : distance >= SHOW_DISTANCE_PX;
    const next =
      far &&
      (allowFollowingDistance || !isFollowing()) &&
      onScreen.size === 0 &&
      scroller.clientHeight >= MIN_VIEWPORT_PX;
    if (next === visible) return;
    visible = next;
    onChange(next);
  };

  const onResize = () => {
    if (isFollowing()) {
      const distance = distanceToEnd();
      if (distance > 0) {
        scroller.scrollTop += distance;
      }
    }
    update(true);
  };

  const cards =
    typeof IntersectionObserver === "undefined"
      ? null
      : new IntersectionObserver(
          (entries) => {
            for (const entry of entries) {
              if (entry.isIntersecting) onScreen.add(entry.target);
              else onScreen.delete(entry.target);
            }
            update();
          },
          { root: scroller },
        );

  const syncCards = () => {
    const current = new Set(content.querySelectorAll(WAITING_CARD));
    for (const card of watched) {
      if (current.has(card)) continue;
      watched.delete(card);
      onScreen.delete(card);
      cards?.unobserve(card);
    }
    for (const card of current) {
      if (watched.has(card)) continue;
      watched.add(card);
      cards?.observe(card);
    }
    update();
  };

  const mutations = new MutationObserver(syncCards);
  mutations.observe(content, {
    childList: true,
    subtree: true,
    attributes: true,
    attributeFilter: ["data-part", "data-state"],
  });
  const sizes = new ResizeObserver(onResize);
  sizes.observe(scroller);
  sizes.observe(content);
  const onScroll = () => update();
  scroller.addEventListener("scroll", onScroll, { passive: true });
  syncCards();

  return () => {
    scroller.removeEventListener("scroll", onScroll);
    sizes.disconnect();
    mutations.disconnect();
    cards?.disconnect();
  };
}
