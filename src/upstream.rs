//! Upstream WebSocket-соединения к kws-эндпоинтам Telegram
//! (порт `utils.ws_domains` + `RawWebSocket.connect` из оригинала).

use std::time::Duration;

use anyhow::Context;
use tokio::net::TcpStream;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

pub type WsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Кандидаты URL по приоритету: для media-трафика сначала kws{dc}-1
/// (как в `ws_domains` оригинала), затем kws{dc}. DC 203 маппится на 2.
pub fn candidate_urls(dc: u16, is_media: bool, is_test: bool) -> Vec<String> {
    let dc = if dc == 203 { 2 } else { dc };
    let path = if is_test { "/apiws_test" } else { "/apiws" };

    let mut domains: Vec<String> = Vec::new();
    if is_media {
        domains.push(format!("kws{}-1.web.telegram.org", dc));
    }
    domains.push(format!("kws{}.web.telegram.org", dc));

    domains
        .into_iter()
        .map(|d| format!("wss://{}:443{}", d, path))
        .collect()
}

/// IP дата-центров (порт DC_DEFAULT_IPS/DC_TEST_IPS из оригинала).
pub fn dc_ip(dc: u16, is_test: bool) -> Option<&'static str> {
    if is_test {
        match dc {
            1 => Some("149.154.175.10"),
            2 => Some("149.154.167.40"),
            3 => Some("149.154.175.117"),
            _ => None,
        }
    } else {
        match dc {
            // DC1 — как в DC_DEFAULT_IPS оригинала ( Flowseal utils.py).
            // Примечание: в документации Telegram встречается и 149.154.167.50.
            1 => Some("149.154.175.50"),
            2 => Some("149.154.167.51"),
            3 => Some("149.154.175.100"),
            4 => Some("149.154.167.91"),
            5 => Some("149.154.171.5"),
            203 => Some("91.105.192.100"),
            _ => None,
        }
    }
}

/// URL'ы CF-Worker fallback: `wss://<worker>/apiws?dst=<dc-ip>` —
/// протокол `_cfproxy_worker_fallback` оригинала (Worker ждёт pathname
/// `/apiws` и параметр `dst`, дальше просто реит WS<->TCP на 443).
pub fn cf_worker_urls(domains: &[String], dc: u16, is_test: bool) -> Vec<String> {
    let dst = match dc_ip(dc, is_test) {
        Some(ip) => ip,
        None => return Vec::new(),
    };
    domains
        .iter()
        .map(|d| format!("wss://{}/apiws?dst={}", d.trim(), dst))
        .collect()
}

/// Подключение с таймаутом 10 c. TLS-руты — bundled Mozilla (webpki-roots),
/// что одинаково работает на Android/iOS/Linux/Windows.
pub async fn connect_ws(url: &str) -> anyhow::Result<WsStream> {
    let (ws, _resp) = tokio::time::timeout(Duration::from_secs(10), connect_async(url))
        .await
        .context("upstream WS connect timeout")?
        .context("upstream WS handshake failed")?;
    Ok(ws)
}