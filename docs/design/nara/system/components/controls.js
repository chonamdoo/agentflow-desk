const NaraControls = (() => {
  const active = value => value === true || value === "true";
  const states = ({ disabled, readOnly, checked, ...props }) => {
    if (disabled || active(props["aria-disabled"])) return "disabled";
    if (active(props["aria-busy"])) return "busy";
    if (active(props["aria-invalid"])) return "invalid";
    if (readOnly) return "read-only";
    if (active(props["aria-expanded"])) return "expanded";
    if (checked || active(props["aria-checked"]) || active(props["aria-selected"]) || active(props["aria-pressed"])) return "selected";
    return "idle";
  };
  const fitted = new Set(["button", "primary", "tab", "option", "menuitem", "select", "search", "field"]);
  const leaf = children => React.Children.toArray(children).every(item =>
    typeof item !== "object" || !["div", "img", "p", "section", "article", "ul", "dl", "small", "figure"].includes(item.type));
  function sizeProps(tag, family, props) {
    const { style, className, children, type } = props;
    if (tag === "input" && ["checkbox", "radio"].includes(family)) {
      if (!style) return { "data-fit": "mark" };
      const { width, height, minWidth, minHeight, ...rest } = style;
      return { "data-fit": "mark", style: rest };
    }
    if (tag === "label" && style?.minHeight) {
      const base = typeof style.minHeight === "number" ? style.minHeight+"px" : style.minHeight;
      return {style:{...style,minHeight:"max(var(--control-hit,var(--sz-button-min)), "+base+")"}};
    }
    if (!fitted.has(family) || (tag === "input" && type && !["text","search","number","email","url","password","tel"].includes(type))) return {};
    if (tag === "button" && (className && family === "button" || !leaf(children))) return {};
    const base = tag === "button" ? "var(--sz-button-min)" : "var(--sz-input-min)";
    const cap = tag === "button" ? "var(--sz-button-max)" : "var(--sz-input-max)";
    const result = { "data-fit": tag === "button" ? "action" : "entry" };
    if (!style) return result;
    const { minHeight, height, ...rest } = style;
    const target = typeof height === "number" ? height : minHeight;
    if (typeof height !== "number" && height) rest.height = height;
    if (typeof target === "number") rest["--control-height"] = "clamp(" + base + ", " + target + "px, " + cap + ")";
    result.style = rest;
    return result;
  }
  const create = (tag, family) => React.forwardRef(function Control(props, ref) {
    const type = typeof family === "function" ? family(props) : family;
    return React.createElement(tag, {
      "data-control": type, "data-control-state": states(props), ...props, ...sizeProps(tag, type, props), ref,
    });
  });
  function button({ role, className = "", "data-part": part }) {
    if (part === "media-preview") return part;
    if (role === "switch") return "switch";
    if (role === "tab" || role === "menuitem" || role === "option") return role;
    const classes = String(className).split(" ");
    if (classes.includes("icon")) return "icon-button";
    if (classes.includes("row")) return "row";
    if (classes.includes("primary")) return "primary";
    if (classes.includes("textAction")) return "text-action";
    return "button";
  }
  const field = ({ type = "text" }) => type === "checkbox" || type === "radio" || type === "search" ? type : "field";
  return {
    Button: create("button", button),
    Input: create("input", field),
    Multiline: create("textarea", "multiline"),
    Select: create("select", "select"),
    Label: create("label", "label"),
    Option: create("option", "option"),
    Dialog: create("dialog", "dialog"),
    Progress: create("progress", "progress"),
    DialogPanel: create("div", "dialog"),
    Sheet: create("section", "sheet"),
    Form: create("form", "form"),
  };
})();
