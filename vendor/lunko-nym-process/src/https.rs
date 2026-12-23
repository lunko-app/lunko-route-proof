//! One HTTPS request over a connection the tunnel made: TLS with the built-in roots, then HTTP/1.1, and
//! a record of whether any of the request left. The connection is whatever `Io` the caller hands in, so
//! the same code runs over the Nym tunnel and, in the tests, over a pipe.

use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};

use base64::Engine;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Bytes;
use hyper_util::rt::TokioIo;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::policy::Fate;
use crate::protocol::{Why, MAX_RESPONSE_BODY};

/// The request as the process sends it.
#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    pub host: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// A response, whole.
#[derive(Debug, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    /// The body as base64, for the answer line.
    pub fn body_base64(&self) -> String {
        base64::engine::general_purpose::STANDARD.encode(&self.body)
    }
}

/// Why a request ended without a response, and whether any of it left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Broke {
    pub why: Why,
    pub fate: Fate,
}

/// Marks the moment the first byte of the request is handed on: from then on its fate is unknown.
#[derive(Debug, Default, Clone)]
pub struct Left(Arc<AtomicBool>);

impl Left {
    /// Marks the request as begun to leave.
    pub fn mark(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn fate(&self) -> Fate {
        if self.0.load(Ordering::SeqCst) {
            Fate::Unknown
        } else {
            Fate::NotSent
        }
    }
}

/// A connection that sets [`Left`] once a write takes its first byte.
struct Watched<S> {
    inner: S,
    left: Left,
}

impl<S: AsyncRead + Unpin> AsyncRead for Watched<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Watched<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let written = Pin::new(&mut self.inner).poll_write(cx, buf);
        // A write that took bytes has handed them on; one that failed or waits took none.
        if matches!(written, Poll::Ready(Ok(n)) if n > 0) {
            self.left.mark();
        }
        written
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// TLS with the built-in roots (webpki-roots), no client certificate, no early data.
pub fn tls() -> tokio_rustls::TlsConnector {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    let config = CONFIG.get_or_init(|| {
        let roots = rustls::RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        // ring has no post-quantum key exchange; this path is classical TLS and claims nothing more.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("the ring provider takes the default versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Arc::new(config)
    });
    tokio_rustls::TlsConnector::from(config.clone())
}

/// Why a TLS handshake failed, from its error.
pub fn handshake_failure(error: &std::io::Error) -> Why {
    let tls = error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<rustls::Error>());
    match tls {
        Some(
            rustls::Error::InvalidCertificate(_)
            | rustls::Error::NoCertificatesPresented
            | rustls::Error::UnsupportedNameType,
        ) => Why::CertificateInvalid,
        Some(rustls::Error::AlertReceived(_)) => Why::CertificateInvalid,
        _ => Why::CutBeforeSend,
    }
}

/// TLS to `host` over `io`. Nothing of the request has left when this fails.
pub async fn secure<Io>(
    io: Io,
    host: &str,
    tls: &tokio_rustls::TlsConnector,
) -> Result<tokio_rustls::client::TlsStream<Io>, Why>
where
    Io: AsyncRead + AsyncWrite + Unpin,
{
    let name = ServerName::try_from(host.to_string()).map_err(|_| Why::RecipientRefused)?;
    tls.connect(name, io)
        .await
        .map_err(|error| handshake_failure(&error))
}

/// The request over a connection already secured, read to the end; `left` says whether any of it left.
pub async fn exchange<S>(stream: S, request: &Request, left: &Left) -> Result<Response, Broke>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let broke = |why: Why, left: &Left| Broke {
        why,
        fate: left.fate(),
    };
    let watched = Watched {
        inner: stream,
        left: left.clone(),
    };
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(watched))
        .await
        .map_err(|_| broke(Why::CutBeforeSend, left))?;
    let driver = tokio::spawn(async move {
        let _ = connection.await;
    });
    let mut builder = hyper::Request::builder()
        .method(request.method.as_str())
        .uri(request.path.as_str())
        .header("host", request.host.as_str())
        .header("connection", "close");
    for (name, value) in &request.headers {
        builder = builder.header(name.as_str(), value.as_str());
    }
    let outgoing = builder
        .body(Full::new(Bytes::from(request.body.clone())))
        .map_err(|_| broke(Why::BadAsk, left))?;
    let result = async {
        let response = sender
            .send_request(outgoing)
            .await
            .map_err(|_| broke(cut(left), left))?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                Some((name.as_str().to_string(), value.to_str().ok()?.to_string()))
            })
            .collect();
        let body = Limited::new(response.into_body(), MAX_RESPONSE_BODY)
            .collect()
            .await
            .map_err(|error| {
                if error
                    .downcast_ref::<http_body_util::LengthLimitError>()
                    .is_some()
                {
                    broke(Why::TooLarge, left)
                } else {
                    broke(Why::CutAfterSend, left)
                }
            })?
            .to_bytes()
            .to_vec();
        Ok(Response {
            status,
            headers,
            body,
        })
    }
    .await;
    driver.abort();
    result
}

