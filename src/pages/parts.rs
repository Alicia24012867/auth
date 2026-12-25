//! What pages are made of: titles, the lines of lists, and fields.

use maud::{Html, Output, ToHtml, html};

use super::icons;
use crate::{web::signin::password_hint, when};

/// Between two things that a line says. Where the line breaks, it stays with the first.
pub const DOT: &str = "\u{a0}· ";

/// The title of a page behind the sign-in.
#[derive(Default)]
pub struct Title {
    pub words: String,
    back: Html,
    avatar: Html,
    line: Html,
    action: Html,
}

pub fn title(words: impl Into<String>) -> Title {
    Title { words: words.into(), ..Title::default() }
}

impl Title {
    /// The page that this one belongs to, and the way back there.
    pub fn under(self, (href, name): (&str, &str)) -> Title {
        Title { back: html! { a.back href=(href) { (icons::BACK) (name) } }, ..self }
    }

    /// Someone's name.
    pub fn person(self) -> Title {
        Title { avatar: avatar(&self.words), ..self }
    }

    /// What there is to say about all of the page.
    pub fn line(self, line: impl ToHtml) -> Title {
        Title { line: line.to_html(), ..self }
    }

    /// The one thing to do that matters most.
    pub fn action(self, action: Html) -> Title {
        Title { action, ..self }
    }
}

impl ToHtml for Title {
    fn append_html_to(&self, output: &mut Output) {
        output.push(html! {
            (self.back)
            div.title {
                (self.avatar)
                div { h1 { (self.words) } p { (self.line) } }
                (self.action)
            }
        });
    }
}

/// Whoever has no picture is a letter.
pub fn avatar(name: &str) -> Html {
    let first = name.chars().next().map(|first| first.to_uppercase().to_string());
    html! { span.avatar aria-hidden="true" { (first.unwrap_or_default()) } }
}

/// A part of a page: its title, what there is to say about all of it, and a list.
pub fn part(title: &str, about: &str, list: Html) -> Html {
    html! { section { h2 { (title) } p { (about) } (list) } }
}

/// A line of a list.
#[derive(Default)]
pub struct Row {
    icon: Html,
    name: Html,
    about: Html,
    end: Html,
}

/// `name` is what the line is about, or what it does.
pub fn row(name: impl ToHtml) -> Row {
    Row { name: name.to_html(), ..Row::default() }
}

impl Row {
    /// A drawing or an avatar before it.
    pub fn icon(self, icon: Html) -> Row {
        Row { icon, ..self }
    }

    /// What there is to say about it.
    pub fn about(self, about: impl ToHtml) -> Row {
        Row { about: about.to_html(), ..self }
    }

    /// A button, or a word at the end.
    pub fn end(self, end: impl ToHtml) -> Row {
        Row { end: end.to_html(), ..self }
    }
}

impl ToHtml for Row {
    fn append_html_to(&self, output: &mut Output) {
        output.push(html! {
            li {
                (self.icon)
                div { div { (self.name) } div.about { (self.about) } }
                (self.end)
            }
        });
    }
}

/// The name of a line that leads to a page, wherever on it someone presses.
pub fn leads(href: &str, name: &str) -> Html {
    html! { a.whole href=(href) { (name) } }
}

/// The name of a line that is there only to do something, and leads to where it is done.
pub fn does(href: &str, name: &str) -> Html {
    html! { a.whole.act href=(href) { (name) } }
}

/// The same, where it is done at once.
pub fn does_now(action: &str, name: &str) -> Html {
    html! {
        form method="post" action=(action) { button.whole.act type="submit" { (name) } }
    }
}

/// A button that asks to be pressed twice, once there is a script to see to it.
pub fn sure_button(class: &str, action: &str, label: &str) -> Html {
    html! {
        form method="post" action=(action) {
            button class=(class) type="submit" data-sure { (label) }
        }
    }
}

/// The name of a line that makes a passkey, or signs in with one. The line stands in a `data-way`,
/// with a status.
pub struct Passkey<'a> {
    pub label: &'a str,
    /// Whether it makes one.
    pub makes: bool,
    /// The address that asks for it: /options and /verify under this one.
    pub at: &'a str,
    pub next: Option<&'a str>,
}

impl ToHtml for Passkey<'_> {
    fn append_html_to(&self, output: &mut Output) {
        let (what, busy) =
            if self.makes { ("make", "Saving…") } else { ("use", "Signing in…") };
        output.push(html! {
            button.whole.act type="button" data-passkey=(what) data-at=(self.at)
                data-next=[self.next] data-busy=(busy) { (self.label) }
        });
    }
}

/// Where it says what went wrong. How it goes is said by what was pressed, in the words of its
/// `data-busy`, and only read from here.
pub fn status(trouble: Option<&str>) -> Html {
    html! { p.status.bad[trouble.is_some()] data-status role="status" { (trouble.unwrap_or_default()) } }
}

/// A field with its name in the outline, and what there is to say about it below. A control that
/// can be empty has a placeholder, so that the name can lie in it until there is something else.
pub fn field(name: &str, control: Html, hint: impl ToHtml) -> Html {
    html! { div.field { label { (control) span { (name) } } p.hint { (hint) } } }
}

/// The fields for an email and a password, and what is wrong with them.
pub struct Credentials<'a> {
    pub email: &'a str,
    /// Whose they are is known, so only the password is asked for.
    pub known: bool,
    /// The password is a new one, and comes with a hint.
    pub new: bool,
    /// They are ready to be written in as the page comes.
    pub focus: bool,
    pub trouble: Option<&'a str>,
}

impl ToHtml for Credentials<'_> {
    fn append_html_to(&self, output: &mut Output) {
        let Credentials { email, known, new, focus, trouble } = *self;
        let (mail, word) =
            if new { ("email", "new-password") } else { ("username webauthn", "current-password") };
        let at_word = focus && (known || !email.is_empty());
        let address = html! {
            input name="email" type="email" value=(email) autocomplete=(mail) required
                maxlength="120" autocapitalize="none" spellcheck="false" placeholder=" "
                autofocus[focus && !at_word];
        };
        output.push(html! {
            @if known {
                // For the browser, which keeps passwords by their names.
                input name="email" type="email" value=(email) autocomplete="username" hidden;
            } @else {
                (field("Email", address, ""))
            }
            div.field {
                label {
                    input name="password" type="password" autocomplete=(word) required
                        maxlength="128" placeholder=" "
                        aria-describedby=[new.then_some("password-hint")] autofocus[at_word];
                    span { @if new { "New password" } @else { "Password" } }
                }
                button type="button" data-peek hidden aria-pressed="false"
                    aria-label="Show the password" { (icons::EYE) }
                @if new { p.hint #password-hint { (password_hint()) } }
                (status(trouble))
            }
        });
    }
}

/// A moment, as people say it, with the exact time to look at.
pub fn moment(at: i64, words: &str) -> Html {
    html! { time datetime=(when::machine(at)) title=(when::time(at)) { (words) } }
}

pub fn ago(at: i64) -> Html {
    moment(at, &when::ago(at))
}
