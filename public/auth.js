// What the pages can't do as plain forms: passkeys, and the small comforts around them.
(() => {
  const all = (selector, work) => document.querySelectorAll(selector).forEach(work);
  const oops = 'Something went wrong. Please try again.';
  const offline = () => {
    throw new Error('There is no connection. Please try again.');
  };

  // How it goes is said by the button itself. What went wrong has a line of its own, from where the
  // rest is read to whoever can't see the button.
  const tell = (way, words, wrong = false) => {
    const line = way.querySelector('[data-status]');
    line.textContent = words;
    line.classList.toggle('bad', wrong);
  };
  const names = new Map();
  const say = (button, words, wrong = false) => {
    if (!names.has(button)) names.set(button, button.textContent);
    // It stays as wide as it is, so that nothing beside it moves.
    const wide = wrong || button.matches('.whole') ? '' : `${button.offsetWidth}px`;
    button.style.width = wide;
    button.textContent = wrong ? names.get(button) : words;
    button.disabled = !wrong;
    tell(button.closest('[data-way]'), words, wrong);
    settle();
  };

  // The keyboard of a phone covers half a form, and Safari takes every touch in the strip above it
  // for its own bar. So the page moves on until the button is clear of both, if the field that they
  // are writing in can stay in view.
  const view = window.visualViewport;
  const makeRoom = () => {
    const field = document.activeElement;
    const button = field?.form?.querySelector('[type="submit"]');
    if (!button || !view || view.scale > 1.01 || innerHeight - view.height < 100) return;
    // Browsers don't agree on what their positions start from, only on where the page does.
    const seen = scrollY - view.pageTop;
    const hidden = button.getBoundingClientRect().bottom + 14 + seen - view.height;
    const room = field.getBoundingClientRect().top - 40 + seen;
    // Not scrollIntoView: in Safari it knows nothing of the keyboard.
    if (hidden > 1 && hidden < room) scrollBy(0, hidden);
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
    }).catch(offline);
    const answer = await response.json().catch(() => ({}));
    if (!response.ok) throw Object.assign(new Error(answer.error || oops), answer);
    return answer;
  };

  // A page that comes back just as they left it may not be true any more: the link has been used,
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

  const finish = async (button, verify) => {
    say(button, button.dataset.busy);
    try {
      const done = await verify();
      if (done) location.assign(done.redirect);
    } catch (error) {
      say(button, explain(error), true);
      offer();
    }
  };

  // The email field offers passkeys along with saved passwords, where browsers can do that. They do
  // one thing with passkeys at a time, so the offer gives way to a button, and comes back after it.
  let waiting;
  const offer = async () => {
    const field = document.querySelector('[autocomplete~="webauthn"]');
    const use = document.querySelector('[data-passkey="use"]');
    if (!field || !use || !(await passkeys?.isConditionalMediationAvailable?.())) return;
    const { signal } = (waiting = new AbortController());
    const verify = await ask(use.dataset, { mediation: 'conditional', signal }).catch(() => {});
    if (!verify) return;
    // Beside the passkey, and not in the form, is where they look for how it goes.
    if (!field.form.hidden) turn(field.form.querySelector('[data-turn]'));
    await finish(use, verify);
  };
  offer();

  // A card may hold the ways to go on and a form for one of them, and shows one of the two.
  const turn = (link) => {
    const way = document.getElementById(link.dataset.turn);
    link.closest('[data-way]').hidden = true;
    way.hidden = false;
    tell(way, '');
    return way;
  };
  all('[data-turn]', (link) =>
    link.addEventListener('click', (event) => {
      event.preventDefault();
      const first = turn(link).querySelector('input:not([type="hidden"], [hidden]), .whole');
      // Safari would mark it after a touch as well, as if it were chosen.
      first.focus({ focusVisible: !event.detail });
    }),
  );

  all('[data-passkey]', (button) => {
    if (!passkeys) {
      const way = button.closest('[data-way]');
      const others = way.querySelectorAll('.whole:not([data-passkey]), .filled');
      button.closest('li').hidden = true;
      if (!others.length) {
        const only = 'This browser can’t use passkeys. Safari, Chrome, Edge and Firefox can.';
        say(button, only, true);
      } else if (others.length === 1 && others[0].dataset.turn) {
        // With a single way left, there is nothing to choose.
        turn(others[0]).querySelector('[data-turn]').hidden = true;
      }
      return;
    }
    button.addEventListener('click', () => {
      waiting?.abort();
      finish(button, async () => (await ask(button.dataset))?.());
    });
  });

  all('form[data-send]', (form) =>
    form.addEventListener('submit', async (event) => {
      event.preventDefault();
      const button = event.submitter ?? form.querySelector('[type="submit"]');
      const fields = new URLSearchParams(new FormData(form));
      say(button, button.dataset.busy);
      try {
        location.assign((await post(form.action, fields)).redirect);
      } catch (error) {
        // Below the field that it is about, which is the password unless it says so.
        const field = form.elements[error.field ?? 'password']?.closest('.field');
        field?.append(form.querySelector('[data-status]'));
        say(button, error.message || oops, true);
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
    const words = button.textContent;
    let timer;
    const calm = () => {
      clearTimeout(timer);
      button.classList.remove('sure');
      button.textContent = words;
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
      const field = button.form.querySelector('input');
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
