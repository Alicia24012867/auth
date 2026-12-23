import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';

const root = path.resolve(import.meta.dirname, '..');

export type StaticFile = { body: Buffer; type: string; hash: string };

/** Every file the pages load, by its name under /static/, read once with a hash of what is in it. */
export const staticFiles = new Map<string, StaticFile>();

/**
 * The address of a file that seldom changes, with its hash. A browser keeps what it loads from
 * there for good and never asks again: a new picture has a new address.
 */
export function lasting(name: string) {
  const file = staticFiles.get(name);
  if (!file) throw new Error(`There is no /static/${name}`);
  return `/static/${name}?v=${file.hash}`;
}

function add(name: string, type: string, from = `public/${name}`) {
  let body = fs.readFileSync(path.join(root, from));
  // What a stylesheet loads was added before it, and it names that by its lasting address.
  if (type.startsWith('text/css')) {
    const css = body.toString();
    body = Buffer.from(
      css.replace(/(?<=url\('\/static\/)[^']+/g, (file) => lasting(file).slice(8)),
    );
  }
  const hash = crypto.createHash('sha256').update(body).digest('base64url').slice(0, 16);
  staticFiles.set(name, { body, type, hash });
}

for (const font of ['playfair-italic', 'noto-sans']) {
  add(`fonts/${font}.woff2`, 'font/woff2');
  add(`fonts/${font}-ext.woff2`, 'font/woff2');
}
add('fonts/noto-sans-quotes.woff2', 'font/woff2');
// The door in the clouds, its leaf, and what is beyond it (scripts/door.py).
for (const picture of ['door', 'leaf', 'beyond']) {
  for (const kind of ['avif', 'webp']) {
    add(`${picture}-day.${kind}`, `image/${kind}`);
    add(`${picture}-night.${kind}`, `image/${kind}`);
  }
}
add('favicon.svg', 'image/svg+xml; charset=utf-8');
add('fonts.css', 'text/css; charset=utf-8');
add('style.css', 'text/css; charset=utf-8');
add('auth.js', 'text/javascript; charset=utf-8');
add(
  'webauthn.js',
  'text/javascript; charset=utf-8',
  'node_modules/@simplewebauthn/browser/dist/bundle/index.umd.min.js',
);
