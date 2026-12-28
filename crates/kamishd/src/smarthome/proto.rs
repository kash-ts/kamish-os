use aes::cipher::block_padding::Pkcs7;
use aes::cipher::{BlockDecryptMut, BlockEncrypt, BlockEncryptMut, KeyInit};
use aes::Aes128;
use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes128Gcm, Nonce};
use crc::{Crc, CRC_32_ISO_HDLC};
use ecb::{Decryptor, Encryptor};
use hmac::{Hmac, Mac};
use md5::{Digest as Md5Digest, Md5};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Sha256;
use thiserror::Error;

type Aes128EcbEnc = Encryptor<Aes128>;
type Aes128EcbDec = Decryptor<Aes128>;
type HmacSha256 = Hmac<Sha256>;

const CRC32: Crc<u32> = Crc::<u32>::new(&CRC_32_ISO_HDLC);

pub const PREFIX_55AA: u32 = 0x0000_55aa;
pub const SUFFIX_AA55: u32 = 0x0000_aa55;
pub const PREFIX_6699: u32 = 0x0000_6699;
pub const SUFFIX_9966: u32 = 0x0000_9966;

const UDP_DISCOVERY_SEED: &[u8] = b"yGAdlopoPVldABfn";

#[derive(Debug, Error)]
pub enum ProtoError {
    #[error("Некорректная длина ключа (ожидается 16 байт)")]
    InvalidKeyLength,
    #[error("Неполный или повреждённый фрейм: {0}")]
    InvalidFrame(String),
    #[error("Ошибка проверки подписи/CRC")]
    IntegrityCheckFailed,
    #[error("Ошибка шифрования/дешифрования: {0}")]
    Crypto(String),
    #[error("Ошибка JSON: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TuyaVersion {
    #[serde(rename = "3.3")]
    V33,
    #[serde(rename = "3.4")]
    V34,
    #[serde(rename = "3.5")]
    V35,
}

impl TuyaVersion {
    pub fn from_str_lossy(s: &str) -> Option<Self> {
        match s.trim() {
            "3.3" => Some(Self::V33),
            "3.4" => Some(Self::V34),
            "3.5" => Some(Self::V35),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::V33 => "3.3",
            Self::V34 => "3.4",
            Self::V35 => "3.5",
        }
    }

    pub fn requires_session(&self) -> bool {
        matches!(self, Self::V34 | Self::V35)
    }

    pub fn header_tag(&self) -> &'static [u8; 15] {
        match self {
            Self::V33 => b"3.3\0\0\0\0\0\0\0\0\0\0\0\0",
            Self::V34 => b"3.4\0\0\0\0\0\0\0\0\0\0\0\0",
            Self::V35 => b"3.5\0\0\0\0\0\0\0\0\0\0\0\0",
        }
    }
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    SessKeyNegStart = 0x03,
    SessKeyNegResp = 0x04,
    SessKeyNegFinish = 0x05,
    Control = 0x07,
    Status = 0x08,
    HeartBeat = 0x09,
    DpQuery = 0x0a,
    ControlNew = 0x0d,
    DpQueryNew = 0x10,
    UpdateDps = 0x12,
    LanExtStream = 0x40,
}

#[derive(Debug, Clone)]
pub struct DecodedFrame {
    pub seq: u32,
    pub cmd: u32,
    pub retcode: u32,
    pub payload: Vec<u8>,
}

pub fn udp_discovery_key() -> [u8; 16] {
    let mut hasher = Md5::new();
    hasher.update(UDP_DISCOVERY_SEED);
    hasher.finalize().into()
}

pub fn parse_key_16(key: &str) -> Result<[u8; 16], ProtoError> {
    let bytes = key.as_bytes();
    if bytes.len() != 16 {
        return Err(ProtoError::InvalidKeyLength);
    }
    let mut out = [0u8; 16];
    out.copy_from_slice(bytes);
    Ok(out)
}

pub fn aes_ecb_encrypt(key: &[u8; 16], plaintext: &[u8]) -> Result<Vec<u8>, ProtoError> {
    let msg_len = plaintext.len();
    let padded_len = (msg_len / 16 + 1) * 16;
    let mut buf = vec![0u8; padded_len];
    buf[..msg_len].copy_from_slice(plaintext);
    let enc = Aes128EcbEnc::new(key.into());
    enc.encrypt_padded_mut::<Pkcs7>(&mut buf, msg_len)
        .map_err(|e| ProtoError::Crypto(format!("Ошибка PKCS7 ECB: {e}")))?;
    Ok(buf)
}

