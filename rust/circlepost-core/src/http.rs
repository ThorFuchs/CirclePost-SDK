//! HTTP messages as plain values. The core builds requests and interprets
//! responses; it never opens a connection (SDK-D16 item 3).

/// A ready-to-send CirclePost request. Headers are in a fixed order with
/// exactly one occurrence each. A transport MUST NOT follow redirects, use
/// caches or cookies, add credentials, retry, or decode content codings,
/// and MUST stop reading once [`HttpRequest::response_limit`] body octets
/// are exceeded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: String,
    pub target_uri: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    /// Byte bound for the response body of this operation.
    pub response_limit: usize,
    /// The exact RFC 9421 signature base that was signed; empty for an
    /// unsigned request. Diagnostics and tests only.
    pub signature_base: String,
}

impl HttpRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// A raw response as received. Header names are case-insensitive; repeated
/// fields are combined with ", " as RFC 9110 §5.3 allows, so that a
/// duplicated security field is visible as a combined value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn new(status: u16, headers: impl IntoIterator<Item = (String, String)>, body: Vec<u8>) -> Self {
        let mut combined: Vec<(String, String)> = Vec::new();
        for (name, value) in headers {
            let key = name.to_ascii_lowercase();
            match combined.iter_mut().find(|(n, _)| *n == key) {
                Some((_, v)) => {
                    v.push_str(", ");
                    v.push_str(&value);
                }
                None => combined.push((key, value)),
            }
        }
        HttpResponse { status, headers: combined, body }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        let key = name.to_ascii_lowercase();
        self.headers.iter().find(|(n, _)| *n == key).map(|(_, v)| v.as_str())
    }

    pub fn headers(&self) -> &[(String, String)] {
        &self.headers
    }
}

/// Failures below the CirclePost layer, reported by the transport. None of
/// them is evidence of acceptance or non-acceptance: for a mutating
/// operation the outcome is unknown.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TransportFailure {
    /// Connection, TLS, timeout or cancellation failure.
    #[error("network: {0}")]
    Network(String),
    /// The response body exceeded the request's byte bound; it was not read.
    #[error("response exceeds {limit} octets")]
    ResponseTooLarge { limit: usize },
    /// The response header section exceeded 16384 name/value octets.
    #[error("response headers too large")]
    ResponseHeadersTooLarge,
    /// The request could not be turned into a transport request.
    #[error("invalid request: {0}")]
    InvalidRequest(String),
}
