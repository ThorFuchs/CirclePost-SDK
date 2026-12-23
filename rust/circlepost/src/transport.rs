use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use circlepost_core::{HttpRequest, HttpResponse, TransportFailure};
use reqwest::header::{HeaderName, HeaderValue, ACCEPT_ENCODING, CONTENT_LENGTH};
use reqwest::{Certificate, Client, Method, Url};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Sends prepared requests.
///
/// An implementation sends each request once: no redirects, caches, cookies,
/// added credentials, retries or content decoding. It stops reading after
/// `request.response_limit` body octets. A request that may have been sent
/// but got no answer is a [`TransportFailure`]; the caller treats its
/// outcome as unknown.
pub trait Transport: Send + Sync {
    fn send<'a>(&'a self, request: &'a HttpRequest) -> BoxFuture<'a, Result<HttpResponse, TransportFailure>>;
}

/// CP-0001 G.2: name and value octets of a response's header section.
const MAX_RESPONSE_HEADER_BYTES: usize = 16_384;

/// HTTPS over `reqwest` with rustls.
///
/// It trusts the certificate store of the operating system and the roots the
/// application adds. It ignores proxy settings of the environment.
#[derive(Clone, Debug)]
pub struct HttpTransport {
    client: Client,
    /// `http://<loopback host>:<port>`, for [`HttpTransport::loopback`].
    loopback: Option<String>,
}

/// Options of an [`HttpTransport`].
#[derive(Clone, Debug)]
pub struct HttpTransportBuilder {
    timeout: Duration,
    roots: Vec<Vec<u8>>,
    proxy: Option<String>,
}

impl HttpTransportBuilder {
    /// Limit for connecting and for each read, 30 s by default. The whole
    /// exchange may take four times as long.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Also trusts the certificate authorities of this PEM text, for a
    /// Delivery Service with a private CA.
    pub fn root_certificates_pem(mut self, pem: impl Into<Vec<u8>>) -> Self {
        self.roots.push(pem.into());
        self
    }

    /// Sends every request through this HTTP proxy, which sees the host name
    /// but not the content.
    pub fn proxy(mut self, url: impl Into<String>) -> Self {
        self.proxy = Some(url.into());
        self
    }

    /// Fails for a certificate or proxy URL that cannot be read.
    pub fn build(self) -> Result<HttpTransport, TransportFailure> {
        let invalid = |e: reqwest::Error| TransportFailure::InvalidRequest(describe(&e));
        let mut roots = Vec::new();
        for pem in &self.roots {
            let certificates = Certificate::from_pem_bundle(pem).map_err(invalid)?;
            if certificates.is_empty() {
                return Err(TransportFailure::InvalidRequest("no certificate in the PEM text".into()));
            }
            roots.extend(certificates);
        }
        // https_only also refuses a plain-HTTP address of the caller.
        let mut client = base(self.timeout).https_only(true).tls_certs_merge(roots);
        if let Some(url) = &self.proxy {
            client = client.proxy(reqwest::Proxy::https(url.as_str()).map_err(invalid)?);
        }
        Ok(HttpTransport { client: client.build().map_err(invalid)?, loopback: None })
    }
}

fn base(timeout: Duration) -> reqwest::ClientBuilder {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        // The signature covers one nonce, so a resend must be signed anew,
        // which only the core can do. Below this, hyper moves a request to
        // another connection only if the first one took nothing of it
        // (tests/transport.rs).
        .retry(reqwest::retry::never())
        .referer(false)
        .connect_timeout(timeout)
        .read_timeout(timeout)
        .timeout(timeout * 4)
}

impl HttpTransport {
    /// The transport with its default options.
    pub fn new() -> Result<Self, TransportFailure> {
        Self::builder().build()
    }

    pub fn builder() -> HttpTransportBuilder {
        HttpTransportBuilder { timeout: Duration::from_secs(30), roots: Vec::new(), proxy: None }
    }

    /// Local tests only: sends every request, signed for the pinned origin,
    /// unchanged over plain HTTP to a listener on 127.0.0.1 that stands in for
    /// the TLS edge of that origin.
    pub fn loopback(port: u16) -> Result<Self, TransportFailure> {
        let client = base(Duration::from_secs(30)).build().map_err(|e| TransportFailure::InvalidRequest(describe(&e)))?;
        Ok(HttpTransport { client, loopback: Some(format!("http://127.0.0.1:{port}")) })
    }

    fn url(&self, target: &str) -> Result<Url, TransportFailure> {
        let invalid = || TransportFailure::InvalidRequest(target.to_string());
        let url = match &self.loopback {
            None => target.to_string(),
            // Only scheme and authority change; the rest stays octet for octet.
            Some(local) => {
                let rest = target.strip_prefix("https://").ok_or_else(invalid)?;
                format!("{local}{}", &rest[rest.find('/').ok_or_else(invalid)?..])
            }
        };
        // The signature covers the target, so parsing must not rewrite it.
        Url::parse(&url).ok().filter(|u| u.as_str() == url).ok_or_else(invalid)
    }

    async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportFailure> {
        let invalid = |what: &str| TransportFailure::InvalidRequest(format!("{what}: {}", request.target_uri));
        let method = Method::from_bytes(request.method.as_bytes()).map_err(|_| invalid("method"))?;
        let mut builder = self.client.request(method, self.url(&request.target_uri)?).header(ACCEPT_ENCODING, "identity");
        for (name, value) in &request.headers {
            let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| invalid("header"))?;
            builder = builder.header(name, HeaderValue::from_str(value).map_err(|_| invalid("header"))?);
        }
        if let Some(body) = &request.body {
            builder = builder.body(body.clone());
        } else if matches!(request.method.as_str(), "POST" | "PUT") {
            // hyper leaves the length out, and some proxies then answer 411.
            builder = builder.header(CONTENT_LENGTH, "0");
        }
        let network = |e: reqwest::Error| match e.is_builder() {
            true => TransportFailure::InvalidRequest(describe(&e)),
            false => TransportFailure::Network(describe(&e)),
        };
        let mut response = builder.send().await.map_err(network)?;

        let header_bytes: usize = response.headers().iter().map(|(n, v)| n.as_str().len() + v.len()).sum();
        if header_bytes > MAX_RESPONSE_HEADER_BYTES {
            return Err(TransportFailure::ResponseHeadersTooLarge);
        }
        let limit = request.response_limit;
        let too_large = || TransportFailure::ResponseTooLarge { limit };
        if response.content_length().is_some_and(|n| n > limit as u64) {
            return Err(too_large());
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(network)? {
            if body.len() + chunk.len() > limit {
                return Err(too_large());
            }
            body.extend_from_slice(&chunk);
        }
        // A value outside UTF-8 cannot be one the contract allows; the
        // replacement characters keep it visible as a wrong value.
        let headers = response.headers().iter().map(|(n, v)| (n.as_str().to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned()));
        Ok(HttpResponse::new(response.status().as_u16(), headers.collect::<Vec<_>>(), body))
    }
}

impl Transport for HttpTransport {
    fn send<'a>(&'a self, request: &'a HttpRequest) -> BoxFuture<'a, Result<HttpResponse, TransportFailure>> {
        Box::pin(self.exchange(request))
    }
}

/// The error with its causes: reqwest names only the outermost one.
fn describe(error: &reqwest::Error) -> String {
    let mut text = error.to_string();
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        text.push_str(&format!(": {cause}"));
        source = cause.source();
    }
    text
}
