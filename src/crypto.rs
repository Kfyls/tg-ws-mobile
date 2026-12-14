//! MTProto obfuscation handshake + AES-256-CTR re-encryption contexts.
//!
//! Прямой порт протокольной логики из Flowseal/tg-ws-proxy
//! (`proxy/tg_ws_proxy.py::_try_handshake`, `_generate_relay_init`,
//! `_build_crypto_ctx`, `proxy/utils.py`).
//!
//! Клиент шлёт 64-байтовый init-блок:
//!   [8..40]  prekey (32)   [40..56] IV (16)
//! dec_key = SHA256(prekey || secret); весь init расшифровывается AES-256-CTR(dec_key, dec_iv).
//! В расшифрованном блоке: [56..60] proto tag, [60..62] dc_idx (i16 LE, отрицательный = media).

use aes::Aes256;
use ctr::cipher::{KeyIvInit, StreamCipher};
use generic_array::GenericArray;
use rand::{RngCore, rngs::OsRng};
use sha2::{Digest, Sha256};

pub const HANDSHAKE_LEN: usize = 64;
pub const SKIP_LEN: usize = 8;
pub const PREKEY_LEN: usize = 32;
pub const IV_LEN: usize = 16;
pub const PROTO_TAG_POS: usize = 56;
pub const DC_IDX_POS: usize = 60;

pub const PROTO_TAG_ABRIDGED: [u8; 4] = [0xEF, 0xEF, 0xEF, 0xEF];
pub const PROTO_TAG_INTERMEDIATE: [u8; 4] = [0xEE, 0xEE, 0xEE, 0xEE];
pub const PROTO_TAG_SECURE: [u8; 4] = [0xDD, 0xDD, 0xDD, 0xDD];

pub const PROTO_ABRIDGED_INT: u32 = 0xEFEFEFEF;
pub const PROTO_INTERMEDIATE_INT: u32 = 0xEEEEEEEE;
pub const PROTO_PADDED_INTERMEDIATE_INT: u32 = 0xDDDDDDDD;

// Ограничения на первый байт relay_init (чтобы DPI не спутал его с HTTP/TLS):
const RESERVED_FIRST_BYTE: u8 = 0xEF;
const RESERVED_STARTS: [&[u8]; 7] = [
    b"HEAD",
    b"POST",
    b"GET ",
    b"\xee\xee\xee\xee",
    b"\xdd\xdd\xdd\xdd",
    b"\x16\x03\x01\x02",
    b"OPTI",
];

pub type AesCtr = ctr::Ctr128BE<Aes256>;

fn aes256_ctr(key: &[u8], iv: &[u8]) -> AesCtr {
    // Длины гарантированы вызывающей стороной (32 и 16 байт).
    let k = GenericArray::clone_from_slice(key);
    let v = GenericArray::clone_from_slice(iv);
    AesCtr::new(&k, &v)
}

fn sha256_concat(a: &[u8], b: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(a);
    h.update(b);
    h.finalize().into()
}

/// Разобранный handshake клиента.
pub struct ClientHandshake {
    pub dc: u16,
    pub is_media: bool,
    pub proto_int: u32,
    /// prekey(32) || iv(16) из init-блока клиента — основа ключей шифрования сессии.
    pub dec_prekey_iv: [u8; 48],
}

