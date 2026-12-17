import { copyFile, cp, mkdir, readFile, rm, writeFile } from 'node:fs/promises';
import { initialState, project, rows } from '../sample.js';

const pages = [
  {
    name: 'index',
    title: 'Sweep — Where did my disk space go?',
    description: 'Explore a sample project, inspect build artifacts and see where your disk space went. Sweep is a terminal storage explorer for Apple silicon Macs.',
  },
  {
    name: '404',
    title: 'Page not found — Sweep',
    description: 'Return to Sweep, the terminal storage explorer for Apple silicon Macs.',
  },
];

export function basePath(value = '/sweep/') {
  if (!/^\/(?:[\w-]+\/)*$/.test(value)) {
    throw new Error('BASE_PATH must be / or a path such as /sweep/ with leading and trailing slashes.');
  }
  return value;
}

export async function build(out, base) {
  const layout = await readFile('layout.html', 'utf8');
  await rm(out, { recursive: true, force: true });
  await mkdir(out + '/fonts', { recursive: true });
  await cp('assets', out + '/assets', { recursive: true });
  for (const file of ['styles.css', 'site.js', 'explorer.js', 'sample.js', 'LICENSE']) {
    await copyFile(file, out + '/' + file);
  }
  for (const font of ['figtree', 'montserrat', 'noto-sans-mono']) {
    const source = 'node_modules/@fontsource-variable/' + font;
    await copyFile(source + '/files/' + font + '-latin-wght-normal.woff2', out + '/fonts/' + font + '.woff2');
    await copyFile(source + '/LICENSE', out + '/fonts/' + font + '-LICENSE.txt');
  }

  for (const page of pages) {
    const file = page.name + '.html';
    const content = await readFile(file, 'utf8');
    const html = layout.replace('{{content}}', content.trim())
      .replace('{{title}}', page.title)
      .replace('{{description}}', page.description)
      .replace('{{rows}}', rows(initialState()))
      .replace('{{path}}', project.name)
      .replaceAll('{{base}}', base);
    await writeFile(out + '/' + file, html);
  }
}

if (import.meta.main) {
  const base = basePath(process.env.BASE_PATH);
  await build('dist', base);
  console.log('Built dist/ for ' + base);
}
