import type { Config } from './config.ts';
import { lasting } from './static.ts';

/** Markup that is already safe to send, unlike a plain string, which html`` escapes. */
export class Html {
  readonly value: string;
  constructor(value: string) {
    this.value = value;
  }
  toString() {
    return this.value;
  }
}

const entities: Record<string, string> = {
  '&': '&amp;',
  '<': '&lt;',
  '>': '&gt;',
  '"': '&quot;',
  "'": '&#39;',
};

export const escapeHtml = (text: string) => text.replace(/[&<>"']/g, (c) => entities[c]!);

function render(value: unknown): string {
  if (value instanceof Html) return value.value;
  if (Array.isArray(value)) return value.map(render).join('');
  if (value === null || value === undefined || value === false) return '';
  return escapeHtml(String(value));
}

/** Markup made elsewhere and known to be safe, such as the provider's own logout form. */
export const trusted = (markup: string) => new Html(markup);

/** A template whose values are escaped, unless they are Html themselves. */
export function html(strings: TemplateStringsArray, ...values: unknown[]): Html {
  let out = strings[0]!;
  values.forEach((value, i) => (out += render(value) + strings[i + 1]!));
  return new Html(out);
}

const icon = (path: string) =>
  html`<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${path}"/></svg>`;

/** The name on every page: that of the domain, whose apps all sign people in here. */
export const brandName = (config: Config) => config.rpName.split('.')[0]!;

/** The plate around the keyhole of the painted door. */
const star = html`<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round" aria-hidden="true"><path d="M10.98 3.95Q12 2 13.02 3.95L14.67 7.08Q15.23 8.15 16.43 8.35L19.91 8.95Q22.08 9.32 20.55 10.9L18.08 13.43Q17.23 14.3 17.4 15.5L17.91 19Q18.23 21.18 16.26 20.2L13.09 18.64Q12 18.1 10.91 18.64L7.74 20.2Q5.77 21.18 6.09 19L6.6 15.5Q6.77 14.3 5.92 13.43L3.45 10.9Q1.92 9.32 4.09 8.95L7.57 8.35Q8.77 8.15 9.33 7.08Z"/><path d="M12 9.3a2 2 0 0 1 1 3.75l.6 3.15h-3.2l.6-3.15a2 2 0 0 1 1-3.75Z" fill="currentColor" stroke="none"/></svg>`;
export const key = icon(
  'M11.5 12.5a4.5 4.5 0 1 1-6.36 6.36 4.5 4.5 0 0 1 6.36-6.36ZM11.5 12.5 20 4m-3.6 3.6 2.9 2.9m-5.7-.1 2 2',
);
export const envelope = icon(
  'M5.5 5.5h13a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2v-9a2 2 0 0 1 2-2ZM4 7l8 6 8-6',
);

/** How the door in the painting stands. One that opens or closes does so as the page comes. */
export type Door = 'shut' | 'opens' | 'open' | 'closes';

/** One of the pictures of public/, by day or by night as the system is set. */
export function picture(name: 'door' | 'leaf' | 'beyond', priority: 'high' | 'low' = 'low') {
  const at = (time: 'day' | 'night', kind: 'avif' | 'webp') => lasting(`${name}-${time}.${kind}`);
  return html`<picture class="${name}">
<source srcset="${at('night', 'avif')}" type="image/avif" media="(prefers-color-scheme: dark)">
<source srcset="${at('night', 'webp')}" type="image/webp" media="(prefers-color-scheme: dark)">
<source srcset="${at('day', 'avif')}" type="image/avif">
<img src="${at('day', 'webp')}" alt="" fetchpriority="${priority}">
</picture>`;
}

/**
 * The painting behind the sign-in pages: a door in the clouds, shut to whoever isn't signed in. Over
 * the painted door lies a real one: its leaf turns on its hinges, and beyond it other doors stand on
 * islands in the sky, as many as there are apps to come.
 */
const painting = (door: Door) =>
  html`<div class="painting" data-door="${door}">${picture('door', 'high')}<b class="spill"></b><div class="doorway">${picture('beyond')}<b></b>${picture('leaf')}</div><div class="gust"><i></i><i></i><i></i><i></i><i></i><i></i><i></i></div></div>`;

export type Page = {
  title: string;
  body: Html;
  /** The admin pages are wider than the sign-in cards, and have a band of sky for the painting. */
  wide?: boolean;
  /** The door in the painting: open to whoever is signed in, and shut unless a page says so. */
  door?: Door;
  /** Pages with passkey buttons load the WebAuthn helper. */
  passkeys?: boolean;
  /** Pages with copy buttons. */
  copy?: boolean;
};

/** A whole page. The browser's own bar takes the colour at the top of it. */
export function layout(config: Config, page: Page): string {
  return `<!doctype html>${html`<html lang="en"${!page.wide && html` class="at-door"`}>
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<meta name="color-scheme" content="light dark">
<meta name="theme-color" content="${page.wide ? '#ffffff' : '#58a3fc'}" media="(prefers-color-scheme: light)">
<meta name="theme-color" content="${page.wide ? '#111e33' : '#010f42'}" media="(prefers-color-scheme: dark)">
<meta name="robots" content="noindex, nofollow">
<title>${page.title} · ${config.rpName}</title>
<link rel="icon" href="/static/favicon.svg" type="image/svg+xml">
<link rel="stylesheet" href="/static/fonts.css">
<link rel="stylesheet" href="/static/style.css">
${page.passkeys && html`<script src="/static/webauthn.js" defer></script>`}
${(page.passkeys || page.copy) && html`<script src="/static/auth.js" defer></script>`}
</head>
<body>
<div class="${page.wide ? 'sky sky-band' : 'sky'}" aria-hidden="true">
${!page.wide && painting(page.door ?? 'shut')}
<i></i><i></i><i></i><i></i><i></i>
</div>
<header class="site-header">
${!page.wide && html`<div class="edge"></div>`}
<div class="header-inner">
<a class="brand" href="/"><span class="brand-symbol">${star}</span><span>${brandName(config)}<span class="brand-dot">.</span></span></a>
<span class="brand-note">Accounts</span>
</div>
</header>
<main class="${page.wide ? 'page page-wide' : 'page'}">
${page.body}
</main>
</body>
</html>
`}`;
}

/** Dates as people read them, in the site's time zone. */
export function formatTime(seconds: number | null) {
  if (seconds === null) return '—';
  return new Date(seconds * 1000).toLocaleString('en-GB', {
    timeZone: 'Asia/Shanghai',
    day: 'numeric',
    month: 'short',
    year: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
  });
}

export function formatDate(seconds: number) {
  return new Date(seconds * 1000).toLocaleDateString('en-GB', {
    timeZone: 'Asia/Shanghai',
    day: 'numeric',
    month: 'long',
    year: 'numeric',
  });
}
