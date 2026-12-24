// What the pages can't do as plain forms: passkeys, and the small comforts around them.
(() => {
  const all = (selector, work) => document.querySelectorAll(selector).forEach(work);
  const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
  const oops = 'Something went wrong. Please try again.';

  // Each way to sign in has a line of its own, where it says how it goes.
  const say = (from, text, bad = false) => {
    const line = from.closest('.way')?.querySelector('[data-status]');
    if (!line) return;
    line.textContent = text;
    line.classList.toggle('bad', bad);
    settle();
  };

  // The keyboard of a phone covers half a form, and Safari takes every touch in the strip above it
  // for its own bar. So the page moves on until the button is clear of both, and what is said below
  // it, if the field that they are writing in can stay in view.
  const view = window.visualViewport;
  const makeRoom = () => {
    const field = document.activeElement;
    const line = field?.form?.querySelector('[data-status]');
    const last = line?.textContent ? line : field?.form?.querySelector('[type="submit"]');
    if (!last || !view || view.scale > 1.01 || innerHeight - view.height < 100) return;
    // Browsers don't agree on what their positions start from, only on where the page does.
    const seen = scrollY - view.pageTop;
    const hidden = last.getBoundingClientRect().bottom + 14 + seen - view.height;
    const room = field.getBoundingClientRect().top - 40 + seen;
    if (hidden > 1 && hidden < room) {
      // Not scrollIntoView: in Safari it knows nothing of the keyboard.
      scrollBy({ top: hidden, behavior: still ? 'auto' : 'smooth' });
    }
  };
  // Only once the browser's own scrolling is over.
  let settling;
  const settle = () => {
    clearTimeout(settling);
    settling = setTimeout(makeRoom, 350);
  };
  view?.addEventListener('resize', settle);
  document.addEventListener('focusin', settle);

  // Every answer is JSON: where to go next, or what is wrong.
  const post = async (url, body) => {
    const json = !(body instanceof URLSearchParams);
    const response = await fetch(url, {
      method: 'POST',
      headers: { accept: 'application/json', ...(json && { 'content-type': 'application/json' }) },
      body: json ? JSON.stringify(body) : body,
    });
    const answer = await response.json().catch(() => ({}));
    if (!response.ok) throw new Error(answer.error || oops);
    return answer;
  };

  // The door in the painting opens before the page goes on to what is beyond it, unless the next page
  // has a door too. On a phone it is at the top of the page, out of sight for whoever has just written
  // in the form, so the keyboard goes and the page moves up.
  const go = async (place) => {
    const door = document.querySelector('[data-door="shut"]');
    if (door && !/^\/(login|welcome)\b/.test(place)) {
      door.dataset.door = 'opens';
      if (!still) {
        document.activeElement?.blur();
        scrollTo({ top: 0, behavior: 'smooth' });
        await new Promise((resolve) => setTimeout(resolve, 1700));
      }
    }
    location.assign(place);
  };

  // A page that comes back just as they left it may not be true any more: the letter has been used,
  // or they have signed out since.
  addEventListener('pageshow', (event) => event.persisted && location.reload());

  // Passkeys travel as JSON, their bytes as base64url. New browsers translate it themselves.
  const passkeys = window.PublicKeyCredential;
  const bytes = (text) =>
    Uint8Array.from(atob(text.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0));
  const text = (buffer) =>
    btoa(String.fromCharCode(...new Uint8Array(buffer)))
      .replace(/\+/g, '-')
      .replace(/\//g, '_')
      .replace(/=/g, '');
  const named = (list = []) => list.map((one) => ({ ...one, id: bytes(one.id) }));
  const toMake = (options) =>
    passkeys.parseCreationOptionsFromJSON?.(options) ?? {
      ...options,
      challenge: bytes(options.challenge),
      user: { ...options.user, id: bytes(options.user.id) },
      excludeCredentials: named(options.excludeCredentials),
    };
  const toUse = (options) =>
    passkeys.parseRequestOptionsFromJSON?.(options) ?? {
      ...options,
      challenge: bytes(options.challenge),
      allowCredentials: named(options.allowCredentials),
    };
  const toJson = (key) => {
    const { response } = key;
    const answer = { clientDataJSON: text(response.clientDataJSON) };
    if (response.attestationObject) {
      answer.attestationObject = text(response.attestationObject);
      answer.transports = response.getTransports?.() ?? [];
    } else {
      answer.authenticatorData = text(response.authenticatorData);
      answer.signature = text(response.signature);
      answer.userHandle = response.userHandle && text(response.userHandle);
    }
    return { id: key.id, rawId: text(key.rawId), type: key.type, response: answer };
  };

  const explain = (error) => {
    if (error?.name === 'NotAllowedError') return 'The passkey was cancelled, or took too long.';
    if (error?.name === 'InvalidStateError') return 'This device already has a passkey for you.';
    return error?.message || oops;
  };

  // Returns what is left to do once the browser has its answer.
  const ask = async ({ at, passkey, next }, how) => {
    const { asked, options, redirect } = await post(`${at}/options`, {});
    // They have to show who they are first.
    if (redirect) return location.assign(redirect);
    const key =
      passkey === 'make'
        ? await navigator.credentials.create({ publicKey: toMake(options) })
        : await navigator.credentials.get({ publicKey: toUse(options), ...how });
    return () => post(`${at}/verify`, { asked, answer: toJson(key), next });
  };

  // The email field offers passkeys along with saved passwords, where browsers can do that. They do
  // one thing with passkeys at a time, so the offer gives way to a button, and comes back after it.
  let waiting;
  const offer = async () => {
    const button = document.querySelector('[data-passkey="use"]');
    const field = document.querySelector('[autocomplete~="webauthn"]');
    if (!button || !field || !(await passkeys?.isConditionalMediationAvailable?.())) return;
    const { signal } = (waiting = new AbortController());
    const verify = await ask(button.dataset, { mediation: 'conditional', signal }).catch(() => {});
    if (!verify) return;
    try {
      say(button, 'Signing in…');
      await go((await verify()).redirect);
    } catch (error) {
      say(button, explain(error), true);
      offer();
    }
  };
  offer();

  all('[data-passkey]', (button) => {
    if (!passkeys) {
      button.hidden = true;
      button.parentElement.querySelector('[data-no-passkey]').hidden = false;
      return;
    }
    button.addEventListener('click', async () => {
      waiting?.abort();
      button.disabled = true;
      say(button, '');
      try {
        const verify = await ask(button.dataset);
        if (!verify) return;
        say(button, button.dataset.passkey === 'make' ? 'Saving your passkey…' : 'Signing in…');
        const { redirect } = await verify();
        say(button, 'You’re in.');
        await go(redirect);
      } catch (error) {
        say(button, explain(error), true);
        button.disabled = false;
        offer();
      }
    });
  });

  all('form[data-send]', (form) =>
    form.addEventListener('submit', async (event) => {
      event.preventDefault();
      const button = event.submitter ?? form.querySelector('[type="submit"]');
      const fields = new URLSearchParams(new FormData(form));
      button.disabled = true;
      say(form, 'One moment…');
      try {
        const { redirect } = await post(form.action, fields);
        say(form, '');
        await go(redirect);
      } catch (error) {
        say(form, error.message || oops, true);
        button.disabled = false;
      }
    }),
  );

  all('[data-peek]', (button) => {
    const field = button.parentElement.querySelector('input');
    button.hidden = false;
    button.addEventListener('click', () => {
      const shown = field.type === 'password';
      field.type = shown ? 'text' : 'password';
      button.setAttribute('aria-pressed', shown);
      field.focus();
    });
  });

  // What can't be undone asks for a second press, and forgets the first one after a while.
  all('[data-sure]', (button) => {
    const words = button.innerHTML;
    let timer;
    const calm = () => {
      clearTimeout(timer);
      button.classList.remove('sure');
      button.innerHTML = words;
    };
    button.addEventListener('click', (event) => {
      if (button.classList.contains('sure')) return;
      event.preventDefault();
      button.classList.add('sure');
      button.textContent = 'Really?';
      timer = setTimeout(calm, 4000);
    });
    button.addEventListener('blur', calm);
  });

  all('[data-copy]', (button) =>
    button.addEventListener('click', async () => {
      const field = button.parentElement.querySelector('input');
      field.select();
      try {
        await navigator.clipboard.writeText(field.value);
      } catch {
        document.execCommand('copy');
      }
      button.textContent = 'Copied';
    }),
  );
})();
