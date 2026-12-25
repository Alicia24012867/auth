// Headless Chrome, driven over the DevTools protocol. Each tab has a virtual authenticator, which
// stands in for Touch ID or a phone, so passkeys can be made and used in tests.
import { spawn } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const chromePath = [
  process.env.CHROME_PATH,
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  '/usr/bin/google-chrome',
  '/usr/bin/google-chrome-stable',
  '/usr/bin/chromium',
].find((candidate) => candidate && existsSync(candidate));

const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

export class Chrome {
  #socket;
  #child;
  #profile;
  #id = 0;
  #pending = new Map();
  #pages = new Map();

  static async launch() {
    if (!chromePath) throw new Error('Google Chrome is needed; set CHROME_PATH to it');
    const chrome = new Chrome();
    chrome.#profile = mkdtempSync(path.join(os.tmpdir(), 'auth-chrome-'));
    const options = [
      '--headless=new',
      '--remote-debugging-port=0',
      `--user-data-dir=${chrome.#profile}`,
      '--no-first-run',
      '--no-default-browser-check',
      '--disable-gpu',
      // CI runners on Ubuntu don't let Chrome build its sandbox.
      ...(process.env.CI ? ['--no-sandbox'] : []),
      'about:blank',
    ];
    chrome.#child = spawn(chromePath, options, { stdio: ['ignore', 'ignore', 'pipe'] });
    const address = await new Promise((resolve, reject) => {
      let output = '';
      chrome.#child.stderr.on('data', (chunk) => {
        output += chunk;
        const match = /DevTools listening on (ws:\/\/\S+)/.exec(output);
        if (match) resolve(match[1]);
      });
      chrome.#child.on('exit', () => reject(new Error(`Chrome quit:\n${output}`)));
    });
    chrome.#socket = new WebSocket(address);
    await new Promise((resolve, reject) => {
      chrome.#socket.addEventListener('open', resolve, { once: true });
      chrome.#socket.addEventListener('error', reject, { once: true });
    });
    chrome.#socket.addEventListener('message', ({ data }) => chrome.#hear(JSON.parse(data)));
    return chrome;
  }

  #hear({ id, sessionId, method, params, result, error }) {
    if (!id) return this.#pages.get(sessionId)?.hear(method, params);
    const pending = this.#pending.get(id);
    this.#pending.delete(id);
    if (error) pending?.reject(new Error(`${error.message} ${error.data ?? ''}`));
    else pending?.resolve(result);
  }

  send(method, params = {}, sessionId) {
    const id = ++this.#id;
    this.#socket.send(JSON.stringify({ id, method, params, sessionId }));
    return new Promise((resolve, reject) => this.#pending.set(id, { resolve, reject }));
  }

  /** A tab with cookies and passkeys of its own, as on another computer. */
  async newPage() {
    const { browserContextId } = await this.send('Target.createBrowserContext');
    const target = { url: 'about:blank', browserContextId };
    const { targetId } = await this.send('Target.createTarget', target);
    const { sessionId } = await this.send('Target.attachToTarget', { targetId, flatten: true });
    const page = new Page((method, params) => this.send(method, params, sessionId));
    this.#pages.set(sessionId, page);
    for (const domain of ['Page', 'Runtime', 'Log', 'Network']) await page.send(`${domain}.enable`);
    await page.send('WebAuthn.enable', { enableUI: false });
    const { authenticatorId } = await page.send('WebAuthn.addVirtualAuthenticator', {
      options: {
        protocol: 'ctap2',
        transport: 'internal',
        hasResidentKey: true,
        hasUserVerification: true,
        isUserVerified: true,
        automaticPresenceSimulation: true,
      },
    });
    page.authenticatorId = authenticatorId;
    return page;
  }

  async close() {
    this.#socket.close();
    const exited = new Promise((resolve) => this.#child.once('exit', resolve));
    this.#child.kill();
    await exited;
    // Its helpers hold on to the other end for a while.
    this.#child.stderr.destroy();
    rmSync(this.#profile, { recursive: true, force: true, maxRetries: 5 });
  }
}

class Page {
  authenticatorId = '';
  /** Whatever the console complained about: errors in scripts, and what the policy forbade. */
  complaints = [];
  #stopped;

  constructor(send) {
    this.send = send;
  }

  hear(method, params) {
    if (method === 'Runtime.exceptionThrown') {
      const { exception, text } = params.exceptionDetails;
      this.complaints.push(exception?.description ?? text);
    }
    // An answer such as 401 is logged as well, but tests look at those themselves.
    if (method === 'Log.entryAdded' && params.entry.source !== 'network') {
      if (params.entry.level === 'error') this.complaints.push(params.entry.text);
    }
    if (method === 'Fetch.requestPaused') this.#stopped?.(params.requestId);
  }

  async evaluate(expression) {
    const options = { expression, awaitPromise: true, returnByValue: true, userGesture: true };
    const { result, exceptionDetails: wrong } = await this.send('Runtime.evaluate', options);
    if (wrong) throw new Error(wrong.exception?.description ?? wrong.text);
    return result.value;
  }

  /** Waits until `expression` is true in the page, across the navigations on the way. */
  async waitFor(expression, ms = 10_000) {
    const until = Date.now() + ms;
    for (;;) {
      // Between two documents there is nothing to ask.
      const ready = `document.readyState === 'complete' && !!(${expression})`;
      if (await this.evaluate(ready).catch(() => false)) return;
      if (Date.now() > until) {
        const [where, text] = await Promise.all([this.url(), this.text()]);
        throw new Error(`waited in vain for ${expression} at ${where}:\n${text}`);
      }
      await pause(40);
    }
  }

  async goto(url) {
    // Only the tab in front may use passkeys, as in a browser with windows.
    await this.send('Page.bringToFront');
    const { errorText } = await this.send('Page.navigate', { url });
    if (errorText && errorText !== 'net::ERR_ABORTED') throw new Error(`${url}: ${errorText}`);
    await this.waitFor(`location.href !== 'about:blank'`);
  }

  async arrives(path) {
    await this.waitFor(`location.pathname === ${JSON.stringify(path)}`);
  }

  async click(selector) {
    await this.send('Page.bringToFront');
    await this.evaluate(`document.querySelector(${JSON.stringify(selector)}).click()`);
  }

  /**
   * Presses the button to sign in with a passkey, and puts a finger on the authenticator for it.
   * Any sooner, and the finger would answer what the browser offers by itself. Any later, and it
   * would come too late: this authenticator looks for a finger once, as it is asked. So the page's
   * question to the service waits for the finger.
   */
  async touch(selector) {
    const stopped = new Promise((resolve) => (this.#stopped = resolve));
    await this.send('Fetch.enable', { patterns: [{ urlPattern: '*/passkey/options' }] });
    await this.click(selector);
    const requestId = await stopped;
    await this.presence(true);
    await this.send('Fetch.continueRequest', { requestId });
    await this.send('Fetch.disable');
  }

  async fill(selector, value) {
    await this.evaluate(`document.querySelector(${JSON.stringify(selector)}).focus()`);
    await this.evaluate('document.activeElement.select()');
    await this.send('Input.insertText', { text: value });
  }

  async press(key) {
    const code = { key, code: key, windowsVirtualKeyCode: { Enter: 13, Tab: 9 }[key] };
    const text = key === 'Enter' ? '\r' : undefined;
    await this.send('Input.dispatchKeyEvent', { type: 'keyDown', text, ...code });
    await this.send('Input.dispatchKeyEvent', { type: 'keyUp', ...code });
  }

  url() {
    return this.evaluate('location.href');
  }

  text() {
    return this.evaluate('document.body.innerText');
  }

  /** Whether a finger is on the authenticator whenever it asks for one. */
  presence(enabled) {
    const { authenticatorId } = this;
    const method = 'WebAuthn.setAutomaticPresenceSimulation';
    return this.send(method, { authenticatorId, enabled });
  }

  async passkeys() {
    const { authenticatorId } = this;
    return (await this.send('WebAuthn.getCredentials', { authenticatorId })).credentials;
  }

  forgetCookies() {
    return this.send('Network.clearBrowserCookies');
  }
}
