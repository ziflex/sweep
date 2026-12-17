import { build } from '../scripts/build.mjs';
import { preview } from '../scripts/preview.mjs';

for (const [mount, dir, port] of [['/', 'root', 4174], ['/sweep/', 'project', 4173]]) {
  const output = '.test-site/' + dir;
  await build(output, mount);
  await preview(output, mount, port);
}
