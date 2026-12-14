//! tg-ws-mobile — локальный MTProto-over-WebSocket прокси для Telegram.
//!
//! Архитектура (порт протокола Flowseal/tg-ws-proxy):
//!
//!   Telegram (dd/ee-секрет)
//!        |  TCP 127.0.0.1:1443, obfs2 64-байтовый init
//!        v
//!   [server.rs]  парсит handshake, определяет DC/media
//!        v
//!   [bridge.rs]  ре-шифровка AES-256-CTR (клиент. ключ <-> ключ relay),
//!                нарезка на MTProto-пакеты [splitter.rs],
//!                каждый пакет = один бинарный WS-фрейм
//!        v
//!   [upstream.rs]  wss://kws{dc}.web.telegram.org/apiws (rustls TLS)
//!
//! Батарея/Doze: ни одного фонового таймера или потока. В покое процесс
//! полностью стоит на epoll/kqueue и «засыпает» вместе с телефоном. При
//! пробуждении мёртвый сокет ловится read-timeout'ом, сессия закрывается,
//! клиент переподключается — контекст восстанавливается без блокировок.

mod bridge;
mod config;
mod crypto;
mod server;
mod splitter;
mod upstream;

use std::sync::Arc;

use anyhow::Context;
use clap::Parser;
use log;
use tokio::sync::Notify;

fn main() -> anyhow::Result<()> {
    let cli = config::Cli::parse();
    let secret = cli.resolve_secret()?;

    env_logger::Builder::new()
        .filter_level(if cli.verbose {
            log::LevelFilter::Debug
        } else {
            log::LevelFilter::Info
        })
        .format_target(false)
        .init();

    // На мобильных устройствах ограничиваем число worker-потоков: лишние
    // потоки = лишние пробуждения CPU.
    let threads = cli.threads.unwrap_or_else(|| {
        let cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2);
        cpus.min(2).max(1)
    });

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(threads)
        .enable_all()
        .build()
        .context("failed to build tokio runtime")?;

    rt.block_on(run(cli, secret))
}

async fn run(cli: config::Cli, secret: [u8; 16]) -> anyhow::Result<()> {
    let shutdown = Arc::new(Notify::new());

    // Graceful shutdown: Ctrl-C + SIGTERM (Termux/systemd шлют именно его).
    {
        let shutdown = shutdown.clone();
        tokio::spawn(async move {
            #[cfg(unix)]
            {
                let mut term = tokio::signal::unix::signal(
                    tokio::signal::unix::SignalKind::terminate(),
                )
                .ok();
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = async {
                        match term.as_mut() {
                            Some(s) => { s.recv().await; }
                            None => std::future::pending().await,
                        }
                    } => {}
                }
            }
            #[cfg(not(unix))]
            {
                let _ = tokio::signal::ctrl_c().await;
            }
            log::info!("shutdown signal received, draining sessions...");
            shutdown.notify_waiters();
        });
    }

    let link_host = if cli.host == "0.0.0.0" {
        "<LAN_IP_ТЕЛЕФОНА>".to_string()
    } else {
        cli.host.clone()
    };
    log::info!("secret:      dd{}", hex::encode(secret));
    log::info!("connect with tg://proxy link:");
    log::info!(
        "  tg://proxy?server={}&port={}&secret=dd{}",
        link_host,
        cli.port,
        hex::encode(secret)
    );
    log::info!("ping_interval={}s, threads-limited runtime, no background timers",
        cli.ping_interval_secs);

    server::run(cli, secret, shutdown).await
}