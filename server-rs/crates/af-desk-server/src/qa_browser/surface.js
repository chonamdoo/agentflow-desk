(async snapshotId => {
    if (!['http:', 'https:'].includes(location.protocol)) throw new Error('surface requires HTTP');
    const response = await fetch(location.href, {method: 'HEAD', cache: 'no-store', signal: AbortSignal.timeout(4000)});
    if (!response.ok && response.status !== 405) return {pageStatus: response.status};
    const secrets = [];
    const elements = [];
    const nodes = [];
    for (const el of document.querySelectorAll('button,input,textarea,select,option,a[href],[data-testid],[role],h1,h2,h3,h4,h5,h6')) {
        const secure = el.type === 'password' || ['current-password','new-password','one-time-code'].includes(el.autocomplete);
        if (secure && el.value) secrets.push(el.value);
        if (el.closest('[hidden],[aria-hidden="true"]') || el.type === 'hidden' || !el.checkVisibility({checkOpacity: true, checkVisibilityCSS: true})) continue;
        const tag = el.localName;
        const kind = el.getAttribute('role') || ({
            button: 'button', textarea: 'textbox', select: 'combobox', option: 'option', a: 'link',
            input: ({checkbox:'checkbox', radio:'radio', search:'searchbox', submit:'button', reset:'button', button:'button'})[el.type] || 'textbox'
        })[tag] || (/^h[1-6]$/.test(tag) ? 'heading' : 'generic');
        const text = (el.innerText || '').trim().replace(/\s+/g, ' ');
        const parent = el.parentElement?.closest('[data-testid],[id]');
        const node = {
            surface: 'web', kind, testId: el.dataset.testid || '', text,
            label: el.getAttribute('aria-label') || Array.from(el.labels || [], label => label.innerText.trim()).join(' ') || text,
            placeholder: el.getAttribute('placeholder') || '', value: el.value || '',
            secure,
            disabled: el.matches(':disabled,[aria-disabled="true"]'), focused: document.activeElement === el,
            selected: el.selected === true || el.getAttribute('aria-selected') === 'true',
            checked: el.hasAttribute('aria-checked') ? el.getAttribute('aria-checked') === 'true' :
                ['checkbox','radio'].includes(kind) ? el.checked === true : null,
            container: parent?.dataset.testid || parent?.id || null
        };
        nodes.push(node);
        elements.push(el);
        if (nodes.length > 5000) return {overBudget: true};
    }
    globalThis.qaSurface = {snapshotId, elements};
    return {nodes,secrets};
})
