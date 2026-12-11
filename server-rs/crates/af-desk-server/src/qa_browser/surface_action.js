((snapshotId, index, action) => {
    const surface = globalThis.qaSurface;
    const el = surface?.elements[index];
    if (surface?.snapshotId !== snapshotId || !el?.isConnected) throw new Error("stale observation");
    if (!el.checkVisibility({checkOpacity: true, checkVisibilityCSS: true}) ||
        el.matches(':disabled,[aria-disabled="true"]') || el.closest('[hidden],[aria-hidden="true"]')) return false;
    if (action.action !== 'tap' && (el.type === 'password' ||
        ['current-password','new-password','one-time-code'].includes(el.autocomplete))) return false;
    switch (action.action) {
        case 'tap':
            el.focus();
            el.click();
            return true;
        case 'fill':
        case 'select': {
            const select = action.action === 'select';
            if (!select && el instanceof HTMLInputElement && !['text','email','search','tel','url','number'].includes(el.type)) return false;
            if (select ? !(el instanceof HTMLSelectElement) :
                !(el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) || el.readOnly) return false;
            el.focus();
            const prototype = select ? HTMLSelectElement.prototype :
                el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
            Object.getOwnPropertyDescriptor(prototype, 'value').set.call(el, action.value);
            if (el.value !== action.value) return false;
            el.dispatchEvent(new Event('input', {bubbles: true}));
            el.dispatchEvent(new Event('change', {bubbles: true}));
            return true;
        }
        case 'press':
            el.focus();
            return document.activeElement === el;
        default:
            return false;
    }
})
