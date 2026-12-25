// One story from the first link to the last sign-out: each test goes on where the one before ended.
import assert from 'node:assert/strict';
import http from 'node:http';
import { after, before, test } from 'node:test';
import * as oidc from 'openid-client';
import { Chrome } from './chrome.js';
import { eventually, fromNyc, startApp, startService } from './service.js';

const password = 'lanterns over the quiet sea';
const make = '[data-passkey="make"]';
const use = '[data-passkey="use"]';
/** What turns a card from the ways to sign in to the form for a password. */
const turn = '[data-turn=password]';

let service, app, chrome;
/** Alicia's computer, Mei's, one that is used by both, and Mei's phone. */
let alicia, mei, shared, phone;
let secret;

before(async () => {
  [service, app, chrome] = await Promise.all([startService(), startApp(), Chrome.launch()]);
  [alicia, mei, shared, phone] = await Promise.all([1, 2, 3, 4].map(() => chrome.newPage()));
});
after(async () => {
  await chrome?.close();
  await service?.stop();
  await app?.stop();
});

const at = (place) => service.at(place);
const says = async (page, words) => assert.match(await page.text(), words);

/** Presses a button that asks “Really?” first. */
async function surely(page, selector) {
  await page.click(selector);
  await page.waitFor(`document.querySelector('.sure')?.innerText === 'Really?'`);
  await page.click(selector);
}

test('the first link makes an administrator with a passkey', async () => {
  await alicia.goto(service.firstLink);
  await says(alicia, /Alicia/);
  await alicia.click(make);
  await alicia.arrives('/welcome');

  const [passkey, ...others] = await alicia.passkeys();
  assert.equal(others.length, 0);
  assert.ok(passkey.isResidentCredential, 'it can sign in without a name');
  const id = Buffer.from(passkey.userHandle, 'base64').toString();
  assert.ok(service.run('people').startsWith(`${id}  Alicia  admin`));

  await alicia.goto(service.firstLink);
  await says(alicia, /used/);
});

test('she adds a password as well', async () => {
  await alicia.goto(at('/welcome'));
  await alicia.click('[href="/account/password"]');
  await alicia.arrives('/account/password');
  await alicia.fill('[name=email]', 'alicia@example.com');
  await alicia.fill('[name=password]', 'a boat of paper on the canal');
  await alicia.press('Enter');
  await alicia.arrives('/account');
  await says(alicia, /alicia@example.com/);
});

test('she signs out, and in again with the passkey', async () => {
  // With a finger on the sensor, the browser's own offer would sign her in at once.
  await alicia.presence(false);
  await alicia.goto(at('/account'));
  await alicia.click('form[action="/logout"] button');
  await alicia.arrives('/signed-out');
  await alicia.goto(at('/admin'));
  await alicia.arrives('/login');
  await alicia.touch(use);
  await alicia.arrives('/admin');
});

test('the browser offers the passkey in the email field by itself', async () => {
  await alicia.forgetCookies();
  await alicia.goto(at('/account'));
  await alicia.arrives('/account');
  await alicia.goto(at('/admin'));
  await says(alicia, /People/);
});

let link;
test('she invites someone new', async () => {
  await alicia.goto(at('/admin/people/new'));
  await alicia.fill('[name=name]', 'Mei');
  await alicia.click('[name=groups][value=family]');
  await alicia.click('[name=groups][value=friends]:checked');
  await alicia.click('main form [type=submit]');
  await alicia.waitFor(`document.querySelector('[readonly]')`);
  link = await alicia.evaluate(`document.querySelector('[readonly]').value`);
  assert.ok(link.startsWith(at('/join/')), link);
});

test('the link takes an email and a password', async () => {
  await mei.goto(link);
  await says(mei, /Mei/);
  await mei.click(turn);
  await mei.waitFor(`document.activeElement.name === 'email'`);
  await mei.fill('[name=email]', 'mei@example.com');
  await mei.fill('[name=password]', 'password12');
  await mei.press('Enter');
  await mei.waitFor(`document.querySelector('.bad')?.innerText.includes('easy to guess')`);
  await mei.fill('[name=password]', password);
  await mei.press('Enter');
  await mei.arrives('/welcome');
  await says(mei, /Mei/);
});

test('she adds a passkey later, once she has shown who she is', async () => {
  await mei.presence(false);
  service.sql(`UPDATE devices SET proven_at = proven_at - 3600`);
  await mei.goto(at('/account'));
  await mei.waitFor(`document.querySelector('${make}')`);
  await mei.click(make);
  await mei.arrives('/login');
  await says(mei, /Confirm it’s you, Mei/);
  await mei.fill('[name=password]', 'not my password');
  await mei.press('Enter');
  await mei.waitFor(`document.querySelector('.bad')?.innerText.includes('don’t belong together')`);
  await mei.fill('[name=password]', password);
  await mei.press('Enter');
  await mei.arrives('/account');
  await mei.presence(true);
  await mei.click(make);
  await mei.waitFor(`document.querySelectorAll('form[action*="/passkeys/"]').length === 1`);
  assert.equal((await mei.passkeys()).length, 1);
});

