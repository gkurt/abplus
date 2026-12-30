// Builds the image editor's page from `source/` into this folder: `bun src/draw/build.mjs`.
// It needs a checkout of drawz with its packages installed and `dist/` built. DRAWZ says where.
import { copyFileSync, existsSync, readdirSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import { pathToFileURL } from 'node:url';

const here = import.meta.dirname;
const drawz = process.env.DRAWZ ?? join(homedir(), 'Work/Self/drawz');
const shadcn = join(drawz, 'examples/shadcn');
if (!existsSync(join(drawz, 'dist/dom.js'))) throw new Error(`There is no built drawz in ${drawz}`);
const load = async (name) => import(pathToFileURL(Bun.resolveSync(name, shadcn)).href);
const [{ build }, { default: react }, { default: tailwind }] = await Promise.all(['vite', '@vitejs/plugin-react', '@tailwindcss/vite'].map(load));

/** The licence of every package that has a part in the page, by the package's name. */
const licences = new Map();
function note(file) {
  let folder = dirname(file.split('?')[0]);
  while (folder !== '/' && !existsSync(join(folder, 'package.json'))) folder = dirname(folder);
  const about = folder === '/' ? {} : JSON.parse(readFileSync(join(folder, 'package.json'), 'utf8'));
  if (!about.name) return folder !== '/' && note(folder);
  if (licences.has(about.name) || about.private) return;
  const text = readdirSync(folder).find((name) => /^licen[cs]e/i.test(name));
  licences.set(about.name, `${about.name} ${about.version}\n\n${text ? readFileSync(join(folder, text), 'utf8').trim() : about.license}`);
}

const out = join(here, 'page');
await build({
  root: join(here, 'source'),
  configFile: false,
  // The app hands the renderer over as a file, so the copy that drawz has in its script is left out.
  plugins: [
    { name: 'no-inline-ink', enforce: 'pre', load: (id) => (/drawz_web_inline/.test(id) ? 'export default "";' : null) },
    {
      name: 'drawz-registry',
      enforce: 'pre',
      transform: (code, id) => (id.endsWith('/source/style.css') ? code.replace('@drawz/registry', join(drawz, 'registry/drawz')) : null),
    },
    {
      name: 'licences',
      generateBundle() {
        for (const id of this.getModuleIds()) if (id.startsWith('/') && existsSync(id.split('?')[0])) note(realpathSync(id.split('?')[0]));
      },
    },
    react(),
    tailwind(),
  ],
  resolve: {
    alias: [
      { find: '@/components/drawz', replacement: join(drawz, 'registry/drawz') },
      { find: '@/lib', replacement: join(shadcn, 'src/lib') },
      { find: /^tailwindcss$/, replacement: join(shadcn, 'node_modules/tailwindcss/index.css') },
      ...['react-dom', 'react', '@base-ui/react', 'lucide-react', 'clsx', 'tailwind-merge'].map((name) => ({
        find: new RegExp(`^${name}(?=/|$)`),
        replacement: join(shadcn, 'node_modules', name),
      })),
      { find: /^drawz$/, replacement: join(drawz, 'dist/index.js') },
      { find: /^drawz\/react$/, replacement: join(drawz, 'dist/react/index.js') },
      { find: /^drawz\/(.+)$/, replacement: join(drawz, 'dist/$1.js') },
    ],
    dedupe: ['react', 'react-dom', '@base-ui/react', 'lucide-react'],
  },
  build: {
    outDir: out,
    chunkSizeWarningLimit: 1000,
    reportCompressedSize: false,
    emptyOutDir: true,
    target: 'safari18',
    modulePreload: false,
    rollupOptions: {
      external: ['/hand.woff2'],
      output: { codeSplitting: false, entryFileNames: 'page.js', assetFileNames: 'page.[ext]' },
    },
  },
});
copyFileSync(join(drawz, 'dist/drawz_web_bg.wasm'), join(out, 'ink.wasm'));
copyFileSync(join(drawz, 'crates/draw/fonts/PatrickHand-Regular.woff2'), join(out, 'hand.woff2'));
const more = [
  ['The renderer of drawz', readFileSync(join(drawz, 'THIRD-PARTY-LICENSES.md'), 'utf8')],
  ['Patrick Hand, the font', readFileSync(join(drawz, 'crates/draw/fonts/OFL.txt'), 'utf8')],
].map(([name, text]) => `${name}\n\n${text.trim()}`);
const all = [...[...licences].sort(([a], [b]) => a.localeCompare(b)).map(([, text]) => text), ...more];
writeFileSync(join(out, 'LICENSES.txt'), `${all.join(`\n\n${'-'.repeat(80)}\n\n`)}\n`);

// What the app's own bar has to agree with. A test compares them.
const { COLORS, DEFAULT_BINDINGS, DEFAULT_STYLE, fontSizeFor, SIZE_MAX, SIZE_MIN } = await import(pathToFileURL(join(drawz, 'dist/index.js')).href);
const facts = [
  ['colours', ...COLORS],
  ['sizes', SIZE_MIN, SIZE_MAX, DEFAULT_STYLE.size],
  ['letters', fontSizeFor('text', 1)],
  ...Object.entries(DEFAULT_BINDINGS).flatMap(([action, keys]) => (action.startsWith('tool.') ? [['tool', action.slice(5), ...keys]] : [])),
];
writeFileSync(join(here, 'tools.txt'), `${facts.map((f) => f.join('\t')).join('\n')}\n`);
