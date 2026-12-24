//! Serves a program's own web interface to the browser on the same computer,
//! and to nobody else (SDK-D16 §5, SDK-D26 §3.4).
//!
//! Every web page the person visits and every user of the computer can reach
//! a port on it. So the shell
//!
//! - listens on `127.0.0.1` only, on a random port;
//! - answers only requests whose `Host` is exactly that address, which stops
//!   a foreign name that was pointed at it (DNS rebinding);
//! - refuses requests of other pages by `Origin` and `Sec-Fetch-Site`, and
//!   never allows them with CORS;
//! - gives the program's own routes only to a page with a session. The page
//!   gets one for the token in the address that [`Tokens::address`] makes.
//!   That token works once and for a minute. The session is a header, not a
//!   cookie: a browser sends cookies to every port of a computer.
//!
//! What the interface consists of is compiled in and has no secrets: anybody
//! on the computer can read it. A program that runs with the person's own
//! rights is not kept out.

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use circlepost_core::encoding::Id16;
use circlepost_core::rng::OsRng;
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;

/// The header with the session.
pub const SESSION_HEADER: &str = "circlepost-session";
/// How long a token waits for the browser.
pub const TOKEN_LIFETIME: Duration = Duration::from_secs(60);

/// One file of the interface, compiled in.
#[derive(Clone, Copy, Debug)]
pub struct File {
    /// Without a leading `/`; `index.html` is also the page itself.
    pub name: &'static str,
    pub media_type: &'static str,
    pub content: &'static [u8],
}

#[derive(Default)]
struct Access {
    tokens: Vec<(Id16, Instant)>,
    sessions: Vec<Id16>,
}

impl Access {
    fn redeem(&mut self, token: &str) -> Option<Id16> {
        self.tokens.retain(|(_, until)| Instant::now() < *until);
        let i = self.tokens.iter().position(|(t, _)| same(&t.text(), token))?;
        self.tokens.remove(i);
        let session = Id16::random(&mut OsRng);
        self.sessions.push(session);
        Some(session)
    }

    fn admits(&self, session: &str) -> bool {
        self.sessions.iter().any(|s| same(&s.text(), session))
    }
}

/// Compares without telling by its duration where the first difference is.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |different, (a, b)| different | (a ^ b)) == 0
}

/// Makes addresses that let a browser in.
#[derive(Clone)]
pub struct Tokens {
    port: u16,
    access: Arc<Mutex<Access>>,
}

impl Tokens {
    /// An address with a fresh token. Whoever opens it first within
    /// [`TOKEN_LIFETIME`] gets a session. Do not pass it to another program as
    /// an argument: other users can read those. The token is behind the `#`,
    /// which a browser sends to no server.
    pub fn address(&self) -> String {
        let token = Id16::random(&mut OsRng);
        self.access().tokens.push((token, Instant::now() + TOKEN_LIFETIME));
        format!("http://127.0.0.1:{}/#{token}", self.port)
    }

    fn access(&self) -> std::sync::MutexGuard<'_, Access> {
        self.access.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A port of this computer that is not served yet.
pub struct Shell {
    listener: TcpListener,
    tokens: Tokens,
}

impl Shell {
    pub async fn bind() -> io::Result<Self> {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).await?;
        let port = listener.local_addr()?.port();
        Ok(Shell { listener, tokens: Tokens { port, access: Arc::default() } })
    }

    pub fn tokens(&self) -> Tokens {
        self.tokens.clone()
    }

    /// Serves until the future is dropped. `routes` are the program's own,
    /// under `/api`, for pages with a session.
    pub async fn serve(self, files: &'static [File], routes: Router) -> io::Result<()> {
        axum::serve(self.listener, app(self.tokens, files, routes)).await
    }
}

#[derive(Deserialize)]
struct Entry {
    token: String,
}

#[derive(Serialize)]
struct Admission {
    session: String,
}