test('both ways lead in on a new device', async () => {
  await mei.presence(false);
  await mei.forgetCookies();
  await mei.goto(at('/account'));
  await mei.arrives('/login');
  await mei.click(turn);
  await mei.fill('[name=email]', 'MEI@example.com');
  await mei.fill('[name=password]', password);
  await mei.press('Enter');
  await mei.arrives('/account');
  await mei.forgetCookies();
  await mei.goto(at('/account'));
  await mei.arrives('/login');
  await mei.touch(use);
  await mei.arrives('/account');
});

test('nothing moves while someone signs in, and the button says how it goes', async () => {
  // The title, the card, and the button once there is one.
  const places = () =>
    shared.evaluate(`{
      const place = (selector) => document.querySelector(selector).getBoundingClientRect();
      const [title, card, button] = ['h1', '.card', '.filled'].map(place);
      [title.left, title.top, card.top, card.bottom, button.right, button.bottom].map(Math.round);
    }`);
  // Every word that it says and how wide it is then, also after the page has gone on.
  const words = () => shared.evaluate(`sessionStorage.words`);
  const watch = `{
    const button = document.querySelector('form [type=submit]');
    const note = () => (sessionStorage.words += '|' + button.innerText + ' ' + button.offsetWidth);
    new MutationObserver(note).observe(button, { childList: true });
    sessionStorage.words = '';
    button.offsetWidth;
  }`;
  await shared.send('Emulation.setDeviceMetricsOverride', {
    width: 1280,
    height: 800,
    deviceScaleFactor: 1,
    mobile: false,
  });
  await shared.goto(at('/account'));
  await shared.arrives('/login');
  const [left, top, cardTop] = await places();
  await shared.click(turn);
  const before = await places();
  assert.deepEqual(before.slice(0, 3), [left, top, cardTop]);
  const wide = await shared.evaluate(watch);
  await shared.fill('[name=email]', 'mei@example.com');
  await shared.fill('[name=password]', 'not my password');
  await shared.press('Enter');
  await shared.waitFor(`document.querySelector('.bad')`);
  assert.deepEqual(await places(), before);
  assert.equal(await words(), `|Signing in… ${wide}|Sign in ${wide}`);
  await shared.fill('[name=password]', password);
  await shared.press('Enter');
  await shared.arrives('/account');
  assert.equal(await words(), `|Signing in… ${wide}|Sign in ${wide}|Signing in… ${wide}`);
  await shared.forgetCookies();
});

test('on a phone, the keyboard hides neither the button nor what is wrong', async () => {
  const size = { width: 390, height: 760, deviceScaleFactor: 2, mobile: true };
  await phone.send('Emulation.setDeviceMetricsOverride', size);
  // This browser has no keyboard on its screen. The page is only told of one while she writes, and
  // made longer by as much, as phones do.
  const source = `
    const view = Object.defineProperties(new EventTarget(), {
      scale: { value: 1 },
      pageTop: { get: () => scrollY },
      height: { get: () => (document.activeElement?.matches('input') ? 380 : innerHeight) },
    });
    Object.defineProperty(window, 'visualViewport', { value: view });
    addEventListener('DOMContentLoaded', () => (document.body.style.paddingBottom = '380px'));`;
  await phone.send('Page.addScriptToEvaluateOnNewDocument', { source });
  const inSight = (selector) =>
    phone.waitFor(`document.querySelector('${selector}').getBoundingClientRect().bottom < 380`);

  await phone.goto(at('/account'));
  await phone.arrives('/login');
  await phone.click(turn);
  await phone.fill('[name=email]', 'mei@example.com');
  await inSight('form [type=submit]');
  await phone.fill('[name=password]', 'not my password');
  await phone.press('Enter');
  await phone.waitFor(
    `document.querySelector('.bad')?.innerText.includes('don’t belong together')`,
  );
  await inSight('form .bad');
  await phone.fill('[name=password]', password);
  await phone.press('Enter');
  await phone.arrives('/account');
});

test('without scripts there is still the password', async () => {
  await shared.send('Emulation.setScriptExecutionDisabled', { value: true });
  await shared.goto(at('/account'));
  await shared.arrives('/login');
  await shared.click(turn);
  await shared.waitFor(`location.search.includes('by=password')`);
  await shared.fill('[name=email]', 'mei@example.com');
  await shared.fill('[name=password]', 'not my password');
  await shared.press('Enter');
  await shared.waitFor(`document.querySelector('.bad')?.innerText.includes('don’t belong')`);
  await shared.fill('[name=password]', password);
  await shared.press('Enter');
  await shared.arrives('/account');
  await shared.send('Emulation.setScriptExecutionDisabled', { value: false });
});

