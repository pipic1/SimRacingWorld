use crate::{Config, GeoError};
use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};
use ureq::{
    Agent, Body,
    http::Response,
    tls::{PemItem, RootCerts, TlsConfig, parse_pem},
};

const MAX_BODY: u64 = 128 * 1024 * 1024;

/// Agent partagé pour réutiliser les connexions.
#[expect(deprecated, reason = "aws-lc, recommandé à la place de ring, impose un compilateur C++")]
fn agent() -> &'static Agent {
    static AGENT: OnceLock<Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        let tls = TlsConfig::builder()
            .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .root_certs(system_roots().unwrap_or(RootCerts::WebPki))
            .build();
        Agent::config_builder()
            .tls_config(tls)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(10)))
            .build()
            .into()
    })
}

/// Autorités de `SSL_CERT_FILE`, nécessaires derrière un proxy d'entreprise.
fn system_roots() -> Option<RootCerts> {
    let pem = std::fs::read(std::env::var_os("SSL_CERT_FILE")?).ok()?;
    let certs: Vec<_> = parse_pem(&pem)
        .filter_map(|item| match item {
            Ok(PemItem::Certificate(c)) => Some(c),
            _ => None,
        })
        .collect();
    (!certs.is_empty()).then(|| RootCerts::new_with_certs(&certs))
}

pub(crate) fn get(cfg: &Config, url: &str, timeout_s: u64) -> Result<Vec<u8>, GeoError> {
    let sent = agent()
        .get(url)
        .header("User-Agent", &cfg.user_agent)
        .config()
        .timeout_global(Some(Duration::from_secs(timeout_s)))
        .build()
        .call();
    read(url, sent)
}

pub(crate) fn post(
    cfg: &Config,
    url: &str,
    content_type: &str,
    body: &str,
    timeout_s: u64,
) -> Result<Vec<u8>, GeoError> {
    let sent = agent()
        .post(url)
        .header("User-Agent", &cfg.user_agent)
        .header("Content-Type", content_type)
        .config()
        .timeout_global(Some(Duration::from_secs(timeout_s)))
        .build()
        .send(body);
    read(url, sent)
}

fn read(url: &str, sent: Result<Response<Body>, ureq::Error>) -> Result<Vec<u8>, GeoError> {
    let network = |e: ureq::Error| GeoError::Network { host: host(url), reason: e.to_string() };
    let mut resp = sent.map_err(network)?;
    let status = resp.status().as_u16();
    if status != 200 {
        let retry_after_s =
            resp.headers().get("retry-after").and_then(|v| v.to_str().ok()?.trim().parse().ok());
        return Err(GeoError::Status { host: host(url), status, retry_after_s });
    }
    resp.body_mut().with_config().limit(MAX_BODY).read_to_vec().map_err(network)
}

fn host(url: &str) -> String {
    url.split("//").nth(1).and_then(|r| r.split('/').next()).unwrap_or(url).to_owned()
}

/// Essaie chaque serveur, puis recommence après une pause croissante tant que
/// l'erreur est passagère.
pub(crate) fn with_retries(
    cfg: &Config,
    urls: &[String],
    rounds: u32,
    mut call: impl FnMut(&str) -> Result<Vec<u8>, GeoError>,
) -> Result<Vec<u8>, GeoError> {
    let mut last = GeoError::Invalid("aucun serveur configuré");
    for round in 0..rounds {
        if round > 0 {
            let asked = match &last {
                GeoError::Status { retry_after_s: Some(s), .. } => Duration::from_secs(*s),
                _ => Duration::ZERO,
            };
            let pause = cfg.retry_delay * 2u32.pow(round - 1);
            std::thread::sleep(pause.max(asked).min(Duration::from_secs(30)));
        }
        let mut transient = false;
        for url in urls {
            match call(url) {
                Ok(bytes) => return Ok(bytes),
                Err(e) => {
                    log::warn!("{e}");
                    transient |= e.is_transient();
                    last = e;
                }
            }
        }
        if !transient {
            break;
        }
    }
    Err(last)
}
