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

/// Подключение с таймаутом 10 c. TLS-руты — bundled Mozilla (webpki-roots),
/// что одинаково работает на Android/iOS/Linux/Windows.
pub async fn connect_ws(url: &str) -> anyhow::Result<WsStream> {
    let (ws, _resp) = tokio::time::timeout(Duration::from_secs(10), connect_async(url))
        .await
        .context("upstream WS connect timeout")?
        .context("upstream WS handshake failed")?;
    Ok(ws)
}