/// How a break reads given whether the request had begun to leave.
fn cut(left: &Left) -> Why {
    match left.fate() {
        Fate::NotSent => Why::CutBeforeSend,
        Fate::Unknown => Why::CutAfterSend,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn get() -> Request {
        Request {
            method: "GET".into(),
            host: "api.example.com".into(),
            path: "/v1/models".into(),
            headers: vec![("accept".into(), "application/json".into())],
            body: Vec::new(),
        }
    }

    /// Reads one request head from the server's side of the pipe.
    async fn head(server: &mut tokio::io::DuplexStream) -> String {
        let mut got = Vec::new();
        let mut byte = [0u8; 1];
        while !got.ends_with(b"\r\n\r\n") {
            if server.read(&mut byte).await.unwrap_or(0) == 0 {
                break;
            }
            got.push(byte[0]);
        }
        String::from_utf8_lossy(&got).into_owned()
    }

    #[tokio::test]
    async fn a_response_comes_back_whole_and_the_request_names_only_its_host() {
        let (client, mut server) = tokio::io::duplex(64 * 1024);
        let serve = tokio::spawn(async move {
            let head = head(&mut server).await;
            server
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\nx-a: b\r\n\r\nhello")
                .await
                .unwrap();
            head
        });
        let left = Left::default();
        let response = exchange(client, &get(), &left).await.expect("a response");
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"hello");
        assert!(response.headers.contains(&("x-a".into(), "b".into())));
        let head = serve.await.unwrap();
        assert!(head.starts_with("GET /v1/models HTTP/1.1\r\n"), "{head}");
        assert!(head.contains("host: api.example.com\r\n"), "{head}");
        assert!(head.contains("connection: close\r\n"), "{head}");
    }

    #[tokio::test]
    async fn a_break_before_the_request_leaves_is_not_sent() {
        let (client, server) = tokio::io::duplex(64);
        drop(server);
        let left = Left::default();
        // The pipe is gone before hyper writes: nothing could leave.
        let broke = exchange(client, &get(), &left)
            .await
            .expect_err("no response");
        assert_eq!(broke.why, Why::CutBeforeSend, "{broke:?}");
        assert_eq!(
            broke.fate,
            Fate::NotSent,
            "a request that never left was counted as sent"
        );
    }

    #[tokio::test]
    async fn a_break_after_the_request_left_is_of_unknown_fate() {
        let (client, mut server) = tokio::io::duplex(64 * 1024);
        let serve = tokio::spawn(async move {
            let _ = head(&mut server).await;
            drop(server);
        });
        let left = Left::default();
        let broke = exchange(client, &get(), &left)
            .await
            .expect_err("no response");
        serve.await.unwrap();
        assert_eq!(
            broke.fate,
            Fate::Unknown,
            "a request that left was counted as not sent"
        );
        assert_eq!(broke.why, Why::CutAfterSend);
    }

    #[tokio::test]
    async fn a_response_larger_than_the_limit_is_refused() {
        let (client, mut server) = tokio::io::duplex(64 * 1024);
        tokio::spawn(async move {
            let _ = head(&mut server).await;
            let size = MAX_RESPONSE_BODY + 1;
            let _ = server
                .write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {size}\r\n\r\n").as_bytes())
                .await;
            let chunk = vec![b'x'; 64 * 1024];
            let mut sent = 0;
            while sent < size {
                let n = chunk.len().min(size - sent);
                if server.write_all(&chunk[..n]).await.is_err() {
                    break;
                }
                sent += n;
            }
        });
        let broke = exchange(client, &get(), &Left::default())
            .await
            .expect_err("too large");
        assert_eq!(broke.why, Why::TooLarge);
    }

    #[test]
    fn a_certificate_that_does_not_check_out_reads_as_such() {
        let bad = std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            rustls::Error::InvalidCertificate(rustls::CertificateError::Expired),
        );
        assert_eq!(handshake_failure(&bad), Why::CertificateInvalid);
        let wrong_name = std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            rustls::Error::InvalidCertificate(rustls::CertificateError::NotValidForName),
        );
        assert_eq!(handshake_failure(&wrong_name), Why::CertificateInvalid);
        let reset = std::io::Error::from(std::io::ErrorKind::ConnectionReset);
        assert_eq!(handshake_failure(&reset), Why::CutBeforeSend);
    }
}
