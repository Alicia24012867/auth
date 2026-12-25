//! What the pages look like. All of them are one column, made of three things: a title, lists whose
//! lines say something or do something, and a card for a form. Whoever isn't signed in gets a
//! single card, with the title in it.

pub mod account;
pub mod admin;
mod history;
mod icons;
mod parts;
pub mod signin;

use axum::response;
use maud::{DOCTYPE, Html, ToHtml, html};

use self::parts::{Title, leads, row};
use crate::{config::Config, web::assets::lasting};

/// The pages that the header leads an administrator to. Everyone else has the last of them alone,
/// and no header.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    People,
    Apps,
    Networks,
    Activity,
    Account,
}

const TABS: [(Tab, &str, &str); 5] = [
    (Tab::People, "/admin", "People"),
    (Tab::Apps, "/admin/apps", "Apps"),
    (Tab::Networks, "/admin/networks", "Networks"),
    (Tab::Activity, "/admin/activity", "Activity"),
    (Tab::Account, "/account", "Account"),
];

pub struct Page {
    title: String,
    /// Before the sign-in and on the way out, pages look different from those behind it.
    outside: bool,
    body: Html,
}

impl Page {
    /// One card: its title with a line about it, and what there is to choose or to fill in. The foot
    /// is for what is left to say.
    fn outside(title: impl Into<String>, line: Html, body: Html, foot: impl ToHtml) -> Page {
        let title = title.into();
        let body = html! {
            main {
                div.card { div.head { h1 { (title) } (line) } (body) }
                div.foot { (foot) }
            }
        };
        Page { title, outside: true, body }
    }

    /// A title with lists and cards below it, and for an administrator the way to the other pages.
    fn inside(tab: Tab, admin: bool, title: &Title, body: impl ToHtml) -> Page {
        let body = html! {
            @if admin {
                nav {
                    @for (this, href, name) in TABS {
                        a href=(href) aria-current=[(this == tab).then_some("true")] { (name) }
                    }
                }
            }
            main { (title) (body) }
        };
        Page { title: title.words.clone(), outside: false, body }
    }

    /// The whole page, as a browser gets it.
    pub fn show(self, config: &Config) -> response::Html<String> {
        let markup = html! {
            (DOCTYPE)
            html lang="en" class=(if self.outside { "outside" } else { "inside" }) {
                head {
                    meta charset="utf-8";
                    meta name="viewport" content="width=device-width, initial-scale=1";
                    meta name="color-scheme" content="light dark";
                    meta name="robots" content="noindex, nofollow";
                    title { (self.title) " · " (config.rp_name) }
                    link rel="icon" href=(lasting("favicon.svg")) type="image/svg+xml";
                    link rel="stylesheet" href=(lasting("style.css"));
                    script src=(lasting("auth.js")) defer {}
                }
                body { (self.body) }
            }
        };
        response::Html(markup.into_string())
    }
}

/// What went wrong, on a page of its own.
pub fn trouble(message: &str) -> Page {
    let on = row(leads("/", "Go to the start page")).icon(icons::START);
    Page::outside("That didn’t work", html! { p { (message) } }, html! { ul.rows { (on) } }, "")
}
