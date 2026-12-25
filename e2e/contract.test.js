// The service that the blog API's contract tests sign in through (examples/contract_issuer.rs), as
// those tests use it.
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import path from 'node:path';
import { after, before, test } from 'node:test';
import * as oidc from 'openid-client';
import { eventually, freePort, startApp } from './service.js';

const program = path.join(import.meta.dirname, '../target/debug/examples/contract_issuer');

let app, child, options, origin, config;
before(async () => {
  app = await startApp();
  const port = await freePort();
  origin = `http://localhost:${port}`;
  options = ['--port', String(port), '--site', app.origin];
  child = spawn(program, options, { stdio: ['ignore', 'ignore', 'inherit'] });
  const execute = [oidc.allowInsecureRequests];
  const way = oidc.ClientSecretBasic('contract-test-secret');
  config = await eventually(() =>
    oidc.discovery(new URL(origin), 'blog', undefined, way, { execute }).catch(() => undefined),
  );
});
after(async () => {
  const ended = new Promise((resolve) => child.once('exit', resolve));
  child.kill();
  assert.equal(await ended, 0);
  await app.stop();
});

async function signIn(cookie) {
  const verifier = oidc.randomPKCECodeVerifier();
  const url = oidc.buildAuthorizationUrl(config, {
    redirect_uri: `${app.origin}/api/auth/callback`,
    scope: 'openid profile groups',
    code_challenge: await oidc.calculatePKCECodeChallenge(verifier),
    code_challenge_method: 'S256',
  });
  const answer = await fetch(url, { headers: { cookie }, redirect: 'manual' });
  const back = new URL(answer.headers.get('location'), origin);
  if (back.origin !== app.origin) return back.pathname;
  return oidc.authorizationCodeGrant(config, back, { pkceCodeVerifier: verifier });
}

const turn = async (role, way) => {
  const answer = await fetch(`${origin}/contract/readers/${role}/${way}`, { method: 'POST' });
  return (await answer.json()).cookie;
};

test('five readers are signed in already', async () => {
  const contract = await (await fetch(`${origin}/contract/readers`)).json();
  const { issuer, clientId, site, readers } = contract;
  assert.deepEqual([issuer, clientId, site], [origin, 'blog', app.origin]);
  const roles = Object.fromEntries(
    Object.entries(readers).map(([role, { name, groups }]) => [role, [name, ...groups]]),
  );
  assert.deepEqual(roles, {
    admin: ['测试管理员', 'admin'],
    family: ['测试家人', 'family'],
    friend: ['测试朋友', 'friends'],
    guest: ['测试访客'],
    leaver: ['测试离开的人', 'friends'],
  });
  for (const { id, name, groups, cookie } of Object.values(readers)) {
    const claims = (await signIn(cookie)).claims();
    assert.deepEqual([claims.sub, claims.name, claims.groups], [id, name, groups]);
  }
});

test('one of them is turned off, and on again', async () => {
  const { readers } = await (await fetch(`${origin}/contract/readers`)).json();
  const { cookie } = readers.leaver;
  const tokens = await signIn(cookie);
  await turn('leaver', 'off');
  await eventually(() => app.heard.length === 1);
  await assert.rejects(oidc.refreshTokenGrant(config, tokens.refresh_token), {
    error: 'invalid_grant',
  });
  assert.equal(await signIn(cookie), '/login');
  assert.equal((await signIn(await turn('leaver', 'on'))).claims().sub, readers.leaver.id);
  assert.equal(await signIn(cookie), '/login');
});

test('it says so when its port is taken', () => {
  const { status, stderr } = spawnSync(program, options, { encoding: 'utf8' });
  assert.equal(status, 1);
  assert.match(stderr, /^端口 \d+ 已被占用：先停掉占用它的程序，或者换一个 --port\n$/);
});
