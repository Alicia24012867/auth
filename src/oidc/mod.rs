//! OpenID Connect, for the applications: a small part of it, and that part strictly.
//!
//! Applications belong to the site, so there is one way for all of them: the authorization code
//! flow, always with PKCE, tokens signed with RS256, and sign-outs that every application hears of.
//! Everything else in the standard is refused, not half supported.
//!
//! - authorize.rs: an application sends someone here, and they go back with a code.
//! - token.rs: the application trades the code for tokens, and uses and returns them.
//! - logout.rs: someone signs out, from an application or here, and the others hear of it.
//! - keys.rs: the keys, and the tokens signed with them.

pub mod authorize;
pub mod keys;
pub mod logout;
pub mod token;

use axum::{
    Json, Router,
    extract::State,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};

use crate::{Auth, web::signin};

/// What applications may ask to know. `offline_access` is a formality: whether an application gets
/// refresh tokens is a setting of its own.
pub const SCOPES: [&str; 5] = ["openid", "offline_access", "profile", "email", "groups"];

/// What applications lead people to, and what their servers talk to. The pages that people see on
/// the way are in web/.
pub fn routes() -> Router<Auth> {
    Router::new()
        .route("/.well-known/openid-configuration", get(discovery))
        .route("/jwks", get(jwks))
        .route("/token", post(token::token))
        .route("/token/revocation", post(token::revoke))
        .route("/me", get(token::userinfo).post(token::userinfo))
        .route("/auth", get(authorize::authorize).post(authorize::by_form))
        .route("/session/end", get(signin::end_session).post(logout::by_form))
}

async fn discovery(State(auth): State<Auth>) -> Json<Value> {
    let url = |path: &str| auth.config.url(path);
    Json(json!({
        "issuer": auth.config.issuer,
        "authorization_endpoint": url("/auth"),
        "token_endpoint": url("/token"),
        "userinfo_endpoint": url("/me"),
        "jwks_uri": url("/jwks"),
        "revocation_endpoint": url("/token/revocation"),
        "end_session_endpoint": url("/session/end"),
        "scopes_supported": SCOPES,
        "claims_supported": ["sub", "name", "groups", "email", "email_verified", "sid",
            "auth_time", "amr", "iss", "aud", "exp", "iat", "nonce"],
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["RS256"],
        "token_endpoint_auth_methods_supported": ["client_secret_basic", "none"],
        "revocation_endpoint_auth_methods_supported": ["client_secret_basic", "none"],
        "code_challenge_methods_supported": ["S256"],
        "prompt_values_supported": ["none", "login", "consent", "select_account"],
        "authorization_response_iss_parameter_supported": true,
        "backchannel_logout_supported": true,
        "backchannel_logout_session_supported": true,
        "claims_parameter_supported": false,
        "request_parameter_supported": false,
        "request_uri_parameter_supported": false,
    }))
}

async fn jwks(State(auth): State<Auth>) -> Json<Value> {
    Json(auth.keys.public.clone())
}

/// An error as OAuth words it, for an application to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused(pub &'static str, pub &'static str);

impl IntoResponse for Refused {
    fn into_response(self) -> Response {
        let Refused(error, description) = self;
        let body = Json(json!({ "error": error, "error_description": description }));
        match error {
            "invalid_client" => {
                let ask = [(header::WWW_AUTHENTICATE, HeaderValue::from_static("Basic"))];
                (StatusCode::UNAUTHORIZED, ask, body).into_response()
            }
            "server_error" => (StatusCode::INTERNAL_SERVER_ERROR, body).into_response(),
            _ => (StatusCode::BAD_REQUEST, body).into_response(),
        }
    }
}

impl From<anyhow::Error> for Refused {
    fn from(error: anyhow::Error) -> Refused {
        eprintln!("error: {error:?}");
        Refused("server_error", "Something went wrong here.")
    }
}
