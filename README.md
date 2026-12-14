# tg-ws-mobile

Батарею-берущий локальный MTProto-over-WebSocket прокси для Telegram.
Протокольное ядро — порт [Flowseal/tg-ws-proxy](https://github.com/Flowseal/tg-ws-proxy)
на Rust (tokio + tokio-tungstenite + rustls), оптимизированный под смартфоны.

## Как это работает

```
Telegram (dd-секрет)
   │ TCP 127.0.0.1:1443, obfs2 init (64 байта)
   ▼
server.rs   — парсит handshake, определяет DC / media / test-DC
   ▼
bridge.rs   — ре-шифровка AES-256-CTR (ключи клиента <-> ключ relay),
              нарезка поток -> MTProto-пакеты (splitter.rs),
              каждый пакет = один бинарный WS-фрейм
   ▼
upstream.rs — wss://kws{dc}.web.telegram.org/apiws (rustls, bundled roots)
```

## Экономия батареи / Doze mode

* **Ноль фоновых таймеров и потоков.** В покое процесс стоит на epoll/kqueue
  и «засыпает» вместе с телефоном — ни одного wake-up'а.
* **Keep-alive только в активной сессии** и с настраиваемым интервалом
  (`--ping-interval-secs`, по умолчанию 60 c).
* **Read-timeout = 3 × ping_interval.** После Doze-заморозки мёртвый сокет
  обнаруживается сразу при пробуждении; сессия закрывается, Telegram-клиент
  мгновенно переподключается — контекст восстанавливается без блокировок.
* **Worker-потоки ограничены** (по умолчанию ≤ 2).
* **Zero-copy-путь:** чтение в переиспользуемый `BytesMut`, дешифровка на месте,
  `split_to`-кадры уходят во WS-стек как `Bytes` без лишних копий.

## Сборка

```bash
cargo build --release
```

Кросс-компиляция под все платформы (Android ARM/ARM64/x86/x86-64, Linux,
Windows, iOS): см. `scripts/build-all.sh` и `.github/workflows/release.yml`.
Релиз-пайплайн по тегу `v*` собирает всё и публикует в GitHub Releases:

```bash
git tag v0.2.0 && git push origin v0.2.0
```

### Артефакты релиза

| Файл | Платформа |
|---|---|
| `tg-ws-mobile_android.apk` | **Android — готовое приложение** (установка без root/Termux) |
| `tg-ws-mobile_lnx_amd64` | Linux, «голый» бинарник |
| `tg-ws-mobile_linux_amd64.deb` | Linux (Debian/Ubuntu), с systemd-юнитом |
| `tg-ws-mobile_linux_amd64.rpm` | Linux (RHEL/Fedora), с systemd-юнитом |
| `tg-ws-mobile_macos_universal.dmg` | macOS (universal: arm64 + x86_64) |
| `tg-ws-mobile_windows_amd64.exe` | Windows 64-bit |
| `tg-ws-mobile_windows_386.exe` | Windows 32-bit |
| `tg-ws-mobile_ios_*.tar.gz` | iOS (ядра; см. раздел «iOS») |
| Source code (zip/tar.gz) | GitHub добавляет автоматически |

## Android: APK (без Termux)

Скачайте `tg-ws-mobile_android.apk` с релиза и установите (разрешив
установку из неизвестных источников). В приложении:

1. Нажмите **«Запустить»** — прокси стартует на `127.0.0.1:1443`,
   ключ появится в постоянном уведомлении и на главном экране.
2. В Telegram: Настройки → Прокси → Добавить прокси → MTProto,
   сервер `127.0.0.1`, порт `1443`, ключ из уведомления.
3. Прокси работает как foreground-сервис и спит вместе с телефоном
   (Doze не будит процесс — wake-ups только при реальной активности).

APK собираются для arm64-v8a / armeabi-v7a / x86_64 (бинарники лежат
в assets, приложение само выбирает нужную архитектуру). Подпись —
debug-ключ CI; для раздачи через сторонние стороны переподпишите
релизным ключом (`apksigner`).

## Запуск на Android (Termux, альтернатива APK)

Бинарники лежат прямо внутри APK (это обычный zip), поэтому отдельно их
выкладывать не нужно — Termux-версия извлекается из того же релизного файла:

```bash
# 1. Скачать APK и достать бинарник своей архитектуры
curl -Lo tg-ws-mobile.apk \
  https://github.com/Kfyls/tg-ws-mobile/releases/latest/download/tg-ws-mobile_android.apk
unzip -p tg-ws-mobile.apk assets/arm64-v8a/tg-ws-mobile > ~/.tg-ws-mobile
chmod +x ~/.tg-ws-mobile

# 2. Запустить (секрет сгенерируется сам и будет напечатан в логе)
~/.tg-ws-mobile --host 127.0.0.1 --port 1443

# 3. В Telegram: Настройки -> Данные и память -> Прокси ->
#    Добавить прокси, вставить ссылку tg://proxy?server=127.0.0.1&port=1443&secret=dd...
```

### Автозапуск и Doze

* Прокси не требует `termux-wake-lock`: он спит вместе с системой и
  восстанавливается при пробуждении. Это штатный режим — **не** включайте
  wake-lock, если цель экономия батареи.
* Если хотите, чтобы Termux вообще не убивался агрессивными OEM-киллерами:
  Настройки -> Батарея -> Исключения -> Termux.
* Автозапуск при включении Termux — через `termux-services` или задачу
  в Termux:Boot (скрипт `~/.termux/boot/tg-ws.sh`):

```bash
mkdir -p ~/.termux/boot
cat > ~/.termux/boot/tg-ws.sh <<'EOF'
#!/data/data/com.termux/files/usr/bin/sh
~/.tg-ws-mobile --host 127.0.0.1 --port 1443 --secret ВАШ_СЕКРЕТ >> ~/.tg-ws.log 2>&1 &
EOF
chmod +x ~/.termux/boot/tg-ws.sh
```

## iOS

Бинарники `aarch64-apple-ios` собираются, но iOS не позволяет запускать
произвольные демоны: для реального использования на iPhone ядро требуется
обёртка Network Extension (или запуск через TrollStore/jailbreak-окружение).
На не-dжейлбрейк iPhone используйте прокси на роутере/другом устройстве и
подключайтесь по Wi-Fi (`--host 0.0.0.0`).

## CF Worker fallback (`--cf-worker`)

На сетях, где и прямые `kws*.web.telegram.org`, и TCP до IP дата-центров
заблокированы, ядро умеет ходить через ваш собственный Cloudflare Worker:
он релеит `WS<->TCP` к IP дата-центра со стороны Cloudflare (у CF блокировок
Telegram нет). Это бесплатно и не требует своего домена.

1. Разверните Worker из [`worker/cf-worker.js`](worker/cf-worker.js):
   Cloudflare dash → Workers & Pages → Create → вставить код → Deploy.
2. Запустите прокси с доменом Worker'а (можно несколько через запятую):
   `tg-ws-mobile --cf-worker my-worker.my-name.workers.dev`
3. На телефоне (если workers.dev режется DPI) добавьте `workers.dev`
   в любые DPI-обход средства, которые у вас есть.

Fallback включается автоматически, когда прямые upstream'ы недоступны.

## Ограничения ядра

* FakeTLS/masking (`ee`-секрет) не реализован — используется `dd`-режим.
* Нет прозрачного режима и авто-списка cfproxy-доменов; CF Worker fallback
  есть (`--cf-worker`, см. выше), ee-маскировка (FakeTLS) не реализована.
* PROXY protocol v1 не поддерживается.