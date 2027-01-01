const SHOW_DISTANCE_PX = 160;
const HIDE_DISTANCE_PX = 48;
const MIN_VIEWPORT_PX = 160;
const BUTTON_ROW_REM = 3.5;
const DEFAULT_ROOT_FONT_PX = 16;
const WAITING_CARD = '[data-part="ask"][data-state="waiting"]';

export function jumpToEnd(scroller: HTMLElement, scroll: (behavior: ScrollBehavior) => void) {
  if (window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) {
    scroll("auto");
    return;
  }
  const controller = new AbortController();
  const { signal } = controller;
  const stop = () => controller.abort();
  let lastTop = scroller.scrollTop;
  for (const input of ["wheel", "touchstart", "pointerdown", "keydown"]) {
    scroller.addEventListener(input, stop, { signal, passive: true });
  }
  scroller.addEventListener(
    "scroll",
    () => {
      const current = scroller.scrollTop;
      if (current < lastTop - 1) {
        stop();
        return;
      }
      if (current > lastTop) {
        lastTop = current;
      }
    },
    { signal, passive: true },
  );
  scroller.addEventListener(
    "scrollend",
    () => {
      stop();
      if (scroller.scrollTop >= lastTop - 1) {
        scroll("auto");
      }
    },
    { signal },
  );
  scroll("smooth");
}

function buttonRowHeight(): number {
  const rootFont = Number.parseFloat(getComputedStyle(document.documentElement).fontSize);
  return BUTTON_ROW_REM * (rootFont || DEFAULT_ROOT_FONT_PX);
}

export function observeScrollEnd({
  scroller,
  content,
  distanceToEnd,
  isFollowing,
  hasNewResponse,
  onChange,
}: {
  scroller: HTMLElement;
  content: HTMLElement;
  distanceToEnd: () => number;
  isFollowing: () => boolean;
  hasNewResponse?: () => boolean;
  onChange: (visible: boolean) => void;
}): () => void {
  let visible = false;
  let allowFollowingWhileFar = false;
  const watched = new Set<Element>();
  const onScreen = new Set<Element>();

  const update = (allowFollowingDistance = false) => {
    const distance = distanceToEnd();
    const following = isFollowing();
    const hasNew = Boolean(hasNewResponse?.());
    if (!following || distance <= HIDE_DISTANCE_PX) {
      allowFollowingWhileFar = false;
    } else if (allowFollowingDistance && (visible || distance >= SHOW_DISTANCE_PX)) {
      allowFollowingWhileFar = true;
    }
    const far =
      visible || hasNew ? distance > HIDE_DISTANCE_PX : distance >= SHOW_DISTANCE_PX;
    const buttonRow = buttonRowHeight();
    const roomToShow = Math.max(MIN_VIEWPORT_PX, buttonRow + HIDE_DISTANCE_PX);
    const minHeight = visible ? roomToShow - buttonRow : roomToShow;
    const next =
      far &&
      (allowFollowingWhileFar || !following) &&
      onScreen.size === 0 &&
      scroller.clientHeight >= minHeight;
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
