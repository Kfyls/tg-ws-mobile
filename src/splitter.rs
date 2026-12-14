//! Нарезка MTProto-потока на отдельные транспортные пакеты, чтобы каждый
//! уходил в WebSocket отдельным бинарным фреймом (порт `MsgSplitter` из
//! Flowseal/tg-ws-proxy `proxy/bridge.py`).
//!
//! Длины пакетов парсятся по открытому тексту (после дешифровки клиента),
//! кадры при этом отправляются уже зашифрованными для Telegram.

/// Что делать с буфером, в котором лежит открытая часть потока.
pub enum Frame {
    /// Нужны ещё байты.
    NeedMore,
    /// Поток «сломался» (payload_len <= 0): остаток уходит одним кадром,
    /// фрейминг больше не применяется.
    Malformed,
    /// Готовый кадр длиной `len` байт от начала буфера.
    Ready(usize),
}

pub struct MsgSplitter {
    proto: u32,
    disabled: bool,
}

impl MsgSplitter {
    pub fn new(proto: u32) -> Self {
        Self {
            proto,
            disabled: false,
        }
    }

    pub fn is_disabled(&self) -> bool {
        self.disabled
    }

    pub fn disable(&mut self) {
        self.disabled = true;
    }

    /// Проверяет, начинается ли с `buf` полный пакет. Состояние не меняет.
    pub fn frame_len(&self, buf: &[u8]) -> Frame {
        if self.disabled {
            return if buf.is_empty() {
                Frame::NeedMore
            } else {
                Frame::Ready(buf.len())
            };
        }
        match self.proto {
            crate::crypto::PROTO_ABRIDGED_INT => self.abridged(buf),
            crate::crypto::PROTO_INTERMEDIATE_INT
            | crate::crypto::PROTO_PADDED_INTERMEDIATE_INT => self.intermediate(buf),
            _ => Frame::Malformed,
        }
    }

    /// Abridged TCP-транспорт:
    ///   1-й байт 0x7F/0xFF -> 3-байтовая LE-длина * 4, заголовок 4 байта;
    ///   иначе (b & 0x7F) * 4, заголовок 1 байт.
    fn abridged(&self, buf: &[u8]) -> Frame {
        if buf.is_empty() {
            return Frame::NeedMore;
        }
        let first = buf[0];
        let (header_len, payload_len) = if first == 0x7F || first == 0xFF {
            if buf.len() < 4 {
                return Frame::NeedMore;
            }
            let payload = (buf[1] as usize)
                | ((buf[2] as usize) << 8)
                | ((buf[3] as usize) << 16);
            (4, payload * 4)
        } else {
            (1, (first & 0x7F) as usize * 4)
        };
        if payload_len == 0 {
            return Frame::Malformed;
        }
        let total = header_len + payload_len;
        if total > buf.len() {
            Frame::NeedMore
        } else {
            Frame::Ready(total)
        }
    }

    /// Intermediate/padded-Intermediate: 4-байтовый LE-заголовок,
    /// payload_len = len & 0x7FFFFFFF, пакет = 4 + payload_len.
    fn intermediate(&self, buf: &[u8]) -> Frame {
        if buf.len() < 4 {
            return Frame::NeedMore;
        }
        let payload_len =
            u32::from_le_bytes(buf[..4].try_into().unwrap()) & 0x7FFF_FFFF;
        if payload_len == 0 {
            return Frame::Malformed;
        }
        let total = 4 + payload_len as usize;
        if total > buf.len() {
            Frame::NeedMore
        } else {
            Frame::Ready(total)
        }
    }
}