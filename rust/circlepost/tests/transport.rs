//! `HttpTransport` against listeners on the loopback interface that count
//! exactly what arrives.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use circlepost::core::rng::OsRng;
use circlepost::{
    AuthorizationKey, CirclePostClient, DeliveryOrigin, FormationId, HttpRequest, HttpTransport, MemberCredential, MemberId, Transport,
    TransportFailure,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;

/// One request as it arrived.
#[derive(Clone, Debug)]
struct Seen {
    connection: usize,
    line: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        let mut found = self.headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name));
        let value = found.next().map(|(_, v)| v.as_str());
        assert!(found.next().is_none(), "{name} twice");
        value
    }
}

/// What the listener does with a request.
#[derive(Clone)]
enum Then {
    Answer(String),
    AnswerAndClose(String),
    Close,
    Hang,
}

fn answer(status: &str, headers: &[&str], body: &str) -> Then {
    let headers: String = headers.iter().map(|h| format!("{h}\r\n")).collect();
    Then::Answer(format!("HTTP/1.1 {status}\r\nCache-Control: no-store\r\n{headers}Content-Length: {}\r\n\r\n{body}", body.len()))
}

struct Server {
    port: u16,
    seen: Arc<Mutex<Vec<Seen>>>,
}

type Handler = Arc<dyn Fn(usize, &Seen) -> Then + Send + Sync>;

impl Server {
    /// `handler` gets the number of the request (from 0) and the request.
    async fn start(handler: impl Fn(usize, &Seen) -> Then + Send + Sync + 'static) -> Self {
        Self::start_with(None, handler).await
    }

    async fn start_with(tls: Option<tokio_rustls::TlsAcceptor>, handler: impl Fn(usize, &Seen) -> Then + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (log, handler): (_, Handler) = (seen.clone(), Arc::new(handler));
        tokio::spawn(async move {
            for connection in 0..usize::MAX {
                let (stream, _) = listener.accept().await.unwrap();
                let (tls, log, handler) = (tls.clone(), log.clone(), handler.clone());
                tokio::spawn(async move {
                    match tls {
                        None => serve(stream, connection, log, handler).await,
                        Some(tls) => {
                            if let Ok(stream) = tls.accept(stream).await {
                                serve(stream, connection, log, handler).await
                            }
                        }
                    }
                });
            }
        });
        Server { port, seen }
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    fn transport(&self) -> HttpTransport {
        HttpTransport::loopback(self.port).unwrap()
    }
}

async fn serve(mut stream: impl AsyncRead + AsyncWrite + Unpin, connection: usize, log: Arc<Mutex<Vec<Seen>>>, handler: Handler) {
    let mut buffer = Vec::new();
    loop {
        let head = loop {
            if let Some(end) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
                break end;
            }
            if stream.read_buf(&mut buffer).await.unwrap_or(0) == 0 {
                return;
            }
        };
        let text = String::from_utf8(buffer[..head].to_vec()).unwrap();
        let mut lines = text.split("\r\n");
        let line = lines.next().unwrap().to_string();
        let headers: Vec<_> = lines.map(|l| l.split_once(": ").unwrap()).map(|(n, v)| (n.to_string(), v.to_string())).collect();
        let length = headers.iter().find(|(n, _)| n.eq_ignore_ascii_case("content-length")).map_or(0, |(_, v)| v.parse().unwrap());
        while buffer.len() < head + 4 + length {
            if stream.read_buf(&mut buffer).await.unwrap_or(0) == 0 {
                return;
            }
        }
        let body = buffer[head + 4..head + 4 + length].to_vec();
        buffer.drain(..head + 4 + length);
        let request = Seen { connection, line, headers, body };
        let number = {
            let mut log = log.lock().unwrap();
            log.push(request.clone());
            log.len() - 1
        };
        match handler(number, &request) {
            Then::Answer(text) => stream.write_all(text.as_bytes()).await.unwrap(),
            Then::AnswerAndClose(text) => {
                let _ = stream.write_all(text.as_bytes()).await;
                let _ = stream.shutdown().await;
                return;
            }
            Then::Close => return,
            Then::Hang => std::future::pending().await,
        }
    }
}

fn request(method: &str, target: &str, body: Option<&[u8]>) -> HttpRequest {
    HttpRequest {
        method: method.into(),
        target_uri: format!("https://delivery.example{target}"),
        headers: vec![("Cache-Control".into(), "no-store, no-cache".into())],
        body: body.map(<[u8]>::to_vec),
        response_limit: 16_384,
        signature_base: String::new(),
    }
}

const PATH: &str = "/v1/circles/AAECAwQFBgcICQoLDA0ODw/messages?atHead=41";

/// Target, body and every signed header arrive as the core prepared them.
#[tokio::test]
async fn a_prepared_request_arrives_unchanged() {
    let server = Server::start(|_, _| answer("201 Created", &["Content-Type: application/json"], "{\"ok\":1}")).await;
    let core = circlepost::core::CirclePostClient::new(DeliveryOrigin::parse("https://delivery.example:8443").unwrap());
    let key = AuthorizationKey::generate();
    let credential = circlepost::core::Credential { member_id: MemberId::random(&mut OsRng), signer: &key };
    let formation = FormationId::random(&mut OsRng);
    let signed = core.provision_circle(formation, b"{}".to_vec(), credential, None, None, 1_796_040_000, &mut OsRng).unwrap().request;
    let response = server.transport().send(&signed).await.unwrap();
    assert_eq!((response.status, response.body.as_slice()), (201, b"{\"ok\":1}".as_slice()));
    assert_eq!(response.header("cache-control"), Some("no-store"));

    let [seen] = &server.seen()[..] else { panic!() };
    assert_eq!(seen.line, format!("PUT /v1/formations/{formation} HTTP/1.1"));
    for (name, value) in &signed.headers {
        assert_eq!(seen.header(name), Some(value.as_str()), "{name}");
    }
    assert_eq!(seen.body, b"{}");
    assert_eq!(seen.header("Accept-Encoding"), Some("identity"));
    assert_eq!((seen.header("Cookie"), seen.header("Authorization"), seen.header("User-Agent")), (None, None, None));
}

#[tokio::test]
async fn a_post_without_a_body_has_length_zero_and_no_type() {
    let server = Server::start(|_, _| answer("200 OK", &[], "")).await;
    server.transport().send(&request("POST", "/v1/circles/AAECAwQFBgcICQoLDA0ODw/leave", None)).await.unwrap();
    let seen = &server.seen()[0];
    assert_eq!((seen.header("Content-Type"), seen.header("Content-Length")), (None, Some("0")));
}

#[tokio::test]
async fn redirects_challenges_and_cookies_are_only_reported() {
    let server = Server::start(|n, _| match n {
        0 => answer("307 Temporary Redirect", &["Location: /elsewhere", "Set-Cookie: session=abc; Path=/"], ""),
        _ => answer("401 Unauthorized", &["WWW-Authenticate: CirclePost-Signature realm=\"circlepost-v1\""], "{}"),
    })
    .await;
    let transport = server.transport();
    assert_eq!(transport.send(&request("GET", "/v1/capabilities", None)).await.unwrap().status, 307);
    let challenged = transport.send(&request("POST", PATH, Some(b"x"))).await.unwrap();
    assert_eq!(challenged.header("www-authenticate"), Some("CirclePost-Signature realm=\"circlepost-v1\""));
    let seen = server.seen();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[1].header("Cookie"), None);
}

