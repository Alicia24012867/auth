// The program as it was built, with a data folder of its own.
import { execFileSync, spawn } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { DatabaseSync } from 'node:sqlite';

const program = process.env.AUTH_BIN ?? path.join(import.meta.dirname, '../target/debug/auth');

/** What Caddy adds to each request that comes from a trusted network. */
export const fromNyc = (key) => ({
  'X-Proxy-Key': key,
  'X-Forwarded-For': '10.77.0.1',
  'X-Trusted-Network': 'nyc',
});

export async function startService() {
  const folder = mkdtempSync(path.join(os.tmpdir(), 'auth-e2e-'));
  const proxyKey = 'a key that only the server knows 0123456789';
  writeFileSync(path.join(folder, 'proxy.key'), `${proxyKey}\n`);
  const port = await freePort();
  const origin = `http://localhost:${port}`;
  const env = {
    PATH: process.env.PATH,
    AUTH_DATA: path.join(folder, 'data'),
    AUTH_ISSUER: origin,
    AUTH_HOME: `${origin}/account`,
    AUTH_PROXY_KEY_FILE: path.join(folder, 'proxy.key'),
    PORT: String(port),
  };
  const run = (...words) => execFileSync(program, words, { env, encoding: 'utf8' });
  const firstLink = /http:\S+/.exec(run('bootstrap', '--name', 'Alicia'))[0];
  const child = spawn(program, [], { env, stdio: ['ignore', 'ignore', 'inherit'] });
  const exited = new Promise((resolve) => child.once('exit', resolve));
  await eventually(() =>
    fetch(`${origin}/healthz`)
      .then((answer) => answer.ok)
      .catch(() => false),
  );
  run('health');
  return {
    origin,
    proxyKey,
    firstLink,
    run,
    at: (place) => origin + place,
    /** Changes what is stored, such as when something happened. */
    sql(statement, ...values) {
      const db = new DatabaseSync(path.join(env.AUTH_DATA, 'auth.db'));
      try {
        return db.prepare(statement).run(...values).changes;
      } finally {
        db.close();
      }
    },
    async stop() {
      child.kill();
      const code = await exited;
      rmSync(folder, { recursive: true, force: true });
      if (code !== 0) throw new Error(`the service ended with ${code}`);
    },
  };
}

/** An application's server: people come back to it, and it is told of sign-outs. */
export async function startApp() {
  const heard = [];
  const server = http.createServer(async (request, response) => {
    let body = '';
    for await (const chunk of request) body += chunk;
    if (request.method === 'POST') heard.push(new URLSearchParams(body).get('logout_token'));
    response.setHeader('content-type', 'text/html').end('<!doctype html><title>The app</title>');
  });
  await new Promise((resolve) => server.listen(0, resolve));
  return {
    origin: `http://localhost:${server.address().port}`,
    heard,
    stop: () => new Promise((resolve) => server.close(resolve).closeAllConnections()),
  };
}

export async function freePort() {
  const server = net.createServer();
  await new Promise((resolve) => server.listen(0, resolve));
  const { port } = server.address();
  await new Promise((resolve) => server.close(resolve));
  return port;
}

/** Waits for what happens on its own, such as a notice arriving. */
export async function eventually(check, ms = 5000) {
  const until = Date.now() + ms;
  for (;;) {
    const value = await check();
    if (value) return value;
    if (Date.now() > until) throw new Error('waited in vain');
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
}
