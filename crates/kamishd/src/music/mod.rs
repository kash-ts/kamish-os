use crate::audio::AudioManager;
use crate::error::{AppError, AppResult};
use crate::events::EventBus;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
#[cfg(unix)]
use tokio::io::AsyncWriteExt;
#[cfg(unix)]
use tokio::net::UnixStream;
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, RwLock};
use tracing::{debug, info, warn};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub duration_secs: u64,
    pub source: String,
    pub uri: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct RadioStation {
    pub id: String,
    pub name: String,
    pub url: String,
    pub genre: String,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct HistoryEntry {
    pub id: i64,
    pub title: String,
    pub artist: String,
    pub source: String,
    pub uri: String,
    pub played_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackStatus {
    Stopped,
    Playing,
    Paused,
}

#[derive(Debug, Clone, Serialize)]
pub struct LavalinkStatus {
    pub connected: bool,
    pub url: String,
    pub version: Option<String>,
    pub sources: Vec<String>,
    pub plugins: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlayerStatus {
    pub status: PlaybackStatus,
    pub current_track: Option<Track>,
    pub volume: u8,
    pub lavalink: LavalinkStatus,
}

pub struct MusicManager {
    db: SqlitePool,
    audio: Arc<AudioManager>,
    events: EventBus,
    http: reqwest::Client,
    lavalink_url: String,
    lavalink_password: String,
    mpv_sock: PathBuf,
    mpv_child: Mutex<Option<Child>>,
    status: RwLock<PlaybackStatus>,
    current_track: RwLock<Option<Track>>,
    queue: RwLock<Vec<Track>>,
}

impl MusicManager {
    pub fn new(
        db: SqlitePool,
        audio: Arc<AudioManager>,
        events: EventBus,
        lavalink_url: String,
        lavalink_password: String,
    ) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(6))
            .build()
            .unwrap_or_default();

        let mpv_sock = std::env::temp_dir().join(format!("kamish_mpv_{}.sock", std::process::id()));

        Self {
            db,
            audio,
            events,
            http,
            lavalink_url: lavalink_url.trim_end_matches('/').to_string(),
            lavalink_password,
            mpv_sock,
            mpv_child: Mutex::new(None),
            status: RwLock::new(PlaybackStatus::Stopped),
            current_track: RwLock::new(None),
            queue: RwLock::new(Vec::new()),
        }
    }

    pub async fn seed_default_radio(&self) {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM radio_stations")
            .fetch_one(&self.db)
            .await
            .unwrap_or(0);
        if count > 0 {
            return;
        }
        let defaults = [
            (
                "chillhop",
                "Chillhop Radio",
                "http://stream.zeno.fm/fyn8eh3h5f8uv",
                "Lo-Fi / Chill",
            ),
            (
                "europa",
                "Европа Плюс",
                "http://ep128.hostingradio.ru:8030/ep128",
                "Pop",
            ),
            (
                "record",
                "Радио Рекорд",
                "https://radiorecord.hostingradio.ru/rr_main96.aacp",
                "Dance",
            ),
            (
                "nashe",
                "Наше Радио",
                "https://nashe1.hostingradio.ru/nashe-128.mp3",
                "Rock",
            ),
            (
                "jazz",
                "Jazz24",
                "https://live.wostreaming.net/direct/ppm-jazz24aac-ibc1",
                "Jazz",
            ),
        ];
        for (id, name, url, genre) in defaults {
            let _ = sqlx::query(
                "INSERT OR IGNORE INTO radio_stations (id, name, url, genre) VALUES (?, ?, ?, ?)",
            )
            .bind(id)
            .bind(name)
            .bind(url)
            .bind(genre)
            .execute(&self.db)
            .await;
        }
    }

    pub async fn lavalink_status(&self) -> LavalinkStatus {
        let url = format!("{}/v4/info", self.lavalink_url);
        let resp = self
            .http
            .get(&url)
            .header("Authorization", &self.lavalink_password)
            .send()
            .await;

        match resp {
            Ok(r) if r.status().is_success() => {
                let info = r.json::<Value>().await.unwrap_or(Value::Null);
                let version = info
                    .pointer("/version/semver")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string);
                let sources = info
                    .get("sourceManagers")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(ToString::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let plugins = info
                    .get("plugins")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| {
                                x.get("name")
                                    .and_then(|n| n.as_str())
                                    .map(ToString::to_string)
                            })
                            .collect()
                    })
                    .unwrap_or_default();

                LavalinkStatus {
                    connected: true,
                    url: self.lavalink_url.clone(),
                    version,
                    sources,
                    plugins,
                }
            }
            _ => LavalinkStatus {
                connected: false,
                url: self.lavalink_url.clone(),
                version: None,
                sources: vec![],
                plugins: vec![],
            },
        }
    }

    /// Search tracks via Lavalink v4 `/v4/loadtracks`.
    /// `source`: `ytsearch`, `ytmsearch`, `ymsearch`, `scsearch`.
    pub async fn search(&self, query: &str, source: &str) -> AppResult<Vec<Track>> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(vec![]);
        }
        let identifier = if q.starts_with("http://") || q.starts_with("https://") {
            q.to_string()
        } else {
            let prefix = match source {
                "ytm" | "ytmsearch" => "ytmsearch",
                "ym" | "ymsearch" | "yandex" => "ymsearch",
                "sc" | "scsearch" | "soundcloud" => "scsearch",
                _ => "ytsearch",
            };
            format!("{prefix}:{q}")
        };

        let resp = self
            .http
            .get(format!("{}/v4/loadtracks", self.lavalink_url))
            .header("Authorization", &self.lavalink_password)
            .query(&[("identifier", identifier.as_str())])
            .send()
            .await
            .map_err(|e| AppError::Unavailable(format!("Lavalink недоступен: {e}")))?;

        if !resp.status().is_success() {
            return Err(AppError::Unavailable(format!(
                "Lavalink вернул HTTP {}",
                resp.status()
            )));
        }

        let val: Value = resp
            .json()
            .await
            .map_err(|e| AppError::Internal(format!("Ошибка ответа Lavalink: {e}")))?;

        let load_type = val.get("loadType").and_then(|v| v.as_str()).unwrap_or("");
        let mut tracks = Vec::new();

        match load_type {
            "search" => {
                if let Some(arr) = val.get("data").and_then(|d| d.as_array()) {
                    for item in arr.iter().take(15) {
                        if let Some(t) = parse_lavalink_track(item) {
                            tracks.push(t);
                        }
                    }
                }
            }
            "track" => {
                if let Some(t) = val.get("data").and_then(parse_lavalink_track) {
                    tracks.push(t);
                }
            }
            "playlist" => {
                if let Some(arr) = val.pointer("/data/tracks").and_then(|d| d.as_array()) {
                    for item in arr.iter().take(20) {
                        if let Some(t) = parse_lavalink_track(item) {
                            tracks.push(t);
                        }
                    }
                }
            }
            _ => {}
        }

        if tracks.is_empty() && matches!(source, "yt" | "ytsearch" | "ytm" | "ytmsearch") {
            if let Ok(yt_tracks) = self.ytdlp_search(q).await {
                tracks = yt_tracks;
            }
        }

        Ok(tracks)
    }

    async fn ytdlp_search(&self, query: &str) -> AppResult<Vec<Track>> {
        let mut cmd = Command::new("yt-dlp");
        cmd.args([
            "--flat-playlist",
            "--dump-json",
            "--no-warnings",
            "--quiet",
            &format!("ytsearch5:{query}"),
        ]);
        let out = tokio::time::timeout(Duration::from_secs(12), cmd.output())
            .await
            .map_err(|_| AppError::Unavailable("yt-dlp timeout".into()))?
            .map_err(|e| AppError::Unavailable(format!("yt-dlp error: {e}")))?;
        if !out.status.success() {
            return Ok(vec![]);
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let mut tracks = Vec::new();
        for line in text.lines() {
            if let Ok(v) = serde_json::from_str::<Value>(line) {
                let title = v
                    .get("title")
                    .and_then(|x| x.as_str())
                    .unwrap_or("Track")
                    .to_string();
                let artist = v
                    .get("uploader")
                    .or_else(|| v.get("channel"))
                    .and_then(|x| x.as_str())
                    .unwrap_or("YouTube")
                    .to_string();
                let duration_secs =
                    v.get("duration").and_then(|x| x.as_f64()).unwrap_or(0.0) as u64;
                let uri = v
                    .get("webpage_url")
                    .or_else(|| v.get("url"))
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                if !uri.is_empty() {
                    tracks.push(Track {
                        title,
                        artist,
                        duration_secs,
                        source: "youtube".into(),
                        uri,
                    });
                }
            }
        }
        Ok(tracks)
    }

    pub async fn list_radio(&self) -> AppResult<Vec<RadioStation>> {
        Ok(sqlx::query_as::<_, RadioStation>(
            "SELECT id, name, url, genre FROM radio_stations ORDER BY name ASC",
        )
        .fetch_all(&self.db)
        .await?)
    }

    pub async fn list_history(&self) -> AppResult<Vec<HistoryEntry>> {
        Ok(sqlx::query_as::<_, HistoryEntry>(
            "SELECT id, title, artist, source, uri, played_at FROM music_history ORDER BY id DESC LIMIT 30",
        )
        .fetch_all(&self.db)
        .await?)
    }

    pub async fn play(&self, track: Track) -> AppResult<PlayerStatus> {
        if !cfg!(test) {
            self.ensure_mpv_running().await?;
            self.send_mpv(json!({ "command": ["loadfile", &track.uri, "replace"] }))
                .await?;
            self.send_mpv(json!({ "command": ["set_property", "pause", false] }))
                .await?;
            let vol = self.audio.get_volume();
            let _ = self
                .send_mpv(json!({ "command": ["set_property", "volume", vol] }))
                .await;
        }

        *self.current_track.write().await = Some(track.clone());
        *self.status.write().await = PlaybackStatus::Playing;

        let _ = sqlx::query(
            "INSERT INTO music_history (title, artist, source, uri) VALUES (?, ?, ?, ?)",
        )
        .bind(&track.title)
        .bind(&track.artist)
        .bind(&track.source)
        .bind(&track.uri)
        .execute(&self.db)
        .await;

        info!(
            "Playing: {} - {} ({})",
            track.artist, track.title, track.source
        );
        self.events.emit(
            "playback_changed",
            json!({ "status": "playing", "track": track }),
        );
        Ok(self.get_status().await)
    }

    pub async fn play_query(&self, query: &str, source: &str) -> AppResult<PlayerStatus> {
        let q = query.trim();
        if q.is_empty() {
            if self.current_track.read().await.is_some() {
                return self.resume().await;
            }
            let stations = self.list_radio().await?;
            if let Some(first) = stations.first() {
                return self
                    .play(Track {
                        title: first.name.clone(),
                        artist: first.genre.clone(),
                        duration_secs: 0,
                        source: "radio".into(),
                        uri: first.url.clone(),
                    })
                    .await;
            }
            return Err(AppError::BadRequest("Укажите запрос или URL".into()));
        }

        // Check radio stations first by name
        let stations = self.list_radio().await?;
        let q_low = q.to_lowercase();
        if let Some(st) = stations
            .iter()
            .find(|s| s.name.to_lowercase().contains(&q_low) || s.id.to_lowercase() == q_low)
        {
            return self
                .play(Track {
                    title: st.name.clone(),
                    artist: st.genre.clone(),
                    duration_secs: 0,
                    source: "radio".into(),
                    uri: st.url.clone(),
                })
                .await;
        }

        if q.starts_with("http://") || q.starts_with("https://") {
            return self
                .play(Track {
                    title: "Поток".into(),
                    artist: "URL".into(),
                    duration_secs: 0,
                    source: "stream".into(),
                    uri: q.to_string(),
                })
                .await;
        }

        let results = self.search(q, source).await?;
        let first = results
            .into_iter()
            .next()
            .ok_or_else(|| AppError::NotFound(format!("По запросу «{q}» ничего не найдено")))?;
        self.play(first).await
    }

    pub async fn pause(&self) -> AppResult<PlayerStatus> {
        if !cfg!(test) {
            let _ = self
                .send_mpv(json!({ "command": ["set_property", "pause", true] }))
                .await;
        }
        *self.status.write().await = PlaybackStatus::Paused;
        self.events
            .emit("playback_changed", json!({ "status": "paused" }));
        Ok(self.get_status().await)
    }

    pub async fn resume(&self) -> AppResult<PlayerStatus> {
        if !cfg!(test) {
            let _ = self
                .send_mpv(json!({ "command": ["set_property", "pause", false] }))
                .await;
        }
        *self.status.write().await = PlaybackStatus::Playing;
        self.events
            .emit("playback_changed", json!({ "status": "playing" }));
        Ok(self.get_status().await)
    }

    pub async fn stop(&self) -> AppResult<PlayerStatus> {
        if !cfg!(test) {
            let _ = self.send_mpv(json!({ "command": ["stop"] })).await;
        }
        *self.status.write().await = PlaybackStatus::Stopped;
        *self.current_track.write().await = None;
        self.events
            .emit("playback_changed", json!({ "status": "stopped" }));
        Ok(self.get_status().await)
    }

    pub async fn next(&self) -> AppResult<PlayerStatus> {
        let next_track = {
            let mut q = self.queue.write().await;
            if q.is_empty() {
                None
            } else {
                Some(q.remove(0))
            }
        };
        if let Some(t) = next_track {
            self.play(t).await
        } else {
            self.stop().await
        }
    }

    pub async fn enqueue(&self, track: Track) {
        self.queue.write().await.push(track);
    }

    pub async fn get_status(&self) -> PlayerStatus {
        PlayerStatus {
            status: *self.status.read().await,
            current_track: self.current_track.read().await.clone(),
            volume: self.audio.get_volume(),
            lavalink: self.lavalink_status().await,
        }
    }

    async fn ensure_mpv_running(&self) -> AppResult<()> {
        let mut guard = self.mpv_child.lock().await;
        if let Some(ref mut ch) = *guard {
            if matches!(ch.try_wait(), Ok(None)) && self.mpv_sock.exists() {
                return Ok(());
            }
            *guard = None;
        }

        if let Some(parent) = self.mpv_sock.parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }
        let _ = tokio::fs::remove_file(&self.mpv_sock).await;
        let alsa_dev = self.audio.get_route().await.alsa_device();
        let mut cmd = Command::new("mpv");
        cmd.env("LD_LIBRARY_PATH", "/usr/lib/aarch64-linux-gnu")
            .arg("--idle=yes")
            .arg("--no-video")
            .arg(format!("--input-ipc-server={}", self.mpv_sock.display()))
            .arg(format!("--ao=alsa"))
            .arg(format!("--audio-device=alsa/{alsa_dev}"))
            .arg("--ytdl=yes");
        if alsa_dev == "kamish_bt" {
            cmd.arg("--audio-buffer=1.0")
                .arg("--audio-samplerate=48000")
                .arg("--audio-channels=stereo")
                .arg("--audio-format=s16");
        }
        cmd.stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);

        let mut child = cmd
            .spawn()
            .map_err(|e| AppError::Unavailable(format!("Не удалось запустить mpv: {e}")))?;

        for _ in 0..40 {
            if self.mpv_sock.exists() {
                debug!("MPV ready at {}", self.mpv_sock.display());
                *guard = Some(child);
                return Ok(());
            }
            if let Ok(Some(st)) = child.try_wait() {
                return Err(AppError::Unavailable(format!(
                    "mpv завершился при запуске ({st})"
                )));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        *guard = Some(child);
        warn!("MPV spawned but IPC socket not yet visible");
        Ok(())
    }

    #[cfg(unix)]
    async fn send_mpv(&self, cmd: Value) -> AppResult<()> {
        let mut stream = UnixStream::connect(&self.mpv_sock)
            .await
            .map_err(|e| AppError::Unavailable(format!("MPV IPC недоступен: {e}")))?;
        let mut bytes = serde_json::to_vec(&cmd).unwrap_or_default();
        bytes.push(b'\n');
        stream
            .write_all(&bytes)
            .await
            .map_err(|e| AppError::Internal(format!("Ошибка записи в MPV IPC: {e}")))?;
        Ok(())
    }

    #[cfg(not(unix))]
    async fn send_mpv(&self, _cmd: Value) -> AppResult<()> {
        Err(AppError::Unavailable(
            "MPV Unix IPC недоступен на Windows (используется эмуляция)".into(),
        ))
    }
}

fn parse_lavalink_track(v: &Value) -> Option<Track> {
    let info = v.get("info")?;
    let title = info.get("title")?.as_str()?.to_string();
    let artist = info
        .get("author")
        .and_then(|a| a.as_str())
        .unwrap_or("Unknown")
        .to_string();
    let duration_ms = info.get("length").and_then(|l| l.as_u64()).unwrap_or(0);
    let uri = info.get("uri").and_then(|u| u.as_str())?.to_string();
    let source = info
        .get("sourceName")
        .and_then(|s| s.as_str())
        .unwrap_or("lavalink")
        .to_string();
    Some(Track {
        title,
        artist,
        duration_secs: duration_ms / 1000,
        source,
        uri,
    })
}