pub fn aes_ecb_decrypt(key: &[u8; 16], ciphertext: &[u8]) -> Result<Vec<u8>, ProtoError> {
    if ciphertext.is_empty() || !ciphertext.len().is_multiple_of(16) {
        return Err(ProtoError::Crypto("Некорректная длина блока ECB".into()));
    }
    let mut buf = ciphertext.to_vec();
    let dec = Aes128EcbDec::new(key.into());
    let pt = dec
        .decrypt_padded_mut::<Pkcs7>(&mut buf)
        .map_err(|e| ProtoError::Crypto(format!("Ошибка PKCS7 ECB: {e}")))?;
    Ok(pt.to_vec())
}

pub fn hmac_sha256(key: &[u8; 16], data: &[u8]) -> [u8; 32] {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(key).expect("HMAC accepts any key size");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

/// Derive v3.4 session key: AES-128-ECB(local_key, local_nonce ^ remote_nonce) (no padding).
pub fn derive_session_key_v34(
    local_key: &[u8; 16],
    local_nonce: &[u8; 16],
    remote_nonce: &[u8; 16],
) -> [u8; 16] {
    let mut xored = [0u8; 16];
    for i in 0..16 {
        xored[i] = local_nonce[i] ^ remote_nonce[i];
    }
    let cipher = Aes128::new(local_key.into());
    let mut block = aes::Block::from(xored);
    cipher.encrypt_block(&mut block);
    block.into()
}

/// Derive v3.5 session key: AES-128-GCM(local_key, iv = local_nonce[..12], local_nonce ^ remote_nonce)[..16].
pub fn derive_session_key_v35(
    local_key: &[u8; 16],
    local_nonce: &[u8; 16],
    remote_nonce: &[u8; 16],
) -> Result<[u8; 16], ProtoError> {
    let mut xored = [0u8; 16];
    for i in 0..16 {
        xored[i] = local_nonce[i] ^ remote_nonce[i];
    }
    let cipher = Aes128Gcm::new(local_key.into());
    let nonce = Nonce::from_slice(&local_nonce[..12]);
    let ct_with_tag = cipher
        .encrypt(
            nonce,
            Payload {
                msg: &xored,
                aad: b"",
            },
        )
        .map_err(|e| ProtoError::Crypto(format!("GCM session key error: {e}")))?;
    if ct_with_tag.len() < 16 {
        return Err(ProtoError::Crypto("GCM output too short".into()));
    }
    let mut out = [0u8; 16];
    out.copy_from_slice(&ct_with_tag[..16]);
    Ok(out)
}

/// Verify v3.4/v3.5 `SESS_KEY_NEG_RESP` (0x04) payload and return `remote_nonce`.
pub fn parse_session_resp(
    local_key: &[u8; 16],
    local_nonce: &[u8; 16],
    payload: &[u8],
) -> Result<[u8; 16], ProtoError> {
    if payload.len() < 48 {
        return Err(ProtoError::InvalidFrame(
            "Ответ handshake короче 48 байт".into(),
        ));
    }
    let mut remote_nonce = [0u8; 16];
    remote_nonce.copy_from_slice(&payload[..16]);
    let expected_hmac = hmac_sha256(local_key, local_nonce);
    if payload[16..48] != expected_hmac {
        return Err(ProtoError::IntegrityCheckFailed);
    }
    Ok(remote_nonce)
}

/// Build `SESS_KEY_NEG_FINISH` (0x05) payload: HMAC-SHA256(local_key, remote_nonce).
pub fn build_session_finish_payload(local_key: &[u8; 16], remote_nonce: &[u8; 16]) -> [u8; 32] {
    hmac_sha256(local_key, remote_nonce)
}

/// Encode a `0x000055aa` frame for v3.3 (CRC32) or v3.4 (HMAC-SHA256).
pub fn encode_55aa_frame(
    version: TuyaVersion,
    key: &[u8; 16],
    seq: u32,
    cmd: u32,
    raw_payload: &[u8],
    include_version_header: bool,
) -> Result<Vec<u8>, ProtoError> {
    let encrypted = match version {
        TuyaVersion::V33 => {
            if raw_payload.is_empty() {
                Vec::new()
            } else {
                let ct = aes_ecb_encrypt(key, raw_payload)?;
                if include_version_header {
                    let mut buf = Vec::with_capacity(15 + ct.len());
                    buf.extend_from_slice(version.header_tag());
                    buf.extend_from_slice(&ct);
                    buf
                } else {
                    ct
                }
            }
        }
        TuyaVersion::V34 => {
            if raw_payload.is_empty() {
                Vec::new()
            } else if include_version_header {
                let mut plain = Vec::with_capacity(15 + raw_payload.len());
                plain.extend_from_slice(version.header_tag());
                plain.extend_from_slice(raw_payload);
                aes_ecb_encrypt(key, &plain)?
            } else {
                aes_ecb_encrypt(key, raw_payload)?
            }
        }
        TuyaVersion::V35 => {
            return Err(ProtoError::InvalidFrame(
                "v3.5 использует фрейм 0x00006699".into(),
            ));
        }
    };

    let trailer_len = if version == TuyaVersion::V34 { 32 } else { 4 };
    let frame_len_field = (encrypted.len() + trailer_len + 4) as u32;

    let mut out = Vec::with_capacity(16 + encrypted.len() + trailer_len + 4);
    out.extend_from_slice(&PREFIX_55AA.to_be_bytes());
    out.extend_from_slice(&seq.to_be_bytes());
    out.extend_from_slice(&cmd.to_be_bytes());
    out.extend_from_slice(&frame_len_field.to_be_bytes());
    out.extend_from_slice(&encrypted);

    if version == TuyaVersion::V34 {
        let mac = hmac_sha256(key, &out);
        out.extend_from_slice(&mac);
    } else {
        let crc = CRC32.checksum(&out);
        out.extend_from_slice(&crc.to_be_bytes());
    }
    out.extend_from_slice(&SUFFIX_AA55.to_be_bytes());
    Ok(out)
}

/// Encode a `0x00006699` frame for v3.5 (AES-128-GCM).
pub fn encode_6699_frame(
    key: &[u8; 16],
    seq: u32,
    cmd: u32,
    raw_payload: &[u8],
    iv: &[u8; 12],
    include_version_header: bool,
) -> Result<Vec<u8>, ProtoError> {
    let plain = if include_version_header && !raw_payload.is_empty() {
        let mut p = Vec::with_capacity(15 + raw_payload.len());
        p.extend_from_slice(TuyaVersion::V35.header_tag());
        p.extend_from_slice(raw_payload);
        p
    } else {
        raw_payload.to_vec()
    };

    // Header: 4B prefix + 2B reserved(0) + 4B seq + 4B cmd + 4B length = 18 bytes
    // Length field = 12B IV + ciphertext + 16B tag
    let expected_ct_len = plain.len() + 16;
    let length_field = (12 + expected_ct_len) as u32;

    let mut header = [0u8; 18];
    header[0..4].copy_from_slice(&PREFIX_6699.to_be_bytes());
    header[4..6].copy_from_slice(&0u16.to_be_bytes());
    header[6..10].copy_from_slice(&seq.to_be_bytes());
    header[10..14].copy_from_slice(&cmd.to_be_bytes());
    header[14..18].copy_from_slice(&length_field.to_be_bytes());

    let aad = &header[4..18];
    let cipher = Aes128Gcm::new(key.into());
    let ct_and_tag = cipher
        .encrypt(Nonce::from_slice(iv), Payload { msg: &plain, aad })
        .map_err(|e| ProtoError::Crypto(format!("GCM encrypt error: {e}")))?;

    let mut out = Vec::with_capacity(18 + 12 + ct_and_tag.len() + 4);
    out.extend_from_slice(&header);
    out.extend_from_slice(iv);
    out.extend_from_slice(&ct_and_tag);
    out.extend_from_slice(&SUFFIX_9966.to_be_bytes());
    Ok(out)
}

/// Strip optional 15-byte `"3.x\0\0..."` version tag from payload.
fn strip_version_tag(data: &[u8]) -> &[u8] {
    if data.len() >= 15
        && (data.starts_with(b"3.3\0") || data.starts_with(b"3.4\0") || data.starts_with(b"3.5\0"))
    {
        &data[15..]
    } else {
        data
    }
}

/// Decode a single `0x000055aa` frame (v3.3 or v3.4).
pub fn decode_55aa_frame(
    version: TuyaVersion,
    key: &[u8; 16],
    frame: &[u8],
) -> Result<DecodedFrame, ProtoError> {
    if frame.len() < 24 {
        return Err(ProtoError::InvalidFrame(
            "Фрейм 55aa слишком короткий".into(),
        ));
    }
    let prefix = u32::from_be_bytes(frame[0..4].try_into().unwrap());
    if prefix != PREFIX_55AA {
        return Err(ProtoError::InvalidFrame("Неверный префикс 55aa".into()));
    }
    let seq = u32::from_be_bytes(frame[4..8].try_into().unwrap());
    let cmd = u32::from_be_bytes(frame[8..12].try_into().unwrap());
    let length = u32::from_be_bytes(frame[12..16].try_into().unwrap()) as usize;
    let total_len = 16 + length;
    if frame.len() < total_len || length < 8 {
        return Err(ProtoError::InvalidFrame("Несовпадение длины 55aa".into()));
    }
    let suffix = u32::from_be_bytes(frame[total_len - 4..total_len].try_into().unwrap());
    if suffix != SUFFIX_AA55 {
        return Err(ProtoError::InvalidFrame("Неверный суффикс aa55".into()));
    }

    let trailer_len = if version == TuyaVersion::V34 { 32 } else { 4 };
    if length < 4 + trailer_len + 4 {
        return Err(ProtoError::InvalidFrame("Недостаточная длина 55aa".into()));
    }
    let payload_end = total_len - 4 - trailer_len;
    if version == TuyaVersion::V34 {
        let expected = hmac_sha256(key, &frame[..payload_end]);
        if frame[payload_end..payload_end + 32] != expected {
            return Err(ProtoError::IntegrityCheckFailed);
        }
    } else {
        let expected = CRC32.checksum(&frame[..payload_end]);
        let got = u32::from_be_bytes(frame[payload_end..payload_end + 4].try_into().unwrap());
        if got != expected {
            return Err(ProtoError::IntegrityCheckFailed);
        }
    }

    let retcode = u32::from_be_bytes(frame[16..20].try_into().unwrap());
    let body = &frame[20..payload_end];
    if body.is_empty() {
        return Ok(DecodedFrame {
            seq,
            cmd,
            retcode,
            payload: Vec::new(),
        });
    }

    let decrypted = match version {
        TuyaVersion::V33 => {
            let ct = strip_version_tag(body);
            aes_ecb_decrypt(key, ct)?
        }
        TuyaVersion::V34 => {
            let pt = aes_ecb_decrypt(key, body)?;
            strip_version_tag(&pt).to_vec()
        }
        TuyaVersion::V35 => unreachable!(),
    };

    Ok(DecodedFrame {
        seq,
        cmd,
        retcode,
        payload: decrypted,
    })
}

/// Decode a single `0x00006699` frame (v3.5 AES-128-GCM).
pub fn decode_6699_frame(key: &[u8; 16], frame: &[u8]) -> Result<DecodedFrame, ProtoError> {
    if frame.len() < 18 + 12 + 16 + 4 {
        return Err(ProtoError::InvalidFrame(
            "Фрейм 6699 слишком короткий".into(),
        ));
    }
    let prefix = u32::from_be_bytes(frame[0..4].try_into().unwrap());
    if prefix != PREFIX_6699 {
        return Err(ProtoError::InvalidFrame("Неверный префикс 6699".into()));
    }
    let seq = u32::from_be_bytes(frame[6..10].try_into().unwrap());
    let cmd = u32::from_be_bytes(frame[10..14].try_into().unwrap());
    let length = u32::from_be_bytes(frame[14..18].try_into().unwrap()) as usize;
    let total_len = 18 + length + 4;
    if frame.len() < total_len || length < 28 {
        return Err(ProtoError::InvalidFrame("Несовпадение длины 6699".into()));
    }
    let suffix = u32::from_be_bytes(frame[total_len - 4..total_len].try_into().unwrap());
    if suffix != SUFFIX_9966 {
        return Err(ProtoError::InvalidFrame("Неверный суффикс 9966".into()));
    }

    let aad = &frame[4..18];
    let iv = &frame[18..30];
    let ct_and_tag = &frame[30..18 + length];

    let cipher = Aes128Gcm::new(key.into());
    let pt = cipher
        .decrypt(
            Nonce::from_slice(iv),
            Payload {
                msg: ct_and_tag,
                aad,
            },
        )
        .map_err(|_| ProtoError::IntegrityCheckFailed)?;

    if pt.len() < 4 {
        return Ok(DecodedFrame {
            seq,
            cmd,
            retcode: 0,
            payload: pt,
        });
    }
    let retcode = u32::from_be_bytes(pt[0..4].try_into().unwrap());
    let clean = strip_version_tag(&pt[4..]).to_vec();
    Ok(DecodedFrame {
        seq,
        cmd,
        retcode,
        payload: clean,
    })
}

/// Decrypt a UDP broadcast packet on port 6666 or 6667.
pub fn decode_udp_discovery(data: &[u8]) -> Result<Value, ProtoError> {
    if data.len() < 4 {
        return Err(ProtoError::InvalidFrame("Пустой UDP-пакет".into()));
    }
    let prefix = u32::from_be_bytes(data[0..4].try_into().unwrap());
    let key = udp_discovery_key();

    let json_bytes = match prefix {
        PREFIX_55AA => {
            if data.len() < 28 {
                return Err(ProtoError::InvalidFrame("Короткий UDP 55aa".into()));
            }
            let length = u32::from_be_bytes(data[12..16].try_into().unwrap()) as usize;
            let total_len = 16 + length;
            if data.len() < total_len || length < 12 {
                return Err(ProtoError::InvalidFrame("Длина UDP 55aa".into()));
            }
            let body = &data[20..total_len - 8];
            if body.starts_with(b"{") {
                body.to_vec()
            } else {
                aes_ecb_decrypt(&key, body)?
            }
        }
        PREFIX_6699 => {
            let decoded = decode_6699_frame(&key, data)?;
            decoded.payload
        }
        _ => data.to_vec(),
    };

    Ok(serde_json::from_slice(&json_bytes)?)
}

/// Determine total expected byte length of a buffered TCP frame if complete.
pub fn expected_tcp_frame_len(buf: &[u8]) -> Option<usize> {
    if buf.len() < 4 {
        return None;
    }
    let prefix = u32::from_be_bytes(buf[0..4].try_into().ok()?);
    match prefix {
        PREFIX_55AA => {
            if buf.len() < 16 {
                return None;
            }
            let length = u32::from_be_bytes(buf[12..16].try_into().ok()?) as usize;
            Some(16 + length)
        }
        PREFIX_6699 => {
            if buf.len() < 18 {
                return None;
            }
            let length = u32::from_be_bytes(buf[14..18].try_into().ok()?) as usize;
            Some(18 + length + 4)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn v33_roundtrip_control_payload() {
        let key = parse_key_16("0123456789abcdef").unwrap();
        let payload = br#"{"gwId":"gw1","dps":{"1":true}}"#;
        let frame = encode_55aa_frame(
            TuyaVersion::V33,
            &key,
            42,
            Command::Control as u32,
            payload,
            true,
        )
        .unwrap();

        assert_eq!(expected_tcp_frame_len(&frame), Some(frame.len()));
        // Simulate device response frame (inserts 4-byte retcode after 16B header)
        let mut resp = Vec::with_capacity(frame.len() + 4);
        resp.extend_from_slice(&frame[..16]);
        resp.extend_from_slice(&0u32.to_be_bytes());
        resp.extend_from_slice(&frame[16..frame.len() - 8]);
        let crc = CRC32.checksum(&resp);
        resp.extend_from_slice(&crc.to_be_bytes());
        resp.extend_from_slice(&SUFFIX_AA55.to_be_bytes());
        // Fix length field (+4 for retcode)
        let new_len = (u32::from_be_bytes(resp[12..16].try_into().unwrap()) + 4).to_be_bytes();
        resp[12..16].copy_from_slice(&new_len);
        // Recompute CRC after length update
        let crc_pos = resp.len() - 8;
        let crc = CRC32.checksum(&resp[..crc_pos]);
        resp[crc_pos..crc_pos + 4].copy_from_slice(&crc.to_be_bytes());

        let decoded = decode_55aa_frame(TuyaVersion::V33, &key, &resp).unwrap();
        assert_eq!(decoded.seq, 42);
        assert_eq!(decoded.cmd, Command::Control as u32);
        assert_eq!(decoded.payload, payload);
    }

    #[test]
    fn v34_session_key_and_frame_roundtrip() {
        let local_key = parse_key_16("fedcba9876543210").unwrap();
        let local_nonce = [1u8; 16];
        let remote_nonce = [2u8; 16];

        let mut resp_payload = Vec::with_capacity(48);
        resp_payload.extend_from_slice(&remote_nonce);
        resp_payload.extend_from_slice(&hmac_sha256(&local_key, &local_nonce));

        let parsed_remote = parse_session_resp(&local_key, &local_nonce, &resp_payload).unwrap();
        assert_eq!(parsed_remote, remote_nonce);

        let sess_key = derive_session_key_v34(&local_key, &local_nonce, &remote_nonce);
        let payload = serde_json::to_vec(&json!({
            "protocol": 5,
            "t": 1700000000,
            "data": { "cid": "a4c1380011223344", "dps": { "1": true } }
        }))
        .unwrap();

        let frame = encode_55aa_frame(
            TuyaVersion::V34,
            &sess_key,
            7,
            Command::ControlNew as u32,
            &payload,
            true,
        )
        .unwrap();

        // Build response with 4-byte retcode and recomputed HMAC
        let mut resp = Vec::with_capacity(frame.len() + 4);
        resp.extend_from_slice(&frame[..16]);
        resp.extend_from_slice(&0u32.to_be_bytes());
        resp.extend_from_slice(&frame[16..frame.len() - 36]);
        let new_len = (u32::from_be_bytes(resp[12..16].try_into().unwrap()) + 4).to_be_bytes();
        resp[12..16].copy_from_slice(&new_len);
        let mac = hmac_sha256(&sess_key, &resp);
        resp.extend_from_slice(&mac);
        resp.extend_from_slice(&SUFFIX_AA55.to_be_bytes());

        let decoded = decode_55aa_frame(TuyaVersion::V34, &sess_key, &resp).unwrap();
        assert_eq!(decoded.seq, 7);
        assert_eq!(decoded.cmd, Command::ControlNew as u32);
        let v: Value = serde_json::from_slice(&decoded.payload).unwrap();
        assert_eq!(v["data"]["cid"], "a4c1380011223344");
        assert_eq!(v["data"]["dps"]["1"], true);
    }

    #[test]
    fn v35_session_key_and_gcm_frame_roundtrip() {
        let local_key = parse_key_16("0011223344556677").unwrap();
        let local_nonce = [0x11u8; 16];
        let remote_nonce = [0x22u8; 16];
        let sess_key = derive_session_key_v35(&local_key, &local_nonce, &remote_nonce).unwrap();

        let iv = [0x33u8; 12];
        let payload = br#"{"protocol":5,"t":1700000000,"data":{"dps":{"20":true}}}"#;
        let frame = encode_6699_frame(
            &sess_key,
            99,
            Command::ControlNew as u32,
            payload,
            &iv,
            true,
        )
        .unwrap();
        assert_eq!(expected_tcp_frame_len(&frame), Some(frame.len()));

        let decoded = decode_6699_frame(&sess_key, &frame).unwrap();
        assert_eq!(decoded.seq, 99);
        assert_eq!(decoded.cmd, Command::ControlNew as u32);
        // Note: encode_6699_frame doesn't prepend 4B retcode; decode_6699_frame strips first 4B retcode
        // on device responses. Verify retcode-prefixed device response:
        let mut resp_plain = Vec::with_capacity(4 + 15 + payload.len());
        resp_plain.extend_from_slice(&0u32.to_be_bytes());
        resp_plain.extend_from_slice(TuyaVersion::V35.header_tag());
        resp_plain.extend_from_slice(payload);
        let resp_frame = encode_6699_frame(
            &sess_key,
            99,
            Command::Status as u32,
            &resp_plain,
            &iv,
            false,
        )
        .unwrap();
        let decoded_resp = decode_6699_frame(&sess_key, &resp_frame).unwrap();
        assert_eq!(decoded_resp.retcode, 0);
        assert_eq!(decoded_resp.payload, payload);
        let _ = decoded;
    }
}
