//! Small drawings, all by one pen: 24 by 24, with a line 1.7 wide.

use maud::Html;

macro_rules! icons {
    ($($name:ident = $path:literal;)*) => {
        $(pub const $name: Html = Html::from_already_escaped_const(concat!(
            r#"<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" "#,
            r#"stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" "#,
            r#"aria-hidden="true"><path d=""#, $path, r#""/></svg>"#,
        ));)*
    };
}

icons! {
    ADD = "M12 5v14m-7-7h14";
    BACK = "M19.5 12h-15M10 6.5 4.5 12l5.5 5.5";
    COMPUTER = "M6.3 5h11.4a1.8 1.8 0 0 1 1.8 1.8v8.7h-15V6.8A1.8 1.8 0 0 1 6.3 5ZM2.5 19h19";
    EYE = "M2.8 12S6.3 5.8 12 5.8 21.2 12 21.2 12 17.7 18.2 12 18.2 2.8 12 2.8 12ZM12 14.8a2.8 2.8 0 1 0 0-5.6 2.8 2.8 0 0 0 0 5.6Z";
    LINK = "M10.3 13.7a3.9 3.9 0 0 0 5.5 0l3.1-3.1a3.9 3.9 0 0 0-5.5-5.5l-1.2 1.2m1.5 4a3.9 3.9 0 0 0-5.5 0l-3.1 3.1a3.9 3.9 0 0 0 5.5 5.5l1.2-1.2";
    ON = "M4.5 12h15M14 6.5l5.5 5.5-5.5 5.5";
    PASSKEY = "M5 14.5V12a7 7 0 0 1 14 0v1.2c0 1.5-.1 2.9-.4 4.3M8.5 18.8c.4-1.5.5-3 .5-4.6V12a3 3 0 0 1 6 0v1.8c0 2.2-.3 4.3-.9 6.3M12 12v2.2c0 2.3-.3 4.4-1 6.5";
    PASSWORD = "M5.5 7h13A2.5 2.5 0 0 1 21 9.5v5a2.5 2.5 0 0 1-2.5 2.5h-13A2.5 2.5 0 0 1 3 14.5v-5A2.5 2.5 0 0 1 5.5 7Zm2.3 5h.01M12 12h.01m4.19 0h.01";
    PERSON = "M12 12a3.7 3.7 0 1 0 0-7.4 3.7 3.7 0 0 0 0 7.4Zm-7.3 7.6c.6-2.9 3.5-4.6 7.3-4.6s6.7 1.7 7.3 4.6";
    PHONE = "M9 3h6a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H9a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Zm2 14.8h2";
    SIGN_OUT = "M13.5 4.5h-7v15h7M10.5 12h10.3m-3.6-3.6 3.6 3.6-3.6 3.6";
    START = "M4 11.3 12 4.7l8 6.6M6.3 9.7v9.6h11.4V9.7";
    STAY = "M5 12.8 9.6 17.3 19 7";
}
