//! CLI-конфигурация (порт аргументов оригинала, урезанный до мобильного ядра).

use anyhow::Context;
use clap::Parser;
use log;
use rand::{RngCore, rngs::OsRng};

#[derive(Parser, Debug, Clone)]
#[command(
    name = "tg-ws-mobile",
    version,
    about = "Battery-friendly local MTProto-over-WebSocket proxy for Telegram \
             (protocol port of Flowseal/tg-ws-proxy)"
)]
pub struct Cli {
    /// Адрес прослушивания (на телефоне всегда 127.0.0.1).
    #[arg(long, default_value = "127.0.0.1")]
    pub host: String,

    /// Порт прослушивания.
    #[arg(long, default_value_t = 1443)]
    pub port: u16,

    /// MTProto-секрет (ровно 32 hex-символа). Генерируется случайно, если не задан.
    #[arg(long)]
    pub secret: Option<String>,

    /// Интервал WS keep-alive пингов, пока жива сессия (сек).
    /// Больше интервал — меньше будильников modem'а и меньше расход батареи.
    #[arg(long, default_value_t = 60)]
    pub ping_interval_secs: u64,

    /// Число worker-потоков runtime (по умолчанию min(2, CPU), но не больше 2 —
    /// на телефоне лишние потоки только жгут батарею).
    #[arg(long)]
    pub threads: Option<usize>,

    /// Маршрутизировать весь трафик в TEST-DC Telegram (для отладки).
    #[arg(long)]
    pub force_test_dc: bool,

    /// Домены Cloudflare Workers для fallback (через запятую).
    /// Worker релеит WS<->TCP к IP дата-центра; см. worker/cf-worker.js.
    #[arg(long, value_delimiter = ',')]
    pub cf_worker: Vec<String>,

    /// Подробенный лог.
    #[arg(short, long)]
    pub verbose: bool,
}

impl Cli {
    /// Валидирует заданный секрет либо генерирует новый (16 байт, как в оригинале).
    pub fn resolve_secret(&self) -> anyhow::Result<[u8; 16]> {
        match self.secret.as_deref() {
            Some(s) => {
                let s = s.trim();
                anyhow::ensure!(
                    s.len() == 32,
                    "secret must be exactly 32 hex characters"
                );
                let bytes = hex::decode(s).context("secret must be valid hex")?;
                anyhow::ensure!(bytes.len() == 16, "secret must be 16 bytes");
                Ok(bytes.try_into().unwrap())
            }
            None => {
                let mut b = [0u8; 16];
                OsRng.fill_bytes(&mut b);
                log::info!("Generated secret: {}", hex::encode(b));
                Ok(b)
            }
        }
    }
}