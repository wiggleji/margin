//! Shared HTTP agent: blocking `ureq` (no async runtime → small binary).
//! TLS uses the OS trust store (rustls-platform-verifier), so corporate
//! TLS-inspection CAs installed in the macOS Keychain just work, and
//! `HTTPS_PROXY` / `NO_PROXY` are honoured.

use std::time::Duration;

pub(crate) fn agent() -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .tls_config(tls)
        .user_agent("margin-git-client")
        .middleware(log_request)
        .build()
        .into()
}

/// Every web request in the log (DEBUG; failures at WARN): method, host and
/// path (no query: it can carry search terms), status and time. Headers,
/// where the tokens are, are never written.
fn log_request(req: ureq::http::Request<ureq::SendBody>, next: ureq::middleware::MiddlewareNext) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    let what = format!("{} {}{}", req.method(), req.uri().host().unwrap_or(""), req.uri().path());
    let started = std::time::Instant::now();
    let res = next.handle(req);
    let ms = started.elapsed().as_millis();
    match &res {
        Ok(r) if r.status().is_success() || r.status().as_u16() == 304 => crate::log_debug!("http {what} · {} · {ms} ms", r.status().as_u16()),
        Ok(r) => crate::log_warn!("http {what} · {} · {ms} ms", r.status().as_u16()),
        Err(e) => crate::log_warn!("http {what} · failed: {e} · {ms} ms"),
    }
    res
}
