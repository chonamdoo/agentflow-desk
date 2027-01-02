const NaraLayout = (() => {
  const minimum = {
    mac: [[400, 380]],
    web: [[500, 288]],
    phone: [[320, 480], [568, 320]],
  };
  const presets = [
    ["작은 창", ["400x380", "500x288", "500x400", "640x540", "680x313", "901x313", "920x450"]],
    ["데스크톱", ["520x680", "680x720", "760x640", "960x720", "1100x800", "1280x820", "1440x900", "1920x1080", "2560x1440"]],
    ["화면 분할 기준", ["859x720", "860x720", "1179x820", "1180x820"]],
    ["태블릿과 폴더블", ["344x882", "512x768", "720x840", "768x1024", "884x852", "1024x768"]],
    ["휴대폰 세로", ["320x480", "320x568", "360x640", "390x844"]],
    ["휴대폰 가로", ["568x320", "667x375", "844x390"]],
    ["키보드를 연 높이", ["360x360", "390x480", "667x200"]]
  ];
  const keyboard = new Set(presets.find(([name]) => name === "키보드를 연 높이")[1]);
  const surface = platform => ["phone","ios","android","mobileWeb"].includes(platform) ? "phone" : platform;
  function sizesFor(platform) {
    return presets.flatMap(([,sizes])=>sizes).filter(key=>support(platform,...key.split("x").map(Number))!=="outside");
  }
  function populate(select, requested) {
    const groups = presets.slice();
    if (/^[1-9][0-9]{2,3}x[1-9][0-9]{2,3}$/.test(requested) && !presets.some(([,sizes])=>sizes.includes(requested))) {
      const [width,height] = requested.split("x").map(Number);
      if (Object.keys(minimum).some(platform=>support(platform,width,height)!=="outside")) groups.push(["지정한 크기",[requested]]);
    }
    for (const [name,sizes] of groups) {
      const group = document.createElement("optgroup");
      group.label = name;
      for (const value of sizes) group.append(new Option(value.replace("x"," × "),value));
      select.append(group);
    }
  }
  function support(platform, width, height) {
    const kind = surface(platform);
    if (kind === "phone" && keyboard.has(width + "x" + height)) return "keyboard";
    return minimum[kind].some(([w, h]) => width >= w && height >= h) ? "supported" : "outside";
  }
  function panes(width, height, segments = []) {
    const compact = width < 600 || height < 480;
    const columns = compact || width < 860 ? 1 : width < 1180 ? 2 : 3;
    const [first, last] = [...segments].sort((a, b) => a.left - b.left || a.top - b.top);
    if (!last) return { compact, columns };
    const gutter = last.left - (first.left + first.width);
    if (gutter >= 0 && first.top === last.top && Math.min(first.width, last.width) >= 320 &&
        Math.min(first.height, last.height) >= 480) {
      return { compact: false, columns: 2, split: first.width, gutter };
    }
    const region = [first, last].sort((a, b) => b.width * b.height - a.width * a.height)[0];
    return { compact: true, columns: 1, region };
  }
  const segments = () => Array.from(window.viewport?.segments ?? window.visualViewport?.segments ?? []);
  function measure() {
    return panes(innerWidth, innerHeight, segments());
  }
  function listen(resize) {
    window.addEventListener("resize", resize);
    window.visualViewport?.addEventListener("resize", resize);
    return () => {
      window.removeEventListener("resize", resize);
      window.visualViewport?.removeEventListener("resize", resize);
    };
  }
  function watchSurface(platform) {
    const root = document.documentElement;
    if (platform) root.dataset.touch = platform;
    const resize = () => {
      const screens = segments();
      const { split, region } = panes(innerWidth, innerHeight, screens);
      const panel = split ? screens.find(screen => screen.left >= split) : region;
      if (!panel) {
        delete root.dataset.fold;
        for (const key of ["top","right","bottom","left","width","height"]) root.style.removeProperty("--pane-" + key);
        return;
      }
      const { left, top, width, height } = panel;
      root.dataset.fold = split ? "dual" : "single";
      const area = { top, left, width, height, right:innerWidth-left-width, bottom:innerHeight-top-height };
      for (const [key,value] of Object.entries(area)) root.style.setProperty("--pane-" + key, Math.max(0,value) + "px");
    };
    resize();
    return listen(resize);
  }
  function mobileSize(platform,width,height,view=panes(width,height)) {
    if (surface(platform)==="phone") return view.columns===1;
    return platform==="web" && view.columns===1 && view.compact;
  }
  function usePanes() {
    const [view, setView] = React.useState(measure);
    React.useLayoutEffect(() => listen(() => setView(measure())), []);
    return view;
  }
  function usePaneWidth() {
    const { split, gutter, region } = usePanes();
    if (split) return innerWidth - split - gutter;
    return region?.width ?? innerWidth;
  }
  function style({ split, gutter, region }) {
    if (region) return { left: region.left, top: region.top, width: region.width, height: region.height };
    if (split) return { "--list-size": split + "px", "--fold-gap": gutter + "px" };
  }
  return { minimum, support, sizesFor, populate, panes, measure, mobileSize, usePanes, usePaneWidth, watchSurface, style };
})();
