// Builds the page of the editor for formatted text from `source/` into `page/`: `bun src/rich/build.mjs`.
// The packages come from `source/bun.lock`. Commit both folders, as Cargo doesn't need Bun.
import { copyFileSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const here = import.meta.dirname;
const [source, page] = [join(here, 'source'), join(here, 'page')];
const install = Bun.spawnSync(['bun', 'install', '--frozen-lockfile', '--ignore-scripts'], { cwd: source, stdout: 'inherit', stderr: 'inherit' });
if (install.exitCode) process.exit(install.exitCode);

rmSync(page, { recursive: true, force: true });
mkdirSync(page);
const built = await Bun.build({ entrypoints: [join(source, 'main.ts')], outdir: page, naming: 'page.js', minify: true, target: 'browser', metafile: true });
if (!built.success) throw new AggregateError(built.logs, 'The page can’t be built');
copyFileSync(join(source, 'index.html'), join(page, 'index.html'));
copyFileSync(join(source, 'style.css'), join(page, 'page.css'));

/** The licence of every package that has a part in the page. */
const names = new Set(Object.keys(built.metafile.inputs).flatMap((path) => /node_modules\/((?:@[^/]+\/)?[^/]+)\//.exec(path)?.[1] ?? []));
const licences = [...names].sort().map((name) => {
  const folder = join(source, 'node_modules', name);
  const about = JSON.parse(readFileSync(join(folder, 'package.json'), 'utf8'));
  const text = readdirSync(folder).find((file) => /^licen[cs]e/i.test(file));
  return `${about.name} ${about.version}\n\n${text ? readFileSync(join(folder, text), 'utf8').trim() : about.license}`;
});
writeFileSync(join(page, 'LICENSES.txt'), `${licences.join(`\n\n${'-'.repeat(80)}\n\n`)}\n`);
