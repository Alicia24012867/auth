// The service as the blog's own checks meet it (examples/contract_issuer.rs).
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { eventually, freePort } from './service.js';

const program = path.join(import.meta.dirname, '../target/debug/examples/contract_issuer');
const manifest = {
  version: 1,
  levels: ['friends'],
  pages: [
    {
      path: '/blog/lanterns/',
      title: 'Lanterns',
      date: '2026-12-25',
      level: 'friends',
      document: 'documents/lanterns.json',
    },
  ],
  files: {},
};

let child, options, folder, issuer, site;
before(async () => {
  folder = mkdtempSync(path.join(os.tmpdir(), 'auth-documents-'));
  mkdirSync(path.join(folder, 'documents'));
  writeFileSync(path.join(folder, 'manifest.json'), JSON.stringify(manifest));
  writeFileSync(path.join(folder, 'documents/lanterns.json'), '{"title":"Lanterns"}');
  const port = await freePort();
  issuer = `http://localhost:${port}`;
  site = `http://localhost:${await freePort()}`;
  options = ['--port', String(port), '--site', site, '--documents', folder];
  child = spawn(program, options, { stdio: ['ignore', 'ignore', 'inherit'] });
  const health = await eventually(() =>
    fetch(`${site}/api/health`)
      .then((answer) => answer.json())
      .catch(() => undefined),
  );
  assert.deepEqual(health, { ok: true, version: 'contract', features: ['auth', 'private'] });
});
after(async () => {
  const ended = new Promise((resolve) => child.once('exit', resolve));
  child.kill();
  assert.equal(await ended, 0);
  rmSync(folder, { recursive: true, force: true });
});

const readers = async () => {
  const contract = await (await fetch(`${issuer}/contract/readers`)).json();
  assert.deepEqual([contract.issuer, contract.site], [issuer, site]);
  assert.equal(contract.clientId, new URL(site).host);
  return contract.readers;
};
const turn = async (role, way) => {
  const answer = await fetch(`${issuer}/contract/readers/${role}/${way}`, { method: 'POST' });
  return (await answer.json()).cookie;
};

/** Signs in on the site with a device's cookie: the site's own cookies, or where it stopped. */
async function signIn(device) {
  const cookies = { [issuer]: [device], [site]: [] };
  let url = new URL(`${site}/api/auth/login?next=/blog/lanterns/`);
  while (url.pathname !== '/blog/lanterns/') {
    if (url.pathname === '/login') return url.pathname;
    const headers = { cookie: cookies[url.origin].join('; ') };
    const answer = await fetch(url, { headers, redirect: 'manual' });
    assert.equal(answer.status, 303, url.href);
    for (const line of answer.headers.getSetCookie()) cookies[url.origin].push(line.split(';')[0]);
    url = new URL(answer.headers.get('location'), url);
  }
  return cookies[site].join('; ');
}
const see = async (cookie, place) => {
  const answer = await fetch(site + place, { headers: { cookie } });
  return [answer.status, await answer.json()];
};
const secret = '/api/private/document?path=/blog/lanterns/';

test('five readers are signed in already', async () => {
  const all = await readers();
  const roles = Object.entries(all).map(([role, { name, groups }]) => [role, name, ...groups]);
  assert.deepEqual(roles, [
    ['admin', '测试管理员', 'admin'],
    ['family', '测试家人', 'family'],
    ['friend', '测试朋友', 'friends'],
    ['guest', '测试访客'],
    ['leaver', '测试离开的人', 'friends'],
  ]);
  for (const [role, { id, name, groups, cookie }] of Object.entries(all)) {
    const session = await signIn(cookie);
    const [, { user }] = await see(session, '/api/me');
    assert.deepEqual(user, { id, name, groups, admin: role === 'admin' });
    const [status] = await see(session, secret);
    assert.equal(status, ['admin', 'friend', 'leaver'].includes(role) ? 200 : 403, role);
  }
});

test('one of them is turned off, and on again', async () => {
  const { cookie } = (await readers()).leaver;
  const session = await signIn(cookie);
  assert.deepEqual(await see(session, secret), [200, { title: 'Lanterns' }]);
  await turn('leaver', 'off');
  assert.equal((await see(session, secret))[0], 401);
  assert.equal(await signIn(cookie), '/login');
  const again = await signIn(await turn('leaver', 'on'));
  assert.equal((await see(again, secret))[0], 200);
  assert.equal(await signIn(cookie), '/login');
});

test('it says so when a port is taken', () => {
  const { status, stderr } = spawnSync(program, options, { encoding: 'utf8' });
  assert.equal(status, 1);
  assert.match(stderr, /^端口 \d+ 已被占用：先停掉占用它的程序，或者换一个 --port\n$/);
});