test('a browser without passkeys asks for the password at once', async () => {
  const old = await chrome.newPage();
  const source = 'delete window.PublicKeyCredential;';
  await old.send('Page.addScriptToEvaluateOnNewDocument', { source });
  const choices = () =>
    old.evaluate(`{
      const all = [...document.querySelectorAll('.card :is(button, a):not([data-peek])')];
      all.filter((one) => one.checkVisibility()).map((one) => one.innerText);
    }`);
  await old.goto(at('/login'));
  assert.deepEqual(await choices(), ['Sign in']);
  // The admin pages take nothing else, so it says what is the matter.
  await old.goto(at('/login?next=/admin'));
  assert.deepEqual(await choices(), []);
  await says(old, /can’t use passkeys/);
  // Behind a link there is still something to choose.
  await old.goto(/http\S+/.exec(service.run('link', 'Mei'))[0]);
  assert.deepEqual(await choices(), ['Set a password', 'Skip for now']);
});

// An application, by the client that is certified for the standard.

let config;
/** Starts a sign-in as the app does; `finish` trades what comes back for tokens. */
async function authorize(more = {}) {
  const verifier = oidc.randomPKCECodeVerifier();
  const [expectedState, expectedNonce] = [oidc.randomState(), oidc.randomNonce()];
  const url = oidc.buildAuthorizationUrl(config, {
    redirect_uri: `${app.origin}/callback`,
    scope: 'openid profile email groups',
    state: expectedState,
    nonce: expectedNonce,
    code_challenge: await oidc.calculatePKCECodeChallenge(verifier),
    code_challenge_method: 'S256',
    ...more,
  });
  const checks = {
    pkceCodeVerifier: verifier,
    expectedState,
    expectedNonce,
    idTokenExpected: true,
  };
  const finish = async (page) => {
    await page.waitFor(`location.href.startsWith('${app.origin}/callback')`);
    return oidc.authorizationCodeGrant(config, new URL(await page.url()), checks);
  };
  return { url: url.href, finish };
}

test('an app is registered, and shown its secret once', async () => {
  await alicia.goto(at('/admin/apps/new'));
  await alicia.fill('[name=name]', 'The blog');
  await alicia.fill('[name=id]', 'blog');
  await alicia.fill('[name=redirect_uris]', `${app.origin}/callback`);
  await alicia.fill('[name=post_logout_redirect_uris]', `${app.origin}/`);
  await alicia.fill('[name=backchannel_logout_uri]', `${app.origin}/sign-out`);
  await alicia.click('[name=native]');
  await alicia.click('main form [type=submit]');
  await alicia.waitFor(`document.querySelector('[readonly]')`);
  secret = await alicia.evaluate(`document.querySelector('[readonly]').value`);
  const way = oidc.ClientSecretBasic(secret);
  // Signatures are checked, although the tokens come straight from the service.
  const execute = [oidc.allowInsecureRequests, oidc.enableNonRepudiationChecks];
  config = await oidc.discovery(new URL(service.origin), 'blog', secret, way, { execute });
});

let tokens;
test('someone signs in on the way to the app', async () => {
  await mei.presence(false);
  await mei.forgetCookies();
  const { url, finish } = await authorize();
  await mei.goto(url);
  await mei.arrives('/login');
  await says(mei, /to continue to The blog/);
  await mei.touch(use);
  tokens = await finish(mei);
  const claims = tokens.claims();
  assert.deepEqual([claims.name, claims.groups, claims.amr], ['Mei', ['family'], ['passkey']]);
  const known = await oidc.fetchUserInfo(config, tokens.access_token, claims.sub);
  assert.equal(known.email, 'mei@example.com');

  // The next time there is no page in between.
  const again = await authorize({ prompt: 'none' });
  await mei.goto(again.url);
  assert.equal((await again.finish(mei)).claims().sid, claims.sid);
});

test('the app refreshes its tokens, and hands them back', async () => {
  const fresh = await oidc.refreshTokenGrant(config, tokens.refresh_token);
  assert.equal(fresh.claims().sub, tokens.claims().sub);
  await oidc.tokenRevocation(config, fresh.access_token);
  const { sub } = tokens.claims();
  await assert.rejects(oidc.fetchUserInfo(config, fresh.access_token, sub), { status: 401 });
  await oidc.fetchUserInfo(config, tokens.access_token, sub);
});

