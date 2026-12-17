import { cp, mkdir, readFile, rm, writeFile } from 'node:fs/promises';

const defaultBase = '/sweep/';
export const files = ['index.html', '404.html', 'styles.css', 'site.js', 'explorer.js', 'sample.js', 'LICENSE'];
export const directories = ['assets', 'fonts'];

export function basePath(value = defaultBase) {
  if (!/^\/(?:[\w-]+\/)*$/.test(value)) {
    throw new Error('BASE_PATH must be / or a path such as /sweep/ with leading and trailing slashes.');
  }
  return value;
}

export async function build(out, base = defaultBase) {
  await rm(out, { recursive: true, force: true });
  await mkdir(out, { recursive: true });
  for (const path of [...files, ...directories]) {
    await cp(path, out + '/' + path, { recursive: true });
  }

  // Only the 404 needs absolute paths. Its URL can be arbitrarily deep.
  if (base !== defaultBase) {
    const page = await readFile('404.html', 'utf8');
    const html = page.replaceAll('href="' + defaultBase, 'href="' + base)
      .replaceAll('src="' + defaultBase, 'src="' + base);
    await writeFile(out + '/404.html', html);
  }
}

if (import.meta.main) {
  const base = basePath(process.env.BASE_PATH);
  await build('dist', base);
  console.log('Built dist/ for ' + base);
}