pub fn parse_handshake(init: &[u8], secret: &[u8; 16]) -> Option<ClientHandshake> {
    if init.len() < HANDSHAKE_LEN {
        return None;
    }
    let dec_prekey: [u8; 32] = init[SKIP_LEN..SKIP_LEN + PREKEY_LEN]
        .try_into()
        .ok()?;
    // IV — это байты 40..56 (a PREKEY_LEN после prekey), а не до конца init!
    let dec_iv: [u8; 16] = init[SKIP_LEN + PREKEY_LEN..SKIP_LEN + PREKEY_LEN + IV_LEN]
        .try_into()
        .ok()?;

    let dec_key = sha256_concat(&dec_prekey, secret);
    let mut buf = init[..HANDSHAKE_LEN].to_vec();
    aes256_ctr(&dec_key, &dec_iv).apply_keystream(&mut buf);

    let tag: [u8; 4] = buf[PROTO_TAG_POS..PROTO_TAG_POS + 4].try_into().ok()?;
    let proto_int = match tag {
        PROTO_TAG_ABRIDGED => PROTO_ABRIDGED_INT,
        PROTO_TAG_INTERMEDIATE => PROTO_INTERMEDIATE_INT,
        PROTO_TAG_SECURE => PROTO_PADDED_INTERMEDIATE_INT,
        _ => return None,
    };

    let dc_idx = i16::from_le_bytes(buf[DC_IDX_POS..DC_IDX_POS + 2].try_into().ok()?);
    let is_media = dc_idx < 0;
    let dc = dc_idx.unsigned_abs();

    Some(ClientHandshake {
        dc,
        is_media,
        proto_int,
        dec_prekey_iv: init[SKIP_LEN..SKIP_LEN + PREKEY_LEN + IV_LEN]
            .try_into()
            .ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Кросс-тест против стандартной реализации (Python cryptography, AES-256-CTR):
    /// клиентский obfs2 init с открытыми prekey/iv и зашифрованным хвостом.
    #[test]
    fn parses_standard_client_init() {
        let secret: [u8; 16] = [
            0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77,
            0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff,
        ];
        let init = hex::decode(
            "0000000000000000000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f000102030405060708090a0b0c0d0e0f7e8b5a02487d838c",
        )
        .unwrap();
        let hs = parse_handshake(&init, &secret)
            .expect("standard obfs2 init must parse");
        assert_eq!(hs.dc, 2);
        assert!(!hs.is_media);
    }
}

/// Генерация 64-байтового relay_init для upstream (kws-сервера Telegram).
/// Порт `_generate_relay_init`: последние 8 байт замещаются зашифрованным
/// хвостом proto_tag + dc_idx, чтобы сервер корректно его расшифровал.
pub fn generate_relay_init(proto_tag: [u8; 4], dc_idx: i16) -> [u8; 64] {
    loop {
        let mut rnd = [0u8; 64];
        OsRng.fill_bytes(&mut rnd);

        if rnd[0] == RESERVED_FIRST_BYTE {
            continue;
        }
        if RESERVED_STARTS.iter().any(|s| &rnd[..4] == *s) {
            continue;
        }
        if rnd[4..8] == [0u8; 4] {
            continue;
        }

        let enc_key: [u8; 32] = rnd[SKIP_LEN..SKIP_LEN + PREKEY_LEN].try_into().unwrap();
        let enc_iv: [u8; 16] = rnd[SKIP_LEN + PREKEY_LEN..SKIP_LEN + PREKEY_LEN + IV_LEN]
            .try_into()
            .unwrap();

        // keystream_probe = encrypted_full (keystream с нуля по всем 64 байтам)
        let mut enc = aes256_ctr(&enc_key, &enc_iv);
        let probe = {
            let mut p = rnd;
            enc.apply_keystream(&mut p);
            p
        };

        let mut tail_plain = [0u8; 8];
        tail_plain[..4].copy_from_slice(&proto_tag);
        tail_plain[4..6].copy_from_slice(&dc_idx.to_le_bytes());
        OsRng.fill_bytes(&mut tail_plain[6..]);

        let mut result = rnd;
        for i in 0..8 {
            let ks = probe[PROTO_TAG_POS + i] ^ rnd[PROTO_TAG_POS + i];
            result[PROTO_TAG_POS + i] = tail_plain[i] ^ ks;
        }
        return result;
    }
}

/// Четыре AES-CTR шифра сессии (ре-шифровка клиент <-> Telegram DC).
pub struct CryptoCtx {
    /// Расшифровка данных от клиента.
    pub cl_dec: AesCtr,
    /// Шифрование данных клиенту.
    pub cl_enc: AesCtr,
    /// Шифрование данных для Telegram.
    pub tg_enc: AesCtr,
    /// Расшифровка данных от Telegram.
    pub tg_dec: AesCtr,
}

/// Порт `_build_crypto_ctx`.
pub fn build_crypto_ctx(
    client_dec_prekey_iv: &[u8; 48],
    secret: &[u8; 16],
    relay_init: &[u8; 64],
) -> CryptoCtx {
    // Сторона клиента: key = SHA256(prekey || secret).
    let cl_dec_key = sha256_concat(&client_dec_prekey_iv[..PREKEY_LEN], secret);
    let mut cl_dec = aes256_ctr(&cl_dec_key, &client_dec_prekey_iv[PREKEY_LEN..]);

    // Обратно клиенту: prekey_iv развёрнут.
    let mut rev = [0u8; 48];
    for i in 0..48 {
        rev[i] = client_dec_prekey_iv[47 - i];
    }
    let cl_enc_key = sha256_concat(&rev[..PREKEY_LEN], secret);
    let mut cl_enc = aes256_ctr(&cl_enc_key, &rev[PREKEY_LEN..]);

    // Сторона Telegram: «сырой» obfs2 из relay_init (без хэша секрета).
    let tg_enc_key: [u8; 32] = relay_init[SKIP_LEN..SKIP_LEN + PREKEY_LEN].try_into().unwrap();
    let tg_enc_iv: [u8; 16] = relay_init[SKIP_LEN + PREKEY_LEN..SKIP_LEN + PREKEY_LEN + IV_LEN]
        .try_into()
        .unwrap();
    let mut tg_enc = aes256_ctr(&tg_enc_key, &tg_enc_iv);

    let mut rev2 = [0u8; 48];
    for i in 0..48 {
        rev2[i] = relay_init[SKIP_LEN + 47 - i];
    }
    let tg_dec_key: [u8; 32] = rev2[..PREKEY_LEN].try_into().unwrap();
    let tg_dec_iv: [u8; 16] = rev2[PREKEY_LEN..].try_into().unwrap();
    let mut tg_dec = aes256_ctr(&tg_dec_key, &tg_dec_iv);

    // Клиент и Telegram учитывают 64-байтовый init в потоке —
    // fast-forward только тех шифров, которые читают их приём (как в оригинале:
    // cl_dec и tg_enc).
    let mut z = [0u8; 64];
    cl_dec.apply_keystream(&mut z);
    tg_enc.apply_keystream(&mut z);

    CryptoCtx {
        cl_dec,
        cl_enc,
        tg_enc,
        tg_dec,
    }
}