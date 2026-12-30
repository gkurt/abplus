// Runs beside each chapter, in a world of its own. `SPINE` has the addresses of all chapters and `FIXED` says whether the
// book's pages have a set size; both come before this. Tells the place, the match in view and how many there are.
(() => {
    const key = (u) => {
        u = u.split('#')[0];
        try { u = decodeURIComponent(u); } catch {}
        return u.normalize();
    };
    const spine = SPINE.map(key);
    const here = Math.max(0, spine.indexOf(key(location.href)));
    const root = document.documentElement;
    const main = document.body ?? root;
    const upright = !getComputedStyle(main).writingMode.startsWith('vertical');
    const finder = search(main, '.ab-none');
    const room = () => root.scrollHeight - innerHeight;
    // The chapter in thousands, and how much of it is above.
    const tell = () => webkit.messageHandlers.ab.postMessage(
        [here * 1000 + (room() > 1 ? Math.min(999, Math.max(0, Math.round((scrollY / room()) * 999))) : 0), finder.at + 1, finder.count]);

    const open = (url) => location.replace(url);
    const step = (by) => {
        const to = SPINE[here + by];
        if (to) open(to);
        return !!to;
    };

    const sheet = new CSSStyleSheet(), theme = new CSSStyleSheet();
    let css = '::highlight(found) { background: #ffe066; color: #000; } ::highlight(now) { background: #ff9f2e; color: #000; }';
    if (!FIXED) {
        css += `:where(html) { font-family: "New York", ui-serif, Georgia, serif; line-height: 1.55; }
            html { -webkit-text-size-adjust: none; } img, svg, video { max-width: 100% !important; }
            :where(img) { height: auto; } pre { white-space: pre-wrap; }`;
        // Lines longer than this are hard to follow.
        if (upright) css += 'html { padding: 0 !important; margin: 0 !important; } body { box-sizing: border-box !important; max-width: 44em !important; margin: 0 auto !important; padding: 48px 36px 32px !important; overflow-wrap: break-word; }';
    }
    sheet.replaceSync(css);
    document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet, theme];

    if (FIXED) {
        const said = document.querySelector('meta[name=viewport]')?.getAttribute('content') ?? '';
        const box = document.querySelector('svg')?.viewBox?.baseVal;
        const of = (name) => parseFloat(said.match(new RegExp(name + '\\s*=\\s*([\\d.]+)'))?.[1]);
        const [w, h] = [of('width') || box?.width || 0, of('height') || box?.height || 0];
        if (w && h) {
            main.style.cssText += `;position:relative;width:${w}px;height:${h}px;margin:0 auto;overflow:hidden;background-color:#fff`;
            const fit = () => { root.style.zoom = Math.min(innerWidth / w, innerHeight / h); };
            fit();
            addEventListener('resize', fit);
        }
    } else if (SPINE[here + 1] && upright && document.body) {
        const end = document.createElement('div');
        end.className = 'ab-none';
        end.style.cssText = 'all:initial;display:block;margin:56px 0 24px;text-align:center';
        const button = document.createElement('button');
        button.textContent = 'Next chapter';
        button.style.cssText = 'font:13px -apple-system, system-ui, sans-serif;padding:7px 16px;border-radius:7px;border:1px solid #8886;background:none;color:#7b7b84';
        button.addEventListener('click', () => step(1));
        end.attachShadow({ mode: 'closed' }).append(button);
        main.append(end);
    }

    let waits = 0;
    addEventListener('scroll', () => {
        if (!waits) waits = setTimeout(() => { waits = 0; tell(); }, 200);
    }, { passive: true });
    addEventListener('keydown', (e) => {
        if (e.metaKey || e.ctrlKey || e.altKey) return;
        if (ab.key(e.key, e.shiftKey)) e.preventDefault();
    });

    globalThis.ab = {
        open, step,
        place: (part) => { scrollTo(0, room() * part); tell(); },
        /// Whether the key did something. In a book that runs from right to left, so do its keys.
        key(name, shift) {
            const by = { ArrowRight: BACKWARDS ? -1 : 1, ArrowLeft: BACKWARDS ? 1 : -1 }[name];
            if (by) return step(by);
            const [top, bottom] = [scrollY <= 1, scrollY >= room() - 1];
            if (bottom && (name === 'PageDown' || (name === ' ' && !shift))) return step(1);
            if (top && (name === 'PageUp' || (name === ' ' && shift))) return step(-1);
            const lines = { ArrowDown: 60, ArrowUp: -60, PageDown: innerHeight * 0.9, PageUp: innerHeight * -0.9, ' ': innerHeight * (shift ? -0.9 : 0.9) }[name];
            if (lines) scrollBy({ top: lines, behavior: Math.abs(lines) > 100 ? 'smooth' : 'auto' });
            else if (name === 'Home') scrollTo(0, 0);
            else if (name === 'End') scrollTo(0, room());
            else return false;
            return true;
        },
        /// `colours` are CSS variables of a theme. The light and the dark one have none, and theirs are here.
        dress(colours, dark) {
            const of = (name, other) => colours[`--${name}`] ?? other;
            const back = of('back', dark ? '#1b1b1d' : '#ffffff'), desk = of('desk', dark ? back : '#e8e8ea');
            theme.replaceSync(FIXED ? `html { background: ${desk} !important; }`
                : !dark && !colours['--back'] ? `:where(html) { background: ${back}; } :root { color-scheme: light; }`
                // A book's own colours were chosen for white, and are also right on a pale page.
                : !dark ? `:root { color-scheme: light; } html, body { background: ${back} !important; } :where(html) { color: ${of('ink')}; } :where(a[href]) { color: ${of('mark')}; }`
                : `:root { color-scheme: dark; } html, body { background: ${back} !important; color: ${of('ink', '#d8d8dc')} !important; }
                   body :not(img, svg, svg *, video, math) { color: inherit !important; background-color: transparent !important; border-color: ${of('line', '#fff3')} !important; }
                   body a[href] { color: ${of('mark', '#6aa6ff')} !important; } ::highlight(found), ::highlight(now) { color: #000 !important; }`);
        },
        find(text, back, skip) {
            finder.find(text, back, null, skip);
            finder.now?.startContainer.parentElement.scrollIntoView({ block: 'center' });
            tell();
        },
    };
    tell();
})();
