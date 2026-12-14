//! Мост «локальный TCP-клиент <-> upstream WebSocket» с ре-шифровкой.
//!
//! Порт `bridge_ws_reencrypt` из Flowseal/tg-ws-proxy:
//!   клиентский шифротекст -> cl_dec -> tg_enc -> WS-фреймы
//!   WS-данные             -> tg_dec -> cl_enc -> клиентский TCP
//!
//! Энергоэффективность:
//!   * никаких фоновых потоков и опроса — всё на epoll/kqueue Tokio;
//!   * keep-alive WS ping только пока жива сессия и только с заданным
//!     интервалом (по умолчанию 60 c);
//!   * read-timeout = 3 * ping_interval: при Doze-заморозке сети мёртвый
//!     сокет обнаруживается сразу после пробуждения, сессия закрывается,
//!     а клиент (Telegram) мгновенно переподключается;
//!   * reconnect-логика отделена: при обрыве upstream сессия корректно
//!     завершается, новый MTProto-сеанс поднимает сам клиент.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use bytes::BytesMut;
use ctr::cipher::StreamCipher;
use futures_util::{SinkExt, StreamExt, stream::SplitSink, stream::SplitStream};
use log;
use tokio::io::{self, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Notify;
use tokio_tungstenite::tungstenite::Message;

use crate::crypto::{self, AesCtr, ClientHandshake, CryptoCtx};
use crate::splitter::{Frame, MsgSplitter};
use crate::upstream::{self, WsStream};

#[derive(Clone, Copy)]
pub struct Route {
    pub dc: u16,
    pub is_media: bool,
    pub is_test: bool,
}

#[derive(Clone)]
pub struct BridgeCfg {
    pub ping_interval: Duration,
    /// Домены CF Workers для fallback (пусто = выключено).
    pub cf_workers: Vec<String>,
}

impl BridgeCfg {
    pub fn read_timeout(&self) -> Duration {
        // Мёртвый сокет после Doze должен отвалиться быстро, но не раньше,
        // чем два пропущенных пинга + запас.
        self.ping_interval * 3
    }
}

// Парные шифры: каждая ветка select! забирает себе свой мутабельный объект.
struct UpCipher {
    dec: AesCtr,
    enc: AesCtr,
}
struct DownCipher {
    dec: AesCtr,
    enc: AesCtr,
}

enum Up {
    /// Клиент закрыл соединение (норма).
    Eof,
    Err,
    Shut,
}

enum Down {
    /// Upstream закрылся/умер — сессию не переживём, клиент переподключится.
    Closed,
    Err,
    Shut,
}

enum Event {
    Up(Up),
    Down(Down),
}

const RECV_BUF: usize = 64 * 1024;

pub async fn run_bridge(
    client: TcpStream,
    hs: ClientHandshake,
    secret: [u8; 16],
    route: Route,
    cfg: BridgeCfg,
    shutdown: Arc<Notify>,
) -> anyhow::Result<()> {
    let proto_tag = match hs.proto_int {
        crypto::PROTO_ABRIDGED_INT => crypto::PROTO_TAG_ABRIDGED,
        crypto::PROTO_INTERMEDIATE_INT => crypto::PROTO_TAG_INTERMEDIATE,
        _ => crypto::PROTO_TAG_SECURE,
    };
    let dc_idx: i16 = if route.is_media {
        // wrapping_neg: клиент может прислать dc_idx == i16::MIN, и обычное
        // отрицание паниковало бы в debug-сборке.
        (route.dc as i16).wrapping_neg()
    } else {
        route.dc as i16
    };

    let relay_init = crypto::generate_relay_init(proto_tag, dc_idx);
    let ctx = crypto::build_crypto_ctx(&hs.dec_prekey_iv, &secret, &relay_init);
    let CryptoCtx {
        cl_dec,
        cl_enc,
        tg_enc,
        tg_dec,
    } = ctx;
    let mut up = UpCipher { dec: cl_dec, enc: tg_enc };
    let mut down = DownCipher {
        dec: tg_dec,
        enc: cl_enc,
    };

    // Подключение к kws-эндпоинту: перебираем кандидатов URL.
    let mut ws = None;
    let mut last_err = None;
    for url in upstream::candidate_urls(route.dc, route.is_media, route.is_test) {
        match upstream::connect_ws(&url).await {
            Ok(s) => {
                ws = Some(s);
                break;
            }
            Err(e) => {
                log::debug!("upstream {} failed: {:#}", url, e);
                last_err = Some(e);
            }
        }
    }
    // Fallback: CF Worker (релеит WS<->TCP к IP дата-центра со стороны
    // Cloudflare). Включается --cf-worker; имеет смысл на сетях, где прямые
    // kws-эндпоинты и TCP до DC заблокированы, а workers.dev проходит.
    if ws.is_none() && !cfg.cf_workers.is_empty() {
        log::info!(
            "DC{}: direct upstream unreachable, trying CF worker fallback",
            route.dc
        );
        for url in upstream::cf_worker_urls(&cfg.cf_workers, route.dc, route.is_test) {
            match upstream::connect_ws(&url).await {
                Ok(s) => {
                    log::info!("DC{}: CF worker fallback connected via {}", route.dc, url);
                    ws = Some(s);
                    break;
                }
                Err(e) => log::debug!("cf worker {} failed: {:#}", url, e),
            }
        }
    }

    let mut ws = ws.with_context(|| {
        format!(
            "no upstream WS endpoint reachable for DC{}{}",
            route.dc,
            if route.is_media { " (media)" } else { "" }
        )
    })?;
    if let Some(e) = last_err {
        log::warn!("last upstream error: {:#}", e);
    }

    // Первый кадр соединения — relay_init (обфускация obfs2 для сервера).
    ws.send(Message::Binary(relay_init.to_vec()))
        .await
        .context("ws send relay_init")?;

    let (mut sink, mut stream) = ws.split();
    let splitter = MsgSplitter::new(hs.proto_int);
    let (crd, cwr) = io::split(client);

    let event = tokio::select! {
        up = tcp_to_ws(crd, sink, splitter, &mut up, &cfg, shutdown.clone()) => {
            Event::Up(up.0)
        }
        down = ws_to_tcp(stream, cwr, &mut down, &cfg, shutdown.clone()) => {
            Event::Down(down.0)
        }
    };

    match event {
        Event::Up(Up::Eof) => log::debug!("DC{}: client closed session", route.dc),
        Event::Up(Up::Shut) => log::debug!("DC{}: session shut down", route.dc),
        _ => log::debug!("DC{}: upstream session ended", route.dc),
    }
    // Drop'ы крыл закрывают оба сокета; Telegram-клиент автоматически
    // переподключится и поднимет новый сеанс.
    Ok(())
}

/// Клиент -> Telegram. Возвращает статус и объект sink (для симметрии).
async fn tcp_to_ws(
    mut rd: impl AsyncRead + Unpin,
    mut sink: SplitSink<WsStream, Message>,
    splitter: MsgSplitter,
    ciphers: &mut UpCipher,
    cfg: &BridgeCfg,
    shutdown: Arc<Notify>,
) -> (Up, SplitSink<WsStream, Message>) {
    let mut acc = BytesMut::with_capacity(RECV_BUF);
    let mut ticker = tokio::time::interval(cfg.ping_interval);
    // Пропускаем немедленный первый тик, чтобы не будить modem ради пинга
    // сразу после подключения.
    ticker.reset();
    let mut splitter = splitter;

    loop {
        tokio::select! {
            r = rd.read_buf(&mut acc) => {
                let n = match r {
                    Ok(0) => {
                        // EOF: сбрасываем остаток как последний кадр
                        // (порт MsgSplitter.flush).
                        if !acc.is_empty() {
                            let mut tail = acc.split_to(acc.len());
                            ciphers.enc.apply_keystream(&mut tail);
                            if sink.send(Message::Binary(tail.to_vec())).await.is_err() {
                                return (Up::Err, sink);
                            }
                        }
                        return (Up::Eof, sink);
                    }
                    Ok(n) => n,
                    Err(e) => {
                        log::debug!("client read error: {e}");
                        return (Up::Err, sink);
                    }
                };

                // Дешифруем только freshly прочитанный хвост: CTR-поток
                // непрерывен, смещение = длина уже буферизованных байт.
                let start = acc.len() - n;
                ciphers.dec.apply_keystream(&mut acc[start..]);

                if splitter.is_disabled() {
                    // Фрейминг признан непригодным — шлём как есть.
                    let mut f = acc.split_to(acc.len());
                    ciphers.enc.apply_keystream(&mut f);
                    if sink.send(Message::Binary(f.to_vec())).await.is_err() {
                        return (Up::Err, sink);
                    }
                    continue;
                }

                loop {
                    match splitter.frame_len(&acc) {
                        Frame::NeedMore => break,
                        Frame::Malformed => {
                            splitter.disable();
                            if !acc.is_empty() {
                                let mut f = acc.split_to(acc.len());
                                ciphers.enc.apply_keystream(&mut f);
                                if sink.send(Message::Binary(f.to_vec())).await.is_err() {
                                    return (Up::Err, sink);
                                }
                            }
                            break;
                        }
                        Frame::Ready(len) => {
                            // split_to забирает префикс без копирования;
                            // шифруем кадр на месте и отдаём во владение
                            // WS-стек (Bytes — без лишней копии).
                            let mut f = acc.split_to(len);
                            ciphers.enc.apply_keystream(&mut f);
                            if sink.send(Message::Binary(f.to_vec())).await.is_err() {
                                return (Up::Err, sink);
                            }
                        }
                    }
                }
            }
            _ = ticker.tick() => {
                if sink.send(Message::Ping(Vec::new())).await.is_err() {
                    return (Up::Err, sink);
                }
            }
            _ = shutdown.notified() => {
                return (Up::Shut, sink);
            }
        }
    }
}

/// Telegram -> клиент.
async fn ws_to_tcp(
    mut stream: SplitStream<WsStream>,
    mut wr: impl AsyncWrite + Unpin,
    ciphers: &mut DownCipher,
    cfg: &BridgeCfg,
    shutdown: Arc<Notify>,
) -> (Down, SplitStream<WsStream>) {
    let read_timeout = cfg.read_timeout();
    loop {
        tokio::select! {
            r = tokio::time::timeout(read_timeout, stream.next()) => {
                match r {
                    Err(_) => {
                        log::debug!("upstream read timeout (dead socket?)");
                        return (Down::Err, stream);
                    }
                    Ok(msg) => match msg {
                        Some(Ok(Message::Binary(b))) => {
                            // Одна копия Bytes->Vec ради in-place дешифровки;
                            // дальше пишем напрямую из буфера.
                            let mut buf = b.to_vec();
                            ciphers.dec.apply_keystream(&mut buf);
                            ciphers.enc.apply_keystream(&mut buf);
                            if wr.write_all(&buf).await.is_err() {
                                return (Down::Err, stream);
                            }
                        }
                        Some(Ok(Message::Close(_))) => return (Down::Closed, stream),
                        // Text/Ping/Pong: ping-и tungstenite отвечает сам.
                        Some(Ok(_)) => {}
                        Some(Err(e)) => {
                            log::debug!("upstream ws error: {e}");
                            return (Down::Err, stream);
                        }
                        None => return (Down::Closed, stream),
                    }
                }
            }
            _ = shutdown.notified() => {
                return (Down::Shut, stream);
            }
        }
    }
}