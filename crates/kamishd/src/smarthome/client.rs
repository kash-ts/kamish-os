use crate::events::EventBus;
use crate::smarthome::discovery::mask_id;
use crate::smarthome::proto::{
    build_session_finish_payload, decode_55aa_frame, decode_6699_frame, derive_session_key_v34,
    derive_session_key_v35, encode_55aa_frame, encode_6699_frame, expected_tcp_frame_len,
    parse_session_resp, Command, DecodedFrame, ProtoError, TuyaVersion,
};
use rand::RngCore;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, RwLock};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

#[derive(Debug, Clone)]
pub struct GatewayConfig {
    pub gw_id: String,
    pub ip: String,
    pub version: TuyaVersion,
    pub local_key: [u8; 16],
    pub is_gateway: bool,
}

#[derive(Debug)]
pub enum GatewayCommand {
    SetDps { cid: Option<String>, dps: Value },
    QueryDps { cid: Option<String> },
}

#[derive(Clone)]
pub struct GatewayHandle {
    pub tx: mpsc::Sender<GatewayCommand>,
    pub cancel: CancellationToken,
    pub connected: Arc<RwLock<bool>>,
}

pub type DpsCache = Arc<RwLock<HashMap<String, Value>>>;

pub fn cache_key(gw_id: &str, cid: Option<&str>) -> String {
    match cid {
        Some(c) if !c.is_empty() => format!("{gw_id}:{c}"),
        _ => gw_id.to_string(),
    }
}

pub fn spawn_gateway_worker(
    cfg: GatewayConfig,
    dps_cache: DpsCache,
    events: EventBus,
    subdev_tx: mpsc::Sender<(String, String)>,
    parent_cancel: CancellationToken,
) -> GatewayHandle {
    let cancel = parent_cancel.child_token();
    let (tx, mut rx) = mpsc::channel::<GatewayCommand>(32);
    let connected = Arc::new(RwLock::new(false));
    let conn_flag = connected.clone();
    let tok = cancel.clone();

    tokio::spawn(async move {
        let mut backoff_secs = 2u64;
        let masked = mask_id(&cfg.gw_id);

        loop {
            if tok.is_cancelled() {
                break;
            }

            match run_single_session(
                &cfg, &mut rx, &dps_cache, &events, &subdev_tx, &conn_flag, &tok,
            )
            .await
            {
                Ok(()) => break,
                Err(e) => {
                    *conn_flag.write().await = false;
                    events.emit(
                        "smarthome_gateway_status",
                        json!({ "gw_id": cfg.gw_id, "connected": false }),
                    );
                    warn!("Tuya gateway {masked} disconnected: {e}; retry in {backoff_secs}s");
                }
            }

            tokio::select! {
                _ = tok.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
            }
            backoff_secs = (backoff_secs * 2).min(30);
        }

        *conn_flag.write().await = false;
        debug!("Tuya gateway worker {masked} exited");
    });

    GatewayHandle {
        tx,
        cancel,
        connected,
    }
}

async fn run_single_session(
    cfg: &GatewayConfig,
    rx: &mut mpsc::Receiver<GatewayCommand>,
    dps_cache: &DpsCache,
    events: &EventBus,
    subdev_tx: &mpsc::Sender<(String, String)>,
    conn_flag: &Arc<RwLock<bool>>,
    tok: &CancellationToken,
) -> Result<(), String> {
    let addr = format!("{}:6668", cfg.ip);
    let mut stream = tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(&addr))
        .await
        .map_err(|_| format!("Таймаут подключения к {addr}"))?
        .map_err(|e| format!("Ошибка TCP {addr}: {e}"))?;

    let mut seq = 1u32;
    let mut read_buf = Vec::with_capacity(4096);

    let active_key = if cfg.version.requires_session() {
        perform_handshake(cfg, &mut stream, &mut seq, &mut read_buf).await?
    } else {
        cfg.local_key
    };

    *conn_flag.write().await = true;
    info!(
        "Tuya gateway {} connected ({}, v{})",
        mask_id(&cfg.gw_id),
        addr,
        cfg.version.as_str()
    );
    events.emit(
        "smarthome_gateway_status",
        json!({ "gw_id": cfg.gw_id, "connected": true, "version": cfg.version.as_str() }),
    );

    // Initial DP query
    let init_pkt = build_query_packet(cfg, &active_key, next_seq(&mut seq), None)
        .map_err(|e| e.to_string())?;
    stream
        .write_all(&init_pkt)
        .await
        .map_err(|e| format!("Ошибка отправки DP_QUERY: {e}"))?;

    if cfg.is_gateway {
        let sub_pkt = build_subdev_query_packet(cfg.version, &active_key, next_seq(&mut seq))
            .map_err(|e| e.to_string())?;
        let _ = stream.write_all(&sub_pkt).await;
    }

    let mut heartbeat = tokio::time::interval(Duration::from_secs(10));
    heartbeat.tick().await; // skip immediate tick
    let mut subdev_poll = tokio::time::interval(Duration::from_secs(30));
    subdev_poll.tick().await;
    let mut tmp = [0u8; 2048];

    loop {
        tokio::select! {
            _ = tok.cancelled() => return Ok(()),

            _ = heartbeat.tick() => {
                let hb = encode_packet(cfg.version, &active_key, next_seq(&mut seq), Command::HeartBeat as u32, &[], false)
                    .map_err(|e| e.to_string())?;
                stream.write_all(&hb).await.map_err(|e| format!("Heartbeat write err: {e}"))?;
            }

            _ = subdev_poll.tick(), if cfg.is_gateway => {
                let sub_pkt = build_subdev_query_packet(cfg.version, &active_key, next_seq(&mut seq))
                    .map_err(|e| e.to_string())?;
                stream.write_all(&sub_pkt).await.map_err(|e| format!("Subdev poll write err: {e}"))?;
            }

            cmd = rx.recv() => {
                let Some(cmd) = cmd else { return Ok(()); };
                let pkt = match cmd {
                    GatewayCommand::SetDps { cid, dps } => {
                        build_control_packet(cfg, &active_key, next_seq(&mut seq), cid.as_deref(), dps)
                    }
                    GatewayCommand::QueryDps { cid } => {
                        build_query_packet(cfg, &active_key, next_seq(&mut seq), cid.as_deref())
                    }
                }.map_err(|e| e.to_string())?;
                stream.write_all(&pkt).await.map_err(|e| format!("Command write err: {e}"))?;
            }

            read_res = stream.read(&mut tmp) => {
                let n = read_res.map_err(|e| format!("TCP read err: {e}"))?;
                if n == 0 {
                    return Err("Шлюз закрыл соединение".into());
                }
                read_buf.extend_from_slice(&tmp[..n]);
                while let Some(frame) = try_pop_frame(cfg.version, &active_key, &mut read_buf)? {
                    handle_incoming_frame(cfg, frame, dps_cache, events, subdev_tx).await;
                }
            }
        }
    }
}

