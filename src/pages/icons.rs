//! Small drawings, all by one pen: 24 by 24, with a line 1.7 wide.

use maud::{Html, html};

macro_rules! icons {
    ($($(#[$doc:meta])* $name:ident = $path:literal;)*) => {
        $($(#[$doc])* pub const $name: Html = Html::from_already_escaped_const(concat!(
            r#"<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" "#,
            r#"stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" "#,
            r#"aria-hidden="true"><path d=""#, $path, r#""/></svg>"#,
        ));)*
    };
}

icons! {
    KEY = "M11.5 12.5a4.5 4.5 0 1 1-6.36 6.36 4.5 4.5 0 0 1 6.36-6.36ZM11.5 12.5 20 4m-3.6 3.6 2.9 2.9m-5.7-.1 2 2";
    MAIL = "M5.5 5.5h13a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2v-9a2 2 0 0 1 2-2ZM4 7l8 6 8-6";
    LOCK = "M7.5 10.5V8a4.5 4.5 0 0 1 9 0v2.5M6.5 10.5h11a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2h-11a2 2 0 0 1-2-2v-6a2 2 0 0 1 2-2ZM12 14.4v2.2";
    EYE = "M2.8 12S6.3 5.8 12 5.8 21.2 12 21.2 12 17.7 18.2 12 18.2 2.8 12 2.8 12ZM12 14.8a2.8 2.8 0 1 0 0-5.6 2.8 2.8 0 0 0 0 5.6Z";
    PHONE = "M8.5 3.5h7a2 2 0 0 1 2 2v13a2 2 0 0 1-2 2h-7a2 2 0 0 1-2-2v-13a2 2 0 0 1 2-2ZM11 17.6h2";
    LAPTOP = "M6 5.5h12a1.5 1.5 0 0 1 1.5 1.5v8.5h-15V7A1.5 1.5 0 0 1 6 5.5ZM2.5 18.5h19";
    PLUS = "M12 5.5v13M5.5 12h13";
    NEXT = "m9.5 6 6 6-6 6";
    BACK = "m14.5 6-6 6 6 6";
    LEAVE = "M13.5 4.5H7a2 2 0 0 0-2 2v11a2 2 0 0 0 2 2h6.5M10.5 12h10M17 8.5l3.5 3.5-3.5 3.5";
    CHECK = "m5 12.5 4.5 4.5L19 7.5";
    WARNING = "M12 4 2.9 19.5h18.2ZM12 10v4.2M12 16.9v.01";
    CLOCK = "M12 20.5a8.5 8.5 0 1 0 0-17 8.5 8.5 0 0 0 0 17ZM12 7.5V12l3 2";
    CLOUD = "M7 18.5a4.3 4.3 0 0 1-.6-8.55 5.8 5.8 0 0 1 11.1-1.2A4.9 4.9 0 0 1 17 18.5Z";
    PERSON = "M12 11.5a3.8 3.8 0 1 0 0-7.6 3.8 3.8 0 0 0 0 7.6ZM4.8 20a7.2 7.2 0 0 1 14.4 0";
    /// An app is a door of its own.
    DOOR = "M6 20.5V10a6 6 0 0 1 12 0v10.5M3.8 20.5h16.4M14.8 13.4v.01";
    SWITCH = "M12 3.5v8M7 6.4a7.5 7.5 0 1 0 10 0";
}

/// The plate around the keyhole of the painted door.
pub fn star() -> Html {
    html! {
        svg.icon viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7"
            stroke-linejoin="round" aria-hidden="true" {
            path d="M10.98 3.95Q12 2 13.02 3.95L14.67 7.08Q15.23 8.15 16.43 8.35L19.91 8.95Q22.08 9.32 20.55 10.9L18.08 13.43Q17.23 14.3 17.4 15.5L17.91 19Q18.23 21.18 16.26 20.2L13.09 18.64Q12 18.1 10.91 18.64L7.74 20.2Q5.77 21.18 6.09 19L6.6 15.5Q6.77 14.3 5.92 13.43L3.45 10.9Q1.92 9.32 4.09 8.95L7.57 8.35Q8.77 8.15 9.33 7.08Z" {}
            path d="M12 9.3a2 2 0 0 1 1 3.75l.6 3.15h-3.2l.6-3.15a2 2 0 0 1 1-3.75Z"
                fill="currentColor" stroke="none" {}
        }
    }
}