fn app(tokens: Tokens, files: &'static [File], routes: Router) -> Router {
    let mut pages = Router::new();
    for file in files {
        let serve = get(move || async move { ([(header::CONTENT_TYPE, file.media_type)], file.content) });
        if file.name == "index.html" {
            pages = pages.route("/", serve.clone());
        }
        pages = pages.route(&format!("/{}", file.name), serve);
    }
    let enter = |State(tokens): State<Tokens>, Json(entry): Json<Entry>| async move {
        match tokens.access().redeem(&entry.token) {
            Some(session) => Json(Admission { session: session.text() }).into_response(),
            None => StatusCode::FORBIDDEN.into_response(),
        }
    };
    // Also what is not found: a stranger learns nothing about the routes.
    let own = routes.fallback(|| async { StatusCode::NOT_FOUND }).layer(middleware::from_fn_with_state(tokens.clone(), with_session));
    Router::new()
        .route("/session", post(enter))
        .with_state(tokens.clone())
        .nest("/api", own)
        .merge(pages)
        .layer(middleware::from_fn_with_state(tokens, guard))
}

/// The value of a header that must not be there twice.
fn single(headers: &HeaderMap, name: HeaderName) -> Result<Option<&[u8]>, ()> {
    let mut values = headers.get_all(name).iter();
    match (values.next(), values.next()) {
        (value, None) => Ok(value.map(HeaderValue::as_bytes)),
        _ => Err(()),
    }
}

/// Whether a request comes from the interface itself or from its address
/// being opened.
fn is_ours(request: &Request, port: u16) -> bool {
    let headers = request.headers();
    let host = format!("127.0.0.1:{port}");
    let own = format!("http://{host}");
    let reads = matches!(*request.method(), Method::GET | Method::HEAD);
    // An absolute target would go before Host.
    let target = request.uri().authority().is_none_or(|a| a.as_str() == host);
    let host = single(headers, header::HOST) == Ok(Some(host.as_bytes()));
    let origin = match single(headers, header::ORIGIN) {
        Ok(Some(origin)) => origin == own.as_bytes(),
        // Browsers leave it out when a page reads from its own server.
        Ok(None) => reads,
        Err(()) => false,
    };
    let site = match single(headers, HeaderName::from_static("sec-fetch-site")) {
        // Not every browser sends it.
        Ok(None | Some(b"same-origin")) => true,
        Ok(Some(b"none")) => reads,
        // The small file that leads to the address opens the page itself.
        Ok(Some(b"cross-site")) => {
            let navigates = single(headers, HeaderName::from_static("sec-fetch-dest")) == Ok(Some(b"document"));
            *request.method() == Method::GET && request.uri().path() == "/" && navigates
        }
        _ => false,
    };
    target && host && origin && site
}

async fn guard(State(tokens): State<Tokens>, request: Request, next: Next) -> Response {
    let mut response = if is_ours(&request, tokens.port) { next.run(request).await } else { StatusCode::FORBIDDEN.into_response() };
    let headers = response.headers_mut();
    for (name, value) in [
        ("cache-control", "no-store"),
        (
            "content-security-policy",
            "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; \
             base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        ),
        ("cross-origin-opener-policy", "same-origin"),
        ("cross-origin-resource-policy", "same-origin"),
        ("referrer-policy", "no-referrer"),
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
    ] {
        headers.insert(HeaderName::from_static(name), HeaderValue::from_static(value));
    }
    response
}

async fn with_session(State(tokens): State<Tokens>, request: Request, next: Next) -> Response {
    let session = single(request.headers(), HeaderName::from_static(SESSION_HEADER));
    let admitted = match session {
        Ok(Some(session)) => std::str::from_utf8(session).is_ok_and(|s| tokens.access().admits(s)),
        _ => false,
    };
    if admitted {
        next.run(request).await
    } else {
        StatusCode::UNAUTHORIZED.into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_works_once_and_not_for_long() {
        let mut access = Access::default();
        let (token, old) = (Id16::random(&mut OsRng), Id16::random(&mut OsRng));
        access.tokens = vec![(old, Instant::now()), (token, Instant::now() + TOKEN_LIFETIME)];
        assert!(access.redeem(&old.text()).is_none());
        assert!(access.redeem("").is_none());
        let session = access.redeem(&token.text()).unwrap();
        assert!(access.redeem(&token.text()).is_none());
        assert!(access.admits(&session.text()));
        // A token is not a session.
        assert!(!access.admits(&token.text()));
        assert!(!access.admits(""));
    }
}