async fn perform_handshake(
    cfg: &GatewayConfig,
    stream: &mut TcpStream,
    seq: &mut u32,
    read_buf: &mut Vec<u8>,
) -> Result<[u8; 16], String> {
    let mut local_nonce = [0u8; 16];
    rand::rng().fill_bytes(&mut local_nonce);

    let start_pkt = encode_packet(
        cfg.version,
        &cfg.local_key,
        next_seq(seq),
        Command::SessKeyNegStart as u32,
        &local_nonce,
        false,
    )
    .map_err(|e| format!("Handshake encode err: {e}"))?;

    stream
        .write_all(&start_pkt)
        .await
        .map_err(|e| format!("Handshake write err: {e}"))?;

    let mut tmp = [0u8; 1024];
    let resp_frame = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(frame) = try_pop_frame(cfg.version, &cfg.local_key, read_buf)? {
                if frame.cmd == Command::SessKeyNegResp as u32 {
                    return Ok::<_, String>(frame);
                }
            }
            let n = stream
                .read(&mut tmp)
                .await
                .map_err(|e| format!("Handshake read err: {e}"))?;
            if n == 0 {
                return Err("Соединение закрыто во время handshake".into());
            }
            read_buf.extend_from_slice(&tmp[..n]);
        }
    })
    .await
    .map_err(|_| "Таймаут handshake".to_string())??;

    let remote_nonce = parse_session_resp(&cfg.local_key, &local_nonce, &resp_frame.payload)
        .map_err(|e| format!("Ошибка проверки handshake: {e}"))?;

    let finish_payload = build_session_finish_payload(&cfg.local_key, &remote_nonce);
    let finish_pkt = encode_packet(
        cfg.version,
        &cfg.local_key,
        next_seq(seq),
        Command::SessKeyNegFinish as u32,
        &finish_payload,
        false,
    )
    .map_err(|e| format!("Handshake finish encode err: {e}"))?;

    stream
        .write_all(&finish_pkt)
        .await
        .map_err(|e| format!("Handshake finish write err: {e}"))?;

    match cfg.version {
        TuyaVersion::V34 => Ok(derive_session_key_v34(
            &cfg.local_key,
            &local_nonce,
            &remote_nonce,
        )),
        TuyaVersion::V35 => derive_session_key_v35(&cfg.local_key, &local_nonce, &remote_nonce)
            .map_err(|e| e.to_string()),
        TuyaVersion::V33 => Ok(cfg.local_key),
    }
}

fn try_pop_frame(
    version: TuyaVersion,
    key: &[u8; 16],
    buf: &mut Vec<u8>,
) -> Result<Option<DecodedFrame>, String> {
    let Some(frame_len) = expected_tcp_frame_len(buf) else {
        return Ok(None);
    };
    if buf.len() < frame_len {
        return Ok(None);
    }
    let raw: Vec<u8> = buf.drain(..frame_len).collect();
    let decoded = match version {
        TuyaVersion::V33 | TuyaVersion::V34 => decode_55aa_frame(version, key, &raw),
        TuyaVersion::V35 => decode_6699_frame(key, &raw),
    }
    .map_err(|e| format!("Ошибка декодирования фрейма: {e}"))?;
    Ok(Some(decoded))
}

async fn handle_incoming_frame(
    cfg: &GatewayConfig,
    frame: DecodedFrame,
    dps_cache: &DpsCache,
    events: &EventBus,
    subdev_tx: &mpsc::Sender<(String, String)>,
) {
    if frame.cmd == Command::HeartBeat as u32 || frame.payload.is_empty() {
        return;
    }
    let Ok(val) = serde_json::from_slice::<Value>(&frame.payload) else {
        return;
    };

    if frame.cmd == Command::LanExtStream as u32 {
        if let Some(online) = val.pointer("/data/online").and_then(|v| v.as_array()) {
            for cid_val in online {
                if let Some(cid) = cid_val.as_str() {
                    let _ = subdev_tx.try_send((cfg.gw_id.clone(), cid.to_string()));
                }
            }
        }
        return;
    }

    let cid = val
        .get("cid")
        .or_else(|| val.get("data").and_then(|d| d.get("cid")))
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    if let Some(ref c) = cid {
        if !c.is_empty() {
            let _ = subdev_tx.try_send((cfg.gw_id.clone(), c.clone()));
        }
    }
    let dps = val
        .get("dps")
        .or_else(|| val.get("data").and_then(|d| d.get("dps")))
        .cloned();

    if let Some(dps_val) = dps {
        let key = cache_key(&cfg.gw_id, cid.as_deref());
        {
            let mut cache = dps_cache.write().await;
            let entry = cache.entry(key).or_insert_with(|| json!({}));
            if let (Some(dst), Some(src)) = (entry.as_object_mut(), dps_val.as_object()) {
                for (k, v) in src {
                    dst.insert(k.clone(), v.clone());
                }
            } else {
                *entry = dps_val.clone();
            }
        }
        events.emit(
            "smarthome_dps",
            json!({
                "gw_id": cfg.gw_id,
                "cid": cid,
                "dps": dps_val,
            }),
        );
    }
}

