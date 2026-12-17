import { createServer } from 'node:http';
import { readFile, readdir } from 'node:fs/promises';
import { extname, join, relative, sep } from 'node:path';
import { basePath, directories, files } from './build.mjs';

const types = {
  '.html': 'text/html; charset=utf-8', '.css': 'text/css', '.js': 'text/javascript',
  '.woff2': 'font/woff2', '.webp': 'image/webp', '.png': 'image/png', '.svg': 'image/svg+xml',
};

export async function preview(out, base, port) {
  // The source preview must never serve the checkout's Git or tooling files.
  const available = new Set(files);
  for (const dir of directories) {
    const entries = await readdir(join(out, dir), { recursive: true, withFileTypes: true });
    for (const entry of entries) {
      if (entry.isFile()) available.add(relative(out, join(entry.parentPath, entry.name)).split(sep).join('/'));
    }
  }
  const server = createServer(async (request, response) => {
    const path = request.url.split('?')[0];
    if (path === base.slice(0, -1)) {
      response.writeHead(301, { Location: base }).end();
      return;
    }
    const name = path === base ? 'index.html' : path.slice(base.length);
    const found = path.startsWith(base) && available.has(name);
    const file = found ? name : '404.html';
    try {
      const bytes = await readFile(out + '/' + file);
      response.writeHead(found ? 200 : 404, {
        'Content-Type': types[extname(file)] ?? 'text/plain',
        'Content-Length': bytes.length,
      });
      response.end(bytes);
    } catch {
      response.writeHead(404).end();
    }
  });
  server.listen(port, '127.0.0.1', () => console.log('http://127.0.0.1:' + port + base));
}

if (import.meta.main) {
  const source = process.argv.includes('--source');
  await preview(source ? '.' : 'dist', source ? basePath() : basePath(process.env.BASE_PATH),
    Number(process.env.PORT || 3000));
}
