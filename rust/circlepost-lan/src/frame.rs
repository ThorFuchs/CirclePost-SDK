//! On the TCP connection both sides send frames: a length (4 octets, big
//! endian, of what follows), a type octet and the content.
//!
//! - 0: hello, first and once: name, LF, announced tags (UTF-8)
//! - 1: one envelope or code message
//!
//! Anything else ends the connection.

use std::io::{self, ErrorKind};

use circlepost_core::formation::envelope::MAX_ENVELOPE_BYTES;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Largest envelope a peer may send.
pub const MAX_ENVELOPE: usize = MAX_ENVELOPE_BYTES;
const MAX_HELLO: usize = 4096;
const NAME_LENGTH: usize = 11;
const HELLO: u8 = 0;
const ENVELOPE: u8 = 1;

fn invalid(what: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, what)
}

/// Random: never the person's label.
pub fn random_name() -> io::Result<String> {
    let mut bytes = [0; 4];
    getrandom::getrandom(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(format!("cc-{:08x}", u32::from_be_bytes(bytes)))
}

fn is_name(name: &str) -> bool {
    name.len() == NAME_LENGTH && name.starts_with("cc-") && name[3..].bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The device name in a DNS-SD instance name. The system may append something
/// to it, for example " (2)".
pub fn device_name(instance: &str) -> Option<&str> {
    instance.get(..NAME_LENGTH).filter(|name| is_name(name))
}

async fn write(out: &mut (impl AsyncWrite + Unpin), kind: u8, body: &[u8]) -> io::Result<()> {
    let mut frame = Vec::with_capacity(body.len() + 5);
    frame.extend_from_slice(&(body.len() as u32 + 1).to_be_bytes());
    frame.push(kind);
    frame.extend_from_slice(body);
    out.write_all(&frame).await
}

async fn read(input: &mut (impl AsyncRead + Unpin), kind: u8, limit: usize) -> io::Result<Vec<u8>> {
    let length = input.read_u32().await? as usize;
    if length < 2 || length - 1 > limit {
        return Err(invalid("frame length"));
    }
    if input.read_u8().await? != kind {
        return Err(invalid("frame type"));
    }
    // Grows with what arrives, not with what the header claims.
    let mut body = Vec::new();
    if input.take(length as u64 - 1).read_to_end(&mut body).await? != length - 1 {
        return Err(ErrorKind::UnexpectedEof.into());
    }
    Ok(body)
}

pub async fn write_hello(out: &mut (impl AsyncWrite + Unpin), name: &str, announced: &str) -> io::Result<()> {
    write(out, HELLO, format!("{name}\n{announced}").as_bytes()).await
}

/// The peer's name and announced tags.
pub async fn read_hello(input: &mut (impl AsyncRead + Unpin)) -> io::Result<(String, String)> {
    let text = String::from_utf8(read(input, HELLO, MAX_HELLO).await?).map_err(|_| invalid("hello"))?;
    match text.split_once('\n') {
        Some((name, announced)) if is_name(name) && !announced.contains('\n') => Ok((name.to_string(), announced.to_string())),
        _ => Err(invalid("hello")),
    }
}

pub async fn write_envelope(out: &mut (impl AsyncWrite + Unpin), envelope: &[u8]) -> io::Result<()> {
    write(out, ENVELOPE, envelope).await
}

pub async fn read_envelope(input: &mut (impl AsyncRead + Unpin)) -> io::Result<Vec<u8>> {
    read(input, ENVELOPE, MAX_ENVELOPE).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frames_have_the_octets_of_the_apps() {
        let mut out = Vec::new();
        write_hello(&mut out, "cc-0123abcd", "t").await.unwrap();
        write_envelope(&mut out, &[7, 8]).await.unwrap();
        assert_eq!(out, [&[0, 0, 0, 14, 0][..], b"cc-0123abcd\nt", &[0, 0, 0, 3, 1, 7, 8]].concat());
        let mut input = &out[..];
        assert_eq!(read_hello(&mut input).await.unwrap(), ("cc-0123abcd".into(), "t".into()));
        assert_eq!(read_envelope(&mut input).await.unwrap(), [7, 8]);
    }

    #[tokio::test]
    async fn the_largest_envelope_passes_and_one_octet_more_does_not() {
        for (size, fits) in [(MAX_ENVELOPE, true), (MAX_ENVELOPE + 1, false)] {
            let mut out = Vec::new();
            write_envelope(&mut out, &vec![0; size]).await.unwrap();
            assert_eq!(read_envelope(&mut &out[..]).await.is_ok(), fits);
        }
    }

    #[test]
    fn names() {
        assert!(is_name(&random_name().unwrap()));
        assert_eq!(device_name("cc-0123abcd (2)"), Some("cc-0123abcd"));
        for other in ["cc-0123ABCD", "cc-0123abc", "Annas Mac mini", "cc-0123abcä"] {
            assert_eq!(device_name(other), None);
        }
    }
}
