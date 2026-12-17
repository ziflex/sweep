import { build } from '../scripts/build.mjs';
import { preview } from '../scripts/preview.mjs';

for (const [mount, dir, port] of [['/', 'root', 4174], ['/sweep/', 'project', 4175]]) {
  const output = '.test-site/' + dir;
  await build(output, mount);
  await preview(output, mount, port);
}

// Playwright waits for this port. Exercise the exact files served from the branch.
await preview('.', '/sweep/', 4173);
