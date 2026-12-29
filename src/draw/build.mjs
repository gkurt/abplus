// Builds the image editor's page from `source/` into this folder: `bun src/draw/build.mjs`.
// It needs a checkout of drawzee with its packages installed and `dist/` built. DRAWZEE says where.
import { copyFileSync, existsSync, readdirSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import { pathToFileURL } from 'node:url';

const here = import.meta.dirname;
const drawzee = process.env.DRAWZEE ?? join(homedir(), 'Work/Self/drawzee');
const shadcn = join(drawzee, 'examples/shadcn');
if (!existsSync(join(drawzee, 'dist/dom.js'))) throw new Error(`There is no built drawzee in ${drawzee}`);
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
  // The app hands the renderer over as a file, so the copy that drawzee has in its script is left out.
  plugins: [
    { name: 'no-inline-ink', enforce: 'pre', load: (id) => (/drawzee_web_inline/.test(id) ? 'export default "";' : null) },
    {
      name: 'drawzee-registry',
      enforce: 'pre',
      transform: (code, id) => (id.endsWith('/source/style.css') ? code.replace('@drawzee/registry', join(drawzee, 'registry/drawzee')) : null),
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
      { find: '@/components/drawzee', replacement: join(drawzee, 'registry/drawzee') },
      { find: '@/lib', replacement: join(shadcn, 'src/lib') },
      { find: /^tailwindcss$/, replacement: join(shadcn, 'node_modules/tailwindcss/index.css') },
      ...['react-dom', 'react', '@base-ui/react', 'lucide-react', 'clsx', 'tailwind-merge'].map((name) => ({
        find: new RegExp(`^${name}(?=/|$)`),
        replacement: join(shadcn, 'node_modules', name),
      })),
      { find: /^drawzee$/, replacement: join(drawzee, 'dist/index.js') },
      { find: /^drawzee\/react$/, replacement: join(drawzee, 'dist/react/index.js') },
      { find: /^drawzee\/(.+)$/, replacement: join(drawzee, 'dist/$1.js') },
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
copyFileSync(join(drawzee, 'dist/drawzee_web_bg.wasm'), join(out, 'ink.wasm'));
copyFileSync(join(drawzee, 'crates/draw/fonts/PatrickHand-Regular.woff2'), join(out, 'hand.woff2'));
const more = [
  ['The renderer of drawzee', readFileSync(join(drawzee, 'THIRD-PARTY-LICENSES.md'), 'utf8')],
  ['Patrick Hand, the font', readFileSync(join(drawzee, 'crates/draw/fonts/OFL.txt'), 'utf8')],
].map(([name, text]) => `${name}\n\n${text.trim()}`);
const all = [...[...licences].sort(([a], [b]) => a.localeCompare(b)).map(([, text]) => text), ...more];
writeFileSync(join(out, 'LICENSES.txt'), `${all.join(`\n\n${'-'.repeat(80)}\n\n`)}\n`);