test('someone else signs in at the app, on the same browser', async () => {
  // Alicia carries her passkey to Mei's computer, as on a phone or a key ring.
  const [passkey] = await alicia.passkeys();
  const { authenticatorId } = mei;
  await mei.send('WebAuthn.clearCredentials', { authenticatorId });
  await mei.send('WebAuthn.addCredential', { authenticatorId, credential: passkey });
  await mei.presence(false);
  const { url, finish } = await authorize({ prompt: 'login' });
  await mei.goto(url);
  await says(mei, /Confirm it’s you, Mei/);
  await mei.touch(use);
  assert.equal((await finish(mei)).claims().name, 'Alicia');
  // What Mei had there is over, and the app was told.
  const { sid } = tokens.claims();
  await eventually(() => app.heard.some((token) => read(token).sid === sid));
  await assert.rejects(oidc.refreshTokenGrant(config, tokens.refresh_token), {
    error: 'invalid_grant',
  });
});

const read = (token) => JSON.parse(Buffer.from(token.split('.')[1], 'base64url'));

test('someone signs out from the app', async () => {
  const { url, finish } = await authorize();
  await mei.goto(url);
  const { id_token } = await finish(mei);
  const leave = oidc.buildEndSessionUrl(config, {
    id_token_hint: id_token,
    post_logout_redirect_uri: `${app.origin}/`,
    state: 'bye',
  });
  await mei.presence(false);
  await mei.goto(leave.href);
  await says(mei, /Sign out everywhere/);
  await mei.click('[name=all]');
  await mei.waitFor(`location.href === '${app.origin}/?state=bye'`);
  await mei.goto(at('/account'));
  await mei.arrives('/login');
});

test('someone goes back to the app without signing in', async () => {
  const { url, finish } = await authorize();
  await mei.goto(url);
  await mei.arrives('/login');
  await mei.click('.foot a');
  await assert.rejects(finish(mei), { error: 'access_denied' });
});

test('a trusted network leads straight to the app', async () => {
  await shared.forgetCookies();
  await alicia.goto(at('/admin/networks'));
  await alicia.evaluate(`{
    const list = document.querySelector('[name=person]');
    list.value = [...list.options].find((option) => option.text === 'Mei').value;
  }`);
  await alicia.click('main form [type=submit]');
  await alicia.waitFor(`document.querySelector('[name=person]').selectedOptions[0].text === 'Mei'`);
  await shared.presence(false);
  await shared.send('Network.setExtraHTTPHeaders', { headers: fromNyc(service.proxyKey) });
  const { url, finish } = await authorize();
  await shared.goto(url);
  const { name, amr } = (await finish(shared)).claims();
  assert.deepEqual([name, amr], ['Mei', ['network']]);
  // Signing out is meant: the network doesn't bring her back by itself.
  await shared.goto(at('/account'));
  await shared.click('form[action="/logout"] button');
  await shared.arrives('/signed-out');
  await shared.goto(at('/account'));
  await shared.arrives('/login');
  await shared.click('form[action="/login/network"] button');
  await shared.arrives('/account');
  // Away from the network there is nothing left of it.
  await shared.send('Network.setExtraHTTPHeaders', { headers: {} });
  await shared.goto(at('/account'));
  await shared.arrives('/login');
});

test('the server’s shell has a say in it as well', async () => {
  const headers = { ...fromNyc(service.proxyKey), 'Sec-Fetch-Dest': 'document' };
  const visit = async () => {
    // fetch sets Sec-Fetch-Mode itself, and to something else.
    const answer = await new Promise((resolve) =>
      http.get(at('/account'), { headers: { ...headers, 'Sec-Fetch-Mode': 'navigate' } }, resolve),
    );
    answer.resume();
    return answer.statusCode;
  };
  assert.match(service.run('network'), /everyone in as Mei/);
  assert.equal(await visit(), 200);
  assert.match(service.run('network', 'off'), /no one/);
  assert.equal(await visit(), 303);
  assert.match(service.run('network', 'Alicia'), /everyone in as Alicia/);
  assert.equal(await visit(), 200);
  service.run('network', 'off');
});

test('someone who is turned off is out everywhere', async () => {
  const { url, finish } = await authorize();
  await mei.goto(url);
  await mei.arrives('/login');
  await mei.click(turn);
  await mei.fill('[name=email]', 'mei@example.com');
  await mei.fill('[name=password]', password);
  await mei.press('Enter');
  const last = await finish(mei);
  const { sub, sid } = last.claims();
  await alicia.goto(at(`/admin/people/${sub}`));
  await surely(alicia, `form[action$="/off"] button`);
  await alicia.waitFor(`document.querySelector('form[action$="/on"]')`);
  await eventually(() => app.heard.some((token) => read(token).sid === sid));
  await assert.rejects(oidc.refreshTokenGrant(config, last.refresh_token), {
    error: 'invalid_grant',
  });
  await mei.goto(at('/account'));
  await mei.arrives('/login');
});

test('no page upset the browser', () => {
  for (const page of [alicia, mei, shared, phone]) assert.deepEqual(page.complaints, []);
});
