//! Локальный слушатель: принимает MTProto-клиенты (Telegram) на 127.0.0.1.

use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use log;
use tokio::io::AsyncReadExt;
use tokio::net::{TcpSocket, TcpStream};
use tokio::sync::Notify;

use crate::bridge::{self, BridgeCfg, Route};
use crate::config::Cli;
use crate::crypto;

pub async fn run(
    cli: Cli,
    secret: [u8; 16],
    shutdown: Arc<Notify>,
) -> anyhow::Result<()> {
    // Резолвим хост как в оригинале (getaddrinfo-семантика): поддержим и IPv4,
    // и IPv6 (--host ::1).
    let addrs: Vec<SocketAddr> = (cli.host.as_str(), cli.port)
        .to_socket_addrs()
        .context("cannot resolve listen host")?
        .collect();
    let first = *addrs.first().context("cannot resolve listen host")?;

    let listener = {
        let socket = match first {
            SocketAddr::V4(_) => TcpSocket::new_v4().context("IPv4 socket")?,
            SocketAddr::V6(_) => TcpSocket::new_v6().context("IPv6 socket")?,
        };
        socket.set_reuseaddr(true)?;
        socket.bind(first)?;
        socket.listen(1024)?
    };
    log::info!("listening on {}", listener.local_addr()?);

    loop {
        tokio::select! {
            acc = listener.accept() => {
                let (stream, peer) = acc?;
                // TCP_NODELAY: минимизируем задержки и число мелких записей.
                let _ = stream.set_nodelay(true);
                let cli = cli.clone();
                let shutdown = shutdown.clone();
                tokio::spawn(async move {
                    if let Err(e) =
                        handle_client(stream, secret, cli, shutdown).await
                    {
                        log::debug!("[{}] session ended: {:#}", peer, e);
                    }
                });
            }
            _ = shutdown.notified() => {
                log::info!("listener stopped by shutdown signal");
                break;
            }
        }
    }
    Ok(())
}

async fn handle_client(
    mut stream: TcpStream,
    secret: [u8; 16],
    cli: Cli,
    shutdown: Arc<Notify>,
) -> anyhow::Result<()> {
    // 64-байтовый obfs2-init клиента, таймаут 10 c (как в оригинале).
    let mut init = [0u8; crypto::HANDSHAKE_LEN];
    tokio::time::timeout(
        Duration::from_secs(10),
        stream.read_exact(&mut init),
    )
    .await
    .context("handshake timeout")?
    .context("client disconnected before handshake")?;

    let hs = crypto::parse_handshake(&init, &secret)
        .context("bad handshake (wrong secret or protocol)")?;

    let mut dc = hs.dc;
    let mut is_test = cli.force_test_dc;
    if dc >= 10000 {
        // Telegram test DC-и кодируются как 10000+dc.
        dc -= 10000;
        is_test = true;
    }

    let cfg = BridgeCfg {
        ping_interval: Duration::from_secs(cli.ping_interval_secs),
        cf_workers: cli.cf_worker.clone(),
    };

    let is_media = hs.is_media;
    bridge::run_bridge(
        stream,
        hs,
        secret,
        Route {
            dc,
            is_media,
            is_test,
        },
        cfg,
        shutdown,
    )
    .await
}