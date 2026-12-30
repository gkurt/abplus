// Finds text in a page and marks it. In front of the helpers that search.
const search = (main, skip) => {
    // Beyond this many matches, marking them all gets slow.
    const MOST = 10000;
    let blocks = null, matches = [], at = -1, needle = '';
    // Lower case with as many characters as before, so that places stay the same.
    const lower = (s) => {
        const l = s.toLowerCase();
        return (l.length === s.length ? l : [...s].map((c) => (c === 'İ' ? 'i' : c.toLowerCase().length === c.length ? c.toLowerCase() : c)).join('')).replace(/\s/g, ' ');
    };
    // HTML from the output of a notebook is in a tree of its own.
    const texts = function* (from) {
        const walk = document.createTreeWalker(from, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
        for (let t = walk.nextNode(); t; t = walk.nextNode()) {
            if (t.nodeType === Node.TEXT_NODE) yield t;
            else if (t.shadowRoot) yield* texts(t.shadowRoot);
        }
    };
    const read = () => {
        blocks = [];
        let last = null;
        for (const t of texts(main)) {
            const e = t.parentElement;
            if (e && (/^(style|script)$/.test(e.localName) || e.closest(skip))) continue;
            const p = e?.closest('p,.p,h1,h2,h3,h4,h5,h6,text,.box,pre,li,td,th,div') ?? main;
            if (p !== last) blocks.push({ text: '', nodes: [] });
            last = p;
            const b = blocks[blocks.length - 1];
            b.nodes.push([b.text.length, t]);
            b.text += t.data;
        }
        for (const b of blocks) b.text = lower(b.text);
    };
    const range = (b, from, to) => {
        const r = new Range();
        for (const [start, t] of b.nodes) {
            if (from >= start && from <= start + t.length) r.setStart(t, from - start);
            if (to > start && to <= start + t.length) { r.setEnd(t, to - start); break; }
        }
        return r;
    };
    return {
        get at() { return at; },
        get count() { return matches.length; },
        get now() { return matches[at]; },
        /// Goes to the next match, or for another text to the first one after the element `from`, or the one `skip` places later.
        find(text, back, from, skip = 0) {
            if (text !== needle) {
                needle = text;
                [matches, at] = [[], -1];
                CSS.highlights.clear();
                const want = lower(text);
                if (want && !blocks) read();
                for (const b of want ? blocks : []) {
                    for (let i = b.text.indexOf(want); i >= 0 && matches.length < MOST; i = b.text.indexOf(want, i + want.length)) matches.push(range(b, i, i + want.length));
                }
                CSS.highlights.set('found', new Highlight(...matches));
                if (matches.length) at = back ? matches.length - 1 : Math.max(0, matches.findIndex((r) => !from || !(from.compareDocumentPosition(r.startContainer) & Node.DOCUMENT_POSITION_PRECEDING)));
                at = Math.min(at + skip, matches.length - 1);
            } else if (matches.length) at = (at + (back ? matches.length - 1 : 1)) % matches.length;
            if (matches[at]) CSS.highlights.set('now', new Highlight(matches[at]));
        },
    };
};
