const TrialFlow=(()=>{const exports={},require=()=>({cn:(...c)=>c.filter(Boolean).join(" ")})
"use strict";
Object.defineProperty(exports, "__esModule", { value: true });
exports.NaraFlow = NaraFlow;
const utils_1 = require("@/lib/utils");
function NaraFlow({ steps, editable = false, onEdit, className, }) {
    if (steps.length <= 1)
        return null;
    return (React.createElement("div", { "data-part": "flow", className: (0, utils_1.cn)("space-y-1", className) },
        editable && onEdit && (React.createElement("div", { className: "flex justify-end px-2" },
            React.createElement("button", { type: "button", onClick: onEdit, className: "nara-focus-inset rounded-[var(--r-sm)] px-2 py-0.5 text-[length:var(--t-2xs)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]" }, "\uACE0\uCE58\uAE30"))),
        React.createElement("ol", { className: "nara-flw" }, steps.map((step) => (React.createElement("li", { key: step.id, "data-state": step.state },
            React.createElement("i", { "aria-hidden": "true" }),
            React.createElement("span", { className: "min-w-0 flex-1 truncate text-[length:var(--t-ui)]" }, step.label),
            step.statusLabel && (React.createElement("span", { className: "shrink-0 text-[length:var(--t-3xs)] text-[var(--needs)]" }, step.statusLabel)),
            step.ownerBadge ? (React.createElement("span", { className: "inline-flex shrink-0 items-center gap-1 text-[length:var(--t-2xs)] text-[var(--fg3)]" }, step.ownerBadge)) : (React.createElement("em", { className: "shrink-0 text-[length:var(--t-2xs)] not-italic text-[var(--fg3)]" }, step.owner))))))));
}
return exports.NaraFlow})()