fn build_control_packet(
    cfg: &GatewayConfig,
    key: &[u8; 16],
    seq: u32,
    cid: Option<&str>,
    dps: Value,
) -> Result<Vec<u8>, ProtoError> {
    let t = chrono::Utc::now().timestamp();
    match cfg.version {
        TuyaVersion::V33 => {
            let mut body = json!({
                "gwId": cfg.gw_id,
                "devId": cfg.gw_id,
                "uid": cfg.gw_id,
                "t": t.to_string(),
                "dps": dps,
            });
            if let Some(c) = cid.filter(|s| !s.is_empty()) {
                body["cid"] = json!(c);
            }
            let bytes = serde_json::to_vec(&body)?;
            encode_packet(cfg.version, key, seq, Command::Control as u32, &bytes, true)
        }
        TuyaVersion::V34 | TuyaVersion::V35 => {
            let mut data = json!({ "dps": dps });
            if let Some(c) = cid.filter(|s| !s.is_empty()) {
                data["cid"] = json!(c);
            }
            let body = json!({
                "protocol": 5,
                "t": t,
                "data": data,
            });
            let bytes = serde_json::to_vec(&body)?;
            encode_packet(
                cfg.version,
                key,
                seq,
                Command::ControlNew as u32,
                &bytes,
                true,
            )
        }
    }
}

fn build_query_packet(
    cfg: &GatewayConfig,
    key: &[u8; 16],
    seq: u32,
    cid: Option<&str>,
) -> Result<Vec<u8>, ProtoError> {
    let t = chrono::Utc::now().timestamp();
    match cfg.version {
        TuyaVersion::V33 => {
            let mut body = json!({
                "gwId": cfg.gw_id,
                "devId": cfg.gw_id,
                "uid": cfg.gw_id,
                "t": t.to_string(),
            });
            if let Some(c) = cid.filter(|s| !s.is_empty()) {
                body["cid"] = json!(c);
            }
            let bytes = serde_json::to_vec(&body)?;
            encode_packet(
                cfg.version,
                key,
                seq,
                Command::DpQuery as u32,
                &bytes,
                false,
            )
        }
        TuyaVersion::V34 | TuyaVersion::V35 => {
            let mut body = json!({ "t": t });
            if let Some(c) = cid.filter(|s| !s.is_empty()) {
                body["cid"] = json!(c);
            }
            let bytes = serde_json::to_vec(&body)?;
            encode_packet(
                cfg.version,
                key,
                seq,
                Command::DpQueryNew as u32,
                &bytes,
                false,
            )
        }
    }
}

fn build_subdev_query_packet(
    version: TuyaVersion,
    key: &[u8; 16],
    seq: u32,
) -> Result<Vec<u8>, ProtoError> {
    let body = json!({
        "reqType": "subdev_online_stat_query",
        "data": { "cids": [] }
    });
    let bytes = serde_json::to_vec(&body)?;
    encode_packet(
        version,
        key,
        seq,
        Command::LanExtStream as u32,
        &bytes,
        false,
    )
}

fn encode_packet(
    version: TuyaVersion,
    key: &[u8; 16],
    seq: u32,
    cmd: u32,
    payload: &[u8],
    include_version_header: bool,
) -> Result<Vec<u8>, ProtoError> {
    match version {
        TuyaVersion::V33 | TuyaVersion::V34 => {
            encode_55aa_frame(version, key, seq, cmd, payload, include_version_header)
        }
        TuyaVersion::V35 => {
            let mut iv = [0u8; 12];
            rand::rng().fill_bytes(&mut iv);
            encode_6699_frame(key, seq, cmd, payload, &iv, include_version_header)
        }
    }
}

fn next_seq(seq: &mut u32) -> u32 {
    let cur = *seq;
    *seq = seq.wrapping_add(1).max(1);
    cur
}
