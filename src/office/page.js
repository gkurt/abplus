// Runs in a world of its own, next to a page whose own scripts are off. The window calls `ab`, and hears of the place and
// the search through `tell`.
(() => {
    const root = document.documentElement;
    const main = document.querySelector('main');
    const slides = [...main.querySelectorAll('.slide')];
    const links = [...document.querySelectorAll('nav a')];
    // Beyond this many matches, marking them all gets slow.
    const MOST = 10000;
    let now = 0, zoom = 1, matches = [], at = -1, needle = '';
    const tell = () => webkit.messageHandlers.ab.postMessage([slides.length ? now + 1 : 0, at + 1, matches.length]);

    const mark = () => {
        for (const [i, a] of links.entries()) a.classList.toggle('on', i === now);
        links[now]?.scrollIntoView({ block: 'nearest' });
        tell();
    };
    const go = (n) => {
        if (!slides.length) return;
        now = Math.max(0, Math.min(slides.length - 1, n));
        const s = slides[now];
        main.scrollTo({ top: s.offsetTop - Math.max(8, (main.clientHeight - s.offsetHeight) / 2) });
        mark();
    };
    if (slides.length) {
        main.addEventListener('scroll', () => {
            const middle = main.scrollTop + main.clientHeight / 2;
            let low = 0, high = slides.length - 1;
            while (low < high) {
                const half = (low + high + 1) >> 1;
                if (slides[half].offsetTop - 10 <= middle) low = half; else high = half - 1;
            }
            if (low !== now) { now = low; mark(); }
        }, { passive: true });
        new ResizeObserver(() => go(now)).observe(main);
        // The small slides are copies, made when they come into view.
        const seen = new IntersectionObserver((all) => {
            for (const e of all) {
                if (!e.isIntersecting) continue;
                seen.unobserve(e.target);
                const small = e.target.querySelector('.slide');
                small.append(slides[links.indexOf(e.target)].firstElementChild.cloneNode(true));
                for (const a of small.querySelectorAll('a')) a.removeAttribute('href');
            }
        }, { root: document.querySelector('nav'), rootMargin: '300px' });
        for (const a of links) seen.observe(a);
        addEventListener('keydown', (e) => {
            if (e.metaKey || e.ctrlKey || e.altKey) return;
            if (ab.key(e.key, e.shiftKey)) e.preventDefault();
        });
    }
    addEventListener('click', (e) => {
        const a = e.target.closest?.('a[href^="#"]');
        if (!a) return;
        const to = document.getElementById(a.getAttribute('href').slice(1));
        if (!to) return;
        e.preventDefault();
        if (slides.length) go(slides.indexOf(to)); else to.scrollIntoView();
    });

    // Lower case with as many characters as before, so that places stay the same.
    const lower = (s) => {
        const l = s.toLowerCase();
        return l.length === s.length ? l : [...s].map((c) => (c === 'İ' ? 'i' : c.toLowerCase().length === c.length ? c.toLowerCase() : c)).join('');
    };
    let blocks = null;
    const read = () => {
        blocks = [];
        let last = null;
        // HTML from an output is in a tree of its own.
        const texts = function* (from) {
            const walk = document.createTreeWalker(from, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
            for (let t = walk.nextNode(); t; t = walk.nextNode()) {
                if (t.nodeType === Node.TEXT_NODE) yield t;
                else if (t.shadowRoot) yield* texts(t.shadowRoot);
            }
        };
        for (const t of texts(main)) {
            if (t.parentElement?.localName === 'style') continue;
            if (t.parentElement?.closest('.b')) continue;
            const p = t.parentElement?.closest('p,.p,h1,h2,h3,h4,h5,h6,text,.box,pre,li,td,th') ?? main;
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
    const show = () => {
        const r = matches[at];
        if (!r) return;
        const slide = r.startContainer.parentElement.closest('.slide');
        if (slide && zoom <= 1) {
            if (slides[now] !== slide) go(slides.indexOf(slide));
        } else r.startContainer.parentElement.scrollIntoView({ block: 'center' });
        CSS.highlights.set('now', new Highlight(r));
    };

    globalThis.ab = {
        go: (n) => go(n),
        step: (by) => go(now + by),
        /// Whether the key moved to another slide.
        key(name, shift) {
            const by = { ArrowRight: 1, ArrowLeft: -1, PageDown: 1, PageUp: -1, ' ': shift ? -1 : 1, ArrowDown: zoom > 1 ? 0 : 1, ArrowUp: zoom > 1 ? 0 : -1 }[name];
            if (name === 'Home') go(0); else if (name === 'End') go(slides.length - 1); else if (by) go(now + by); else return false;
            return true;
        },
        dark: (on) => root.classList.toggle('dark', on),
        strip(on) {
            document.body.classList.toggle('strip', on);
            document.body.classList.toggle('no-strip', !on);
        },
        zoom(to) {
            zoom = to;
            root.style.setProperty('--zoom', to);
            go(now);
        },
        find(text, back) {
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
                const from = slides.length ? slides[now] : null;
                at = !matches.length ? -1 : Math.max(0, matches.findIndex((r) => !from || !(from.compareDocumentPosition(r.startContainer) & Node.DOCUMENT_POSITION_PRECEDING)));
            } else if (matches.length) at = (at + (back ? matches.length - 1 : 1)) % matches.length;
            show();
            tell();
        },
    };
    mark();
})();