#[tokio::test]
async fn responses_are_bounded() {
    let server = Server::start(|n, _| match n {
        0 => answer("200 OK", &[], &"x".repeat(16_384)),
        1 => answer("200 OK", &[], &"x".repeat(16_385)),
        // No length: the bound applies while reading.
        2 => {
            let chunk = format!("{:x}\r\n{}\r\n", 4_000, "x".repeat(4_000));
            let body = chunk.repeat(10);
            Then::Answer(format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{body}0\r\n\r\n"))
        }
        _ => answer("200 OK", &[&format!("X-Large: {}", "x".repeat(16_384))], ""),
    })
    .await;
    let transport = server.transport();
    let get = request("GET", "/v1/capabilities", None);
    assert_eq!(transport.send(&get).await.unwrap().body.len(), 16_384);
    assert_eq!(transport.send(&get).await, Err(TransportFailure::ResponseTooLarge { limit: 16_384 }));
    assert_eq!(transport.send(&get).await, Err(TransportFailure::ResponseTooLarge { limit: 16_384 }));
    assert_eq!(transport.send(&get).await, Err(TransportFailure::ResponseHeadersTooLarge));
}

/// An encoded body stays encoded, so that the contract check refuses it.
#[tokio::test]
async fn content_is_not_decoded() {
    let server = Server::start(|_, _| answer("200 OK", &["Content-Encoding: gzip"], "abc")).await;
    let response = server.transport().send(&request("GET", "/v1/capabilities", None)).await.unwrap();
    assert_eq!((response.header("content-encoding"), response.body.as_slice()), (Some("gzip"), b"abc".as_slice()));
}

/// The server takes the request on a reused connection and closes without an
/// answer. The outcome is unknown, and the request is not sent again.
#[tokio::test]
async fn a_request_that_got_no_answer_is_not_repeated() {
    for method in ["GET", "PUT", "POST"] {
        let server = Server::start(|n, _| if n == 1 { Then::Close } else { answer("200 OK", &[], "") }).await;
        let transport = server.transport();
        transport.send(&request("GET", "/v1/capabilities", None)).await.unwrap();
        let body: Option<&[u8]> = if method == "GET" { None } else { Some(b"payload") };
        let result = transport.send(&request(method, PATH, body)).await;
        assert!(matches!(result, Err(TransportFailure::Network(_))), "{result:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
        let seen = server.seen();
        assert_eq!(seen.len(), 2, "{method}: {seen:?}");
        assert_eq!(seen[1].connection, seen[0].connection, "the connection was reused");
    }
}

/// The server closes idle connections while the client uses them again.
/// Whatever wins, each request arrives at most once, and exactly once if it
/// was answered.
#[tokio::test(flavor = "multi_thread")]
async fn a_closing_connection_never_doubles_a_request() {
    let server = Server::start(|_, _| {
        let Then::Answer(text) = answer("200 OK", &[], "") else { unreachable!() };
        Then::AnswerAndClose(text)
    })
    .await;
    let transport = server.transport();
    let mut answered = 0;
    for i in 0..500 {
        let path = format!("/v1/request{i}");
        let result = transport.send(&request("POST", &path, Some(b"payload"))).await;
        let arrived = server.seen().iter().filter(|s| s.line.contains(&format!("{path} "))).count();
        match result {
            Ok(_) => assert_eq!(arrived, 1, "{path}"),
            Err(TransportFailure::Network(_)) => assert!(arrived <= 1, "{path}"),
            Err(e) => panic!("{e}"),
        }
        answered += usize::from(result.is_ok());
        // Vary how far the close has come when the next request starts.
        tokio::time::sleep(Duration::from_micros(i % 7 * 50)).await;
    }
    assert!(answered > 0);
}

#[tokio::test]
async fn silence_and_a_closed_port_are_network_failures() {
    let server = Server::start(|_, _| Then::Hang).await;
    // The timeouts are options of the builder, which speaks only HTTPS; here
    // the listener never answers the handshake.
    let slow = HttpTransport::builder().timeout(Duration::from_millis(100)).build().unwrap();
    let mut silent = request("GET", "/v1/capabilities", None);
    silent.target_uri = format!("https://127.0.0.1:{}/v1/capabilities", server.port);
    assert!(matches!(slow.send(&silent).await, Err(TransportFailure::Network(_))));

    let port = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
    let closed = HttpTransport::loopback(port).unwrap().send(&request("GET", "/v1/capabilities", None)).await;
    assert!(matches!(closed, Err(TransportFailure::Network(_))));
}

#[tokio::test]
async fn targets_that_cannot_be_sent_exactly_are_refused() {
    let server = Server::start(|_, _| answer("200 OK", &[], "")).await;
    let plain = HttpTransport::new().unwrap();
    for target in ["http://127.0.0.1/v1/capabilities", "https://delivery.example/a/../b", "https://DELIVERY.example/v1", "nonsense"] {
        let mut r = request("GET", "", None);
        r.target_uri = target.into();
        let result = plain.send(&r).await;
        assert!(matches!(result, Err(TransportFailure::InvalidRequest(_))), "{target}: {result:?}");
    }
    let mut r = request("GET", "", None);
    r.target_uri = "http://delivery.example/v1/capabilities".into();
    assert!(matches!(server.transport().send(&r).await, Err(TransportFailure::InvalidRequest(_))));
    assert!(server.seen().is_empty());
}

/// Over TLS: a private CA counts only once the application has added it, and
/// only for the names it certified.
#[tokio::test]
async fn a_private_ca_must_be_added() {
    use rcgen::{BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair, KeyUsagePurpose};
    use std::time::SystemTime;
    use tokio_rustls::rustls::pki_types::PrivateKeyDer;
    use tokio_rustls::rustls::{crypto::aws_lc_rs, ServerConfig};

    // Names, purposes and lifetimes as in real certificates: Windows takes a
    // certificate for self-signed if its issuer has the same name, and Apple
    // limits purpose and lifetime.
    let params = |name: &str, hosts: Vec<String>| {
        let mut params = CertificateParams::new(hosts).unwrap();
        params.distinguished_name.push(DnType::CommonName, name);
        params.not_before = (SystemTime::now() - Duration::from_secs(86_400)).into();
        params.not_after = (SystemTime::now() + Duration::from_secs(90 * 86_400)).into();
        params
    };
    let ca_key = KeyPair::generate().unwrap();
    let mut ca = params("CirclePost test CA", Vec::new());
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let root = ca.self_signed(&ca_key).unwrap().pem();
    let key = KeyPair::generate().unwrap();
    let mut leaf = params("CirclePost test server", vec!["localhost".to_string()]);
    leaf.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    leaf.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    leaf.use_authority_key_identifier_extension = true;
    let certificate = leaf.signed_by(&key, &Issuer::new(ca, ca_key)).unwrap();
    let config = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certificate.der().clone()], PrivateKeyDer::Pkcs8(key.serialize_der().into()))
        .unwrap();
    let server = Server::start_with(Some(Arc::new(config).into()), |_, _| answer("200 OK", &[], "{}")).await;
    let at = |host: &str| {
        let mut r = request("GET", "", None);
        r.target_uri = format!("https://{host}:{}/v1/capabilities", server.port);
        r
    };

    let unknown = HttpTransport::new().unwrap().send(&at("localhost")).await;
    assert!(matches!(&unknown, Err(TransportFailure::Network(e)) if e.contains("certificate")), "{unknown:?}");
    let trusting = HttpTransport::builder().root_certificates_pem(root).build().unwrap();
    assert_eq!(trusting.send(&at("localhost")).await.unwrap().status, 200);
    let wrong_name = trusting.send(&at("127.0.0.1")).await;
    assert!(matches!(&wrong_name, Err(TransportFailure::Network(e)) if e.contains("certificate")), "{wrong_name:?}");
    assert_eq!(server.seen().len(), 1);
    assert!(HttpTransport::builder().root_certificates_pem("no certificate").build().is_err());
}

/// A proxy is used only when the application names one, and sees no content.
#[tokio::test]
async fn a_proxy_gets_only_the_host_name() {
    let proxy = Server::start(|_, _| Then::Close).await;
    let transport = HttpTransport::builder().proxy(format!("http://127.0.0.1:{}", proxy.port)).build().unwrap();
    let client = CirclePostClient::new(DeliveryOrigin::parse("https://delivery.example").unwrap(), transport);
    let credential = MemberCredential::new(MemberId::random(&mut OsRng), AuthorizationKey::generate());
    let circle = circlepost::CircleId::random(&mut OsRng);
    assert!(client.head(circle, &credential, None).await.unwrap_err().outcome_unknown());
    let [seen] = &proxy.seen()[..] else { panic!() };
    assert_eq!(seen.line, "CONNECT delivery.example:443 HTTP/1.1");
    assert!(!format!("{seen:?}").contains(&circle.text()));
}
