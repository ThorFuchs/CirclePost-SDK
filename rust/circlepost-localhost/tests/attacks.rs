//! What other pages in the browser, other users of the computer and foreign
//! names could try, as raw requests.

use axum::routing::{get, post};
use axum::Router;
use circlepost_localhost::{File, Shell, Tokens};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const FILES: &[File] = &[
    File { name: "index.html", media_type: "text/html; charset=utf-8", content: b"<p>page" },
    File { name: "app.js", media_type: "text/javascript", content: b"1" },
];

struct Server {
    tokens: Tokens,
    port: u16,
}

async fn server() -> Server {
    let shell = Shell::bind().await.unwrap();
    let tokens = shell.tokens();
    let port = tokens.address().split([':', '/']).find_map(|p| p.parse().ok()).unwrap();
    let routes = Router::new().route("/state", get(|| async { "secret" })).route("/run", post(|body: String| async move { body }));
    tokio::spawn(shell.serve(FILES, routes));
    Server { tokens, port }
}

impl Server {
    /// Sends a request with these header lines and returns status and rest.
    async fn ask(&self, line: &str, headers: &[&str], body: &str) -> (u16, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
        let headers: String = headers.iter().map(|h| format!("{h}\r\n")).collect();
        let request = format!("{line} HTTP/1.1\r\n{headers}Connection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        (answer.split(' ').nth(1).unwrap().parse().unwrap(), answer)
    }

    fn host(&self) -> String {
        format!("Host: 127.0.0.1:{}", self.port)
    }

    fn origin(&self) -> String {
        format!("Origin: http://127.0.0.1:{}", self.port)
    }

    async fn enter(&self, token: &str) -> (u16, String) {
        let body = format!(r#"{{"token":"{token}"}}"#);
        self.ask("POST /session", &[&self.host(), &self.origin(), "Content-Type: application/json"], &body).await
    }

    async fn session(&self) -> String {
        let address = self.tokens.address();
        let (status, answer) = self.enter(address.split_once('#').unwrap().1).await;
        assert_eq!(status, 200);
        format!("CirclePost-Session: {}", answer.split('"').nth(3).unwrap())
    }
}

#[tokio::test]
async fn a_page_with_a_session_gets_in() {
    let s = server().await;
    let (host, origin) = (s.host(), s.origin());
    let (status, page) = s.ask("GET /", &[&host, "Sec-Fetch-Site: none", "Sec-Fetch-Dest: document"], "").await;
    assert_eq!((status, page.ends_with("<p>page")), (200, true));
    for header in ["cache-control: no-store", "content-security-policy: default-src 'none'; script-src 'self'", "x-content-type-options: nosniff"] {
        assert!(page.contains(header), "{header}");
    }
    assert!(!page.to_lowercase().contains("access-control") && !page.to_lowercase().contains("set-cookie"));
    // From the file that leads to the address.
    assert_eq!(s.ask("GET /", &[&host, "Sec-Fetch-Site: cross-site", "Sec-Fetch-Dest: document"], "").await.0, 200);
    let session = s.session().await;
    let (status, state) = s.ask("GET /api/state", &[&host, &session, "Sec-Fetch-Site: same-origin"], "").await;
    assert_eq!((status, state.ends_with("secret")), (200, true));
    let (status, reply) = s.ask("POST /api/run", &[&host, &origin, &session], "x").await;
    assert_eq!((status, reply.ends_with("\r\n\r\nx")), (200, true));
}

#[tokio::test]
async fn a_token_works_once() {
    let s = server().await;
    let address = s.tokens.address();
    let token = address.split_once('#').unwrap().1;
    assert_eq!(s.enter("AAAAAAAAAAAAAAAAAAAAAA").await.0, 403);
    assert_eq!(s.enter(token).await.0, 200);
    assert_eq!(s.enter(token).await.0, 403);
}

#[tokio::test]
async fn nobody_gets_in_without_a_session() {
    let s = server().await;
    let (host, session) = (s.host(), s.session().await);
    let cut = &session[..session.len() - 1];
    for headers in [&[&host[..]][..], &[&host, "CirclePost-Session: "], &[&host, cut], &[&host, &session, "CirclePost-Session: x"]] {
        assert_eq!(s.ask("GET /api/state", headers, "").await.0, 401, "{headers:?}");
    }
    // What does not exist looks the same.
    assert_eq!(s.ask("GET /api/other", &[&host], "").await.0, 401);
    assert_eq!(s.ask("GET /../Cargo.toml", &[&host], "").await.0, 404);
}

#[tokio::test]
async fn other_names_and_pages_are_refused_even_with_a_session() {
    let s = server().await;
    let (host, own, session) = (s.host(), s.origin(), s.session().await);
    let port = s.port;
    // A name that was pointed at this computer.
    for foreign in [format!("Host: evil.example:{port}"), format!("Host: localhost:{port}"), "Host: 127.0.0.1".into(), format!("{host}\r\n{host}")] {
        assert_eq!(s.ask("GET /", &[&foreign], "").await.0 / 100, 4, "{foreign}");
        assert_eq!(s.ask("GET /api/state", &[&foreign, &session], "").await.0 / 100, 4, "{foreign}");
    }
    assert_eq!(s.ask(&format!("GET http://evil.example:{port}/api/state"), &[&host, &session], "").await.0, 403);
    // Another page, another port and a page without an origin.
    for foreign in ["Origin: https://evil.example", "Origin: http://127.0.0.1:1", "Origin: null", &format!("{own}\r\n{own}")] {
        for line in ["POST /api/run", "GET /api/state", "POST /session", "OPTIONS /api/run"] {
            let (status, answer) = s.ask(line, &[&host, foreign, &session], "x").await;
            assert_eq!(status, 403, "{line} {foreign}");
            assert!(!answer.to_lowercase().contains("access-control"));
        }
    }
    assert_eq!(s.ask("POST /api/run", &[&host, &session], "x").await.0, 403, "no origin");
    for site in ["cross-site", "same-site"] {
        let site = format!("Sec-Fetch-Site: {site}");
        assert_eq!(s.ask("GET /api/state", &[&host, &session, &site, "Sec-Fetch-Dest: document"], "").await.0, 403);
        assert_eq!(s.ask("GET /app.js", &[&host, &site, "Sec-Fetch-Dest: script"], "").await.0, 403);
        assert_eq!(s.ask("GET /", &[&host, &site, "Sec-Fetch-Dest: iframe"], "").await.0, 403);
    }
}

#[tokio::test]
async fn only_this_computer_can_connect() {
    let s = server().await;
    // Every address of this computer but 127.0.0.1 is closed.
    assert!(TcpStream::connect(("::1", s.port)).await.is_err());
    let other = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    // Sends nothing; the system only picks the address it would use.
    if other.connect("192.0.2.1:9").is_ok() {
        let own = other.local_addr().unwrap().ip();
        let connect = tokio::time::timeout(std::time::Duration::from_secs(3), TcpStream::connect((own, s.port)));
        assert!(!matches!(connect.await, Ok(Ok(_))), "{own}");
    }
}
