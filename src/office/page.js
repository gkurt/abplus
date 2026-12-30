// Runs in a world of its own, next to a page whose own scripts are off. The window calls `ab`, and hears of the place and
// the search through `tell`.
(() => {
    const root = document.documentElement;
    const main = document.querySelector('main');
    const slides = [...main.querySelectorAll('.slide')];
    const links = [...document.querySelectorAll('nav a')];
    let now = 0, zoom = 1, worn = [];
    const tell = () => webkit.messageHandlers.ab.postMessage([slides.length ? now + 1 : 0, finder.at + 1, finder.count]);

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

    const finder = search(main, '.b');
    const show = () => {
        const r = finder.now;
        if (!r) return;
        const slide = r.startContainer.parentElement.closest('.slide');
        if (slide && zoom <= 1) {
            if (slides[now] !== slide) go(slides.indexOf(slide));
        } else r.startContainer.parentElement.scrollIntoView({ block: 'center' });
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
        /// `colours` are CSS variables that take the place of those of the light or the dark page.
        dress(colours, dark) {
            root.classList.toggle('dark', dark);
            for (const name of worn) root.style.removeProperty(name);
            worn = Object.keys(colours);
            for (const name of worn) root.style.setProperty(name, colours[name]);
        },
        strip(on) {
            document.body.classList.toggle('strip', on);
            document.body.classList.toggle('no-strip', !on);
        },
        zoom(to) {
            zoom = to;
            root.style.setProperty('--zoom', to);
            go(now);
        },
        find(text, back, skip) {
            finder.find(text, back, slides[now], skip);
            show();
            tell();
        },
    };
    mark();
})();
