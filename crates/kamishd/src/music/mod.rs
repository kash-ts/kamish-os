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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackStatus {
    Stopped,
    Playing,
    Paused,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct MusicProvidersStatus {
    pub vk_music: bool,
    pub yandex_music: bool,
    pub soundcloud: bool,
    pub youtube_music: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LavalinkStatus {
    pub connected: bool,
    pub url: String,
    pub version: Option<String>,
    pub sources: Vec<String>,
    pub plugins: Vec<String>,
    #[serde(default)]
    pub providers_ready: MusicProvidersStatus,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlayerStatus {
    pub status: PlaybackStatus,
    pub current_track: Option<Track>,
    pub volume: u8,
    pub lavalink: LavalinkStatus,
}

const DEFAULT_LAVALINK_ENV_FILE: &str = "/etc/kamish/lavalink.env";

#[derive(Debug, Clone, Serialize)]
pub struct MusicProvidersConfigStatus {
    pub yandex_configured: bool,
    pub vk_configured: bool,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct UpdateMusicTokensRequest {
    /// `Some("")` clears and disables the provider; `None` leaves unchanged.
    #[serde(default)]
    pub yandex_token: Option<String>,
    /// `Some("")` clears and disables the provider; `None` leaves unchanged.
    #[serde(default)]
    pub vk_token: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateMusicTokensResponse {
    pub yandex_configured: bool,
    pub vk_configured: bool,
    pub restarted: bool,
    pub message: String,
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
        // Remove legacy non-Russian default stations
        let _ =
            sqlx::query("DELETE FROM radio_stations WHERE id = 'chillhop' OR url LIKE '%jazz24%'")
                .execute(&self.db)
                .await;

        let defaults = [
            (
                "europa",
                "Европа Плюс",
                "https://europaplus.hostingradio.ru:8014/europaplus320.mp3",
                "Поп",
            ),
            (
                "avtoradio",
                "Авторадио",
                "https://hls-01-gpm.hostingradio.ru/avtoradio4912/128/playlist.m3u8",
                "Поп / Ретро",
            ),
            (
                "rusradio",
                "Русское Радио",
                "https://rusradio.hostingradio.ru/rusradio128.mp3",
                "Русский поп",
            ),
            (
                "dorognoe",
                "Дорожное радио",
                "https://dorognoe.hostingradio.ru/dorognoe",
                "Шансон / Поп",
            ),
            (
                "retro",
                "Ретро FM",
                "https://europaplus.hostingradio.ru:8014/retro320.mp3",
                "Ретро",
            ),
            (
                "dacha",
                "Радио Дача",
                "https://listen2.vdfm.ru:8000/dacha",
                "Поп / Хиты",
            ),
            (
                "novoe",
                "Новое Радио",
                "https://stream.newradio.ru/novoe96.aacp",
                "Поп",
            ),
            (
                "record",
                "Радио Рекорд",
                "https://radiorecord.hostingradio.ru/rr_main96.aacp",
                "Dance / Электроника",
            ),
            (
                "dfm",
                "DFM",
                "https://dfm.hostingradio.ru/dfm128.mp3",
                "Dance / EDM",
            ),
            (
                "hitfm",
                "Хит FM",
                "https://hitfm.hostingradio.ru/hitfm128.mp3",
                "Поп / Top 40",
            ),
            (
                "nashe",
                "Наше Радио",
                "https://nashe1.hostingradio.ru/nashe-128.mp3",
                "Русский рок",
            ),
            (
                "maximum",
                "Maximum",
                "https://maximum.hostingradio.ru/maximum128.mp3",
                "Рок / Альтернатива",
            ),
            (
                "rockfm",
                "Rock FM",
                "https://nashe2.hostingradio.ru/rock-128.mp3",
                "Рок",
            ),
            (
                "ultra",
                "Ultra",
                "https://nashe1.hostingradio.ru/ultra-128.mp3",
                "Альтернативный рок",
            ),
            (
                "montecarlo",
                "Монте-Карло",
                "https://montecarlo.hostingradio.ru/montecarlo128.mp3",
                "Lounge / Поп",
            ),
            (
                "chocolate",
                "Шоколад",
                "https://choco.hostingradio.ru:10010/fm",
                "Поп / Chill",
            ),
            (
                "jazz",
                "Радио JAZZ",
                "https://nashe1.hostingradio.ru/jazz-128.mp3",
                "Джаз",
            ),
            (
                "radio7",
                "Радио 7",
                "https://radio7.hostingradio.ru:8040/radio7256.mp3",
                "Поп / Relax",
            ),
            (
                "chanson",
                "Радио Шансон",
                "https://chanson.hostingradio.ru:8041/chanson128.mp3",
                "Шансон",
            ),
            (
                "mayak",
                "Маяк",
                "https://icecast-vgtrk.cdnvideo.ru/mayakfm_mp3_192kbps",
                "Разговорное / Поп",
            ),
            (
                "vestifm",
                "Вести ФМ",
                "https://icecast-vgtrk.cdnvideo.ru/vestifm_mp3_192kbps",
                "Новости",
            ),
            (
                "rossii",
                "Радио России",
                "https://icecast-vgtrk.cdnvideo.ru/rrzonam_mp3_192kbps",
                "Новости / Общее",
            ),
            (
                "kultura",
                "Радио Культура",
                "https://icecast-vgtrk.cdnvideo.ru/kulturafm_mp3_192kbps",
                "Культура",
            ),
            (
                "orfey",
                "Радио Орфей",
                "https://orfeyfm.hostingradio.ru:8034/orfeyfm128.mp3",
                "Классика",
            ),
            (
                "bfm",
                "Бизнес ФМ",
                "https://bfm.hostingradio.ru:8004/fm",
                "Бизнес / Новости",
            ),
            (
                "kommersant",
                "Коммерсантъ FM",
                "https://kommersant77.hostingradio.ru:8016/kommersant128.mp3",
                "Бизнес / Новости",
            ),
            (
                "kp",
                "Радио КП",
                "https://kpradio.hostingradio.ru:8000/128",
                "Новости / Разговорное",
            ),
            (
                "silver",
                "Серебряный дождь",
                "https://silverrain.hostingradio.ru/silver128.mp3",
                "Разговорное / Музыка",
            ),
            (
                "moscowfm",
                "Москва FM",
                "https://icecast-vgtrk.cdnvideo.ru/moscowfm128",
                "Городское / Новости",
            ),
            (
                "sputnik",
                "Радио Sputnik",
                "https://icecast-rian.cdnvideo.ru/voicesym",
                "Новости / Разговорное",
            ),
            (
                "vera",
                "Радио Вера",
                "https://radiovera.hostingradio.ru:8007/radiovera_128",
                "Культура / Разговорное",
            ),
        ];
        for (id, name, url, genre) in defaults {
            let _ = sqlx::query(
                "INSERT INTO radio_stations (id, name, url, genre) VALUES (?, ?, ?, ?)
                 ON CONFLICT(id) DO UPDATE SET name = excluded.name, url = excluded.url, genre = excluded.genre",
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
                let sources: Vec<String> = info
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

                let providers_ready = compute_providers_ready(&sources);

                LavalinkStatus {
                    connected: true,
                    url: self.lavalink_url.clone(),
                    version,
                    sources,
                    plugins,
                    providers_ready,
                }
            }
            _ => LavalinkStatus {
                connected: false,
                url: self.lavalink_url.clone(),
                version: None,
                sources: vec![],
                plugins: vec![],
                providers_ready: MusicProvidersStatus::default(),
            },
        }
    }

    /// Search tracks via Lavalink v4 `/v4/loadtracks`.
    /// `source`: `ytsearch`, `ytmsearch`, `ymsearch`, `vksearch`, `scsearch` (plus aliases).
    pub async fn search(&self, query: &str, source: &str) -> AppResult<Vec<Track>> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(vec![]);
        }
        let identifier = if q.starts_with("http://") || q.starts_with("https://") {
            q.to_string()
        } else {
            let prefix = normalize_search_prefix(source);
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

        let mut tracks = parse_lavalink_loadtracks(&val)?;

        if tracks.is_empty() && is_youtube_like_source(source) {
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

    pub async fn play(&self, track: Track) -> AppResult<PlayerStatus> {
        let mut play_uri = track.uri.clone();
        if is_yandex_track(&track) {
            play_uri = self.resolve_yandex_stream_url(&track.uri).await?;
            info!(
                "Resolved Yandex Music stream for {} - {} (direct MP3)",
                track.artist, track.title
            );
        } else if is_vk_track(&track) {
            play_uri = self.resolve_vk_stream_url(&track.uri).await?;
            info!(
                "Resolved VK Music stream for {} - {}",
                track.artist, track.title
            );
        }

        if !cfg!(test) {
            self.ensure_mpv_running().await?;
            self.send_mpv(json!({ "command": ["loadfile", &play_uri, "replace"] }))
                .await?;
            self.send_mpv(json!({ "command": ["set_property", "pause", false] }))
                .await?;
            // Keep MPV at unity gain so volume is controlled solely via ES8389 DACL/DACR
            let _ = self
                .send_mpv(json!({ "command": ["set_property", "volume", 100] }))
                .await;
        }

        *self.current_track.write().await = Some(track.clone());
        *self.status.write().await = PlaybackStatus::Playing;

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

    async fn read_lavalink_env_value(&self, key: &str) -> Option<String> {
        if let Ok(content) = tokio::fs::read_to_string(lavalink_env_path()).await {
            for line in content.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                if let Some((k, v)) = trimmed.split_once('=') {
                    if k.trim() == key {
                        let val = v.trim().to_string();
                        if !val.is_empty() {
                            return Some(val);
                        }
                    }
                }
            }
        }
        std::env::var(key)
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    }

    async fn resolve_yandex_stream_url(&self, uri: &str) -> AppResult<String> {
        let track_id = extract_yandex_track_id(uri).ok_or_else(|| {
            AppError::BadRequest(format!("Не удалось извлечь ID трека Яндекс Музыки: {uri}"))
        })?;
        let token = self
            .read_lavalink_env_value("YANDEX_MUSIC_TOKEN")
            .await
            .ok_or_else(|| {
                AppError::Unavailable("Не задан токен Яндекс Музыки (YANDEX_MUSIC_TOKEN).".into())
            })?;

        let info_url = format!("https://api.music.yandex.net/tracks/{track_id}/download-info");
        let resp = self
            .http
            .get(&info_url)
            .header("Authorization", format!("OAuth {token}"))
            .header("User-Agent", "Yandex-Music-API")
            .send()
            .await
            .map_err(|e| AppError::Unavailable(format!("API Яндекс Музыки недоступно: {e}")))?;

        if !resp.status().is_success() {
            return Err(AppError::Unavailable(format!(
                "Яндекс Музыка вернула HTTP {} при получении потока",
                resp.status()
            )));
        }

        let payload: Value = resp
            .json()
            .await
            .map_err(|e| AppError::Internal(format!("Ошибка ответа Яндекс Музыки: {e}")))?;

        let best_url = payload
            .get("result")
            .and_then(|r| r.as_array())
            .and_then(|arr| {
                arr.iter()
                    .filter(|item| {
                        item.get("codec")
                            .and_then(|c| c.as_str())
                            .map(|c| c.eq_ignore_ascii_case("mp3"))
                            .unwrap_or(false)
                    })
                    .max_by_key(|item| {
                        item.get("bitrateInKbps")
                            .and_then(|b| b.as_u64())
                            .unwrap_or(0)
                    })
                    .and_then(|item| item.get("downloadInfoUrl").and_then(|u| u.as_str()))
            })
            .ok_or_else(|| {
                AppError::Unavailable(
                    "Не найден MP3-поток Яндекс Музыки (проверьте подписку Плюс).".into(),
                )
            })?
            .to_string();

        let xml_resp = self
            .http
            .get(&best_url)
            .send()
            .await
            .map_err(|e| AppError::Unavailable(format!("Ошибка загрузки XML потока: {e}")))?;
        if !xml_resp.status().is_success() {
            return Err(AppError::Unavailable(format!(
                "Ошибка XML потока Яндекс Музыки: HTTP {}",
                xml_resp.status()
            )));
        }
        let xml = xml_resp
            .text()
            .await
            .map_err(|e| AppError::Internal(format!("Ошибка чтения XML потока: {e}")))?;

        build_yandex_mp3_url_from_xml(&xml).ok_or_else(|| {
            AppError::Unavailable("Не удалось разобрать XML потока Яндекс Музыки.".into())
        })
    }

    async fn resolve_vk_stream_url(&self, uri: &str) -> AppResult<String> {
        let audio_id = extract_vk_audio_id(uri).ok_or_else(|| {
            AppError::BadRequest(format!("Не удалось извлечь ID аудио VK: {uri}"))
        })?;
        let token = self
            .read_lavalink_env_value("VK_MUSIC_USER_TOKEN")
            .await
            .ok_or_else(|| {
                AppError::Unavailable("Не задан токен VK Музыки (VK_MUSIC_USER_TOKEN).".into())
            })?;

        let resp = self
            .http
            .post("https://api.vk.com/method/audio.getById")
            .header("User-Agent", "KateMobileAndroid/56 lite-460 (Android 4.4.2; SDK 19; x86; unknown Android SDK built for x86; en)")
            .form(&[
                ("audios", audio_id.as_str()),
                ("access_token", token.as_str()),
                ("v", "5.131"),
            ])
            .send()
            .await
            .map_err(|e| AppError::Unavailable(format!("API VK недоступно: {e}")))?;

        let payload: Value = resp
            .json()
            .await
            .map_err(|e| AppError::Internal(format!("Ошибка ответа VK API: {e}")))?;

        if let Some(err_msg) = payload.pointer("/error/error_msg").and_then(|v| v.as_str()) {
            return Err(AppError::Unavailable(format!("VK API: {err_msg}")));
        }

        payload
            .pointer("/response/0/url")
            .and_then(|u| u.as_str())
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .ok_or_else(|| {
                AppError::Unavailable(
                    "VK не вернул прямую ссылку на аудио (возможны ограничения прав токена)."
                        .into(),
                )
            })
    }

    pub async fn get_providers_config(&self) -> MusicProvidersConfigStatus {
        let env_path = lavalink_env_path();
        let content = tokio::fs::read_to_string(&env_path)
            .await
            .unwrap_or_default();
        parse_providers_config_status(&content)
    }

    pub async fn update_provider_tokens(
        &self,
        req: UpdateMusicTokensRequest,
    ) -> AppResult<UpdateMusicTokensResponse> {
        let mut updates: Vec<(&'static str, String)> = Vec::new();
        if let Some(raw) = req.yandex_token {
            let tok = raw.trim().to_string();
            if tok.is_empty() {
                updates.push(("YANDEX_MUSIC_ENABLED", "false".to_string()));
                updates.push(("YANDEX_MUSIC_TOKEN", String::new()));
            } else {
                updates.push(("YANDEX_MUSIC_ENABLED", "true".to_string()));
                updates.push(("YANDEX_MUSIC_TOKEN", tok));
            }
        }
        if let Some(raw) = req.vk_token {
            let tok = raw.trim().to_string();
            if tok.is_empty() {
                updates.push(("VK_MUSIC_ENABLED", "false".to_string()));
                updates.push(("VK_MUSIC_USER_TOKEN", String::new()));
            } else {
                updates.push(("VK_MUSIC_ENABLED", "true".to_string()));
                updates.push(("VK_MUSIC_USER_TOKEN", tok));
            }
        }
        if updates.is_empty() {
            return Err(AppError::BadRequest("Не указан ни один токен".into()));
        }

        let env_path = lavalink_env_path();
        let pairs: Vec<(&str, &str)> = updates.iter().map(|(k, v)| (*k, v.as_str())).collect();
        write_lavalink_env_updates(&env_path, &pairs).await?;

        let status = self.get_providers_config().await;
        let restarted = restart_lavalink_service().await;
        info!(
            "Updated Lavalink provider tokens (yandex_configured={}, vk_configured={}, restarted={restarted})",
            status.yandex_configured, status.vk_configured
        );

        let message = if restarted {
            "Настройки сохранены, Lavalink перезапускается.".into()
        } else {
            "Настройки сохранены в lavalink.env. Перезапустите kamish-lavalink вручную.".into()
        };

        Ok(UpdateMusicTokensResponse {
            yandex_configured: status.yandex_configured,
            vk_configured: status.vk_configured,
            restarted,
            message,
        })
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
            .arg("--ao=alsa")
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

fn is_yandex_track(track: &Track) -> bool {
    track.source.eq_ignore_ascii_case("yandexmusic") || track.uri.contains("music.yandex.")
}

fn is_vk_track(track: &Track) -> bool {
    track.source.eq_ignore_ascii_case("vkmusic") || track.uri.contains("vk.com/audio")
}

fn extract_yandex_track_id(uri: &str) -> Option<String> {
    let idx = uri.find("/track/")?;
    let rest = &uri[idx + 7..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        Some(digits)
    }
}

fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim().to_string())
}

fn build_yandex_mp3_url_from_xml(xml: &str) -> Option<String> {
    use md5::{Digest, Md5};
    let host = extract_xml_tag(xml, "host")?;
    let path = extract_xml_tag(xml, "path")?;
    let ts = extract_xml_tag(xml, "ts")?;
    let s = extract_xml_tag(xml, "s")?;
    let path_trimmed = path.strip_prefix('/').unwrap_or(&path);
    let mut hasher = Md5::new();
    hasher.update(format!("XGRlBW9FXlekgbPrRHuSiA{path_trimmed}{s}").as_bytes());
    let sign = format!("{:x}", hasher.finalize());
    Some(format!("https://{host}/get-mp3/{sign}/{ts}{path}"))
}

fn extract_vk_audio_id(uri: &str) -> Option<String> {
    let idx = uri.find("audio")?;
    let rest = &uri[idx + 5..];
    let raw: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '_' || *c == '-')
        .collect();
    if raw.contains('_') && raw.len() >= 3 {
        Some(raw)
    } else {
        None
    }
}

fn lavalink_env_path() -> PathBuf {
    std::env::var("LAVALINK_ENV_FILE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(DEFAULT_LAVALINK_ENV_FILE))
}

fn parse_providers_config_status(content: &str) -> MusicProvidersConfigStatus {
    let mut yandex_enabled = false;
    let mut yandex_has_token = false;
    let mut vk_enabled = false;
    let mut vk_has_token = false;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, val)) = trimmed.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        match key {
            "YANDEX_MUSIC_ENABLED" => yandex_enabled = val.eq_ignore_ascii_case("true"),
            "YANDEX_MUSIC_TOKEN" => yandex_has_token = !val.is_empty(),
            "VK_MUSIC_ENABLED" => vk_enabled = val.eq_ignore_ascii_case("true"),
            "VK_MUSIC_USER_TOKEN" => vk_has_token = !val.is_empty(),
            _ => {}
        }
    }

    MusicProvidersConfigStatus {
        yandex_configured: yandex_enabled && yandex_has_token,
        vk_configured: vk_enabled && vk_has_token,
    }
}

fn upsert_env_vars(existing: &str, updates: &[(&str, &str)]) -> String {
    let mut seen = vec![false; updates.len()];
    let mut out_lines: Vec<String> = Vec::new();

    for line in existing.lines() {
        let trimmed = line.trim();
        let mut replaced = false;
        if !trimmed.starts_with('#') {
            if let Some((key, _)) = line.split_once('=') {
                let key_trimmed = key.trim();
                for (i, (uk, uv)) in updates.iter().enumerate() {
                    if key_trimmed == *uk {
                        out_lines.push(format!("{uk}={uv}"));
                        seen[i] = true;
                        replaced = true;
                        break;
                    }
                }
            }
        }
        if !replaced {
            out_lines.push(line.to_string());
        }
    }

    for (i, (uk, uv)) in updates.iter().enumerate() {
        if !seen[i] {
            out_lines.push(format!("{uk}={uv}"));
        }
    }

    let mut result = out_lines.join("\n");
    if !result.ends_with('\n') {
        result.push('\n');
    }
    result
}

async fn write_lavalink_env_updates(path: &PathBuf, updates: &[(&str, &str)]) -> AppResult<bool> {
    let existing = tokio::fs::read_to_string(path).await.unwrap_or_default();
    let updated = upsert_env_vars(&existing, updates);
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }
    }
    let tmp_path = path.with_extension("env.tmp");
    if tokio::fs::write(&tmp_path, updated.as_bytes())
        .await
        .is_ok()
    {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o600));
        }
        if tokio::fs::rename(&tmp_path, path).await.is_ok() {
            return Ok(true);
        }
        let _ = tokio::fs::remove_file(&tmp_path).await;
    }

    tokio::fs::write(path, updated.as_bytes())
        .await
        .map_err(|e| AppError::Internal(format!("Не удалось записать {}: {e}", path.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(true)
}

async fn restart_lavalink_service() -> bool {
    #[cfg(unix)]
    {
        let res = tokio::time::timeout(
            Duration::from_secs(10),
            Command::new("systemctl")
                .args(["restart", "kamish-lavalink"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status(),
        )
        .await;
        matches!(res, Ok(Ok(st)) if st.success())
    }
    #[cfg(not(unix))]
    {
        false
    }
}

fn normalize_search_prefix(source: &str) -> &'static str {
    match source.trim().to_ascii_lowercase().as_str() {
        "ytm" | "ytmsearch" | "youtube_music" | "youtubemusic" => "ytmsearch",
        "ym" | "ymsearch" | "yandex" | "yandexmusic" => "ymsearch",
        "vk" | "vksearch" | "vkmusic" => "vksearch",
        "sc" | "scsearch" | "soundcloud" => "scsearch",
        _ => "ytsearch",
    }
}

fn is_youtube_like_source(source: &str) -> bool {
    matches!(
        source.trim().to_ascii_lowercase().as_str(),
        "yt" | "ytsearch" | "youtube" | "ytm" | "ytmsearch" | "youtube_music" | "youtubemusic"
    )
}

fn compute_providers_ready(sources: &[String]) -> MusicProvidersStatus {
    let has = |needle: &str| sources.iter().any(|s| s.eq_ignore_ascii_case(needle));
    MusicProvidersStatus {
        vk_music: has("vkmusic"),
        yandex_music: has("yandexmusic"),
        soundcloud: has("soundcloud"),
        youtube_music: has("youtube") || has("youtubemusic"),
    }
}

fn parse_lavalink_loadtracks(val: &Value) -> AppResult<Vec<Track>> {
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
        "empty" => {}
        "error" => {
            let message = val
                .pointer("/data/message")
                .and_then(|m| m.as_str())
                .unwrap_or("Неизвестная ошибка загрузки трека");
            let severity = val
                .pointer("/data/severity")
                .and_then(|s| s.as_str())
                .unwrap_or("common");
            warn!("Lavalink loadtracks error ({severity}): {message}");
            return Err(AppError::Unavailable(format!("Ошибка Lavalink: {message}")));
        }
        other => {
            debug!("Unexpected Lavalink loadType: {other}");
        }
    }

    Ok(tracks)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lavalink_search_response() {
        let payload = json!({
            "loadType": "search",
            "data": [
                {
                    "info": {
                        "title": "Test Track",
                        "author": "Test Artist",
                        "length": 185000,
                        "uri": "https://soundcloud.com/test/track",
                        "sourceName": "soundcloud"
                    }
                }
            ]
        });

        let tracks = parse_lavalink_loadtracks(&payload).expect("search should parse");
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].title, "Test Track");
        assert_eq!(tracks[0].artist, "Test Artist");
        assert_eq!(tracks[0].duration_secs, 185);
        assert_eq!(tracks[0].source, "soundcloud");
        assert_eq!(tracks[0].uri, "https://soundcloud.com/test/track");
    }

    #[test]
    fn parses_lavalink_single_track_and_playlist() {
        let single = json!({
            "loadType": "track",
            "data": {
                "info": {
                    "title": "Single",
                    "length": 60000,
                    "uri": "https://example.com/a.mp3"
                }
            }
        });
        let tracks = parse_lavalink_loadtracks(&single).expect("track should parse");
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].artist, "Unknown");
        assert_eq!(tracks[0].source, "lavalink");
        assert_eq!(tracks[0].duration_secs, 60);

        let playlist = json!({
            "loadType": "playlist",
            "data": {
                "tracks": [
                    {
                        "info": {
                            "title": "One",
                            "author": "A",
                            "length": 1000,
                            "uri": "https://example.com/1.mp3",
                            "sourceName": "http"
                        }
                    },
                    {
                        "info": {
                            "title": "Missing URI"
                        }
                    }
                ]
            }
        });
        let pl = parse_lavalink_loadtracks(&playlist).expect("playlist should parse");
        assert_eq!(pl.len(), 1);
        assert_eq!(pl[0].title, "One");
    }

    #[test]
    fn handles_lavalink_empty_and_error() {
        let empty = json!({ "loadType": "empty", "data": {} });
        let tracks = parse_lavalink_loadtracks(&empty).expect("empty should succeed");
        assert!(tracks.is_empty());

        let err_payload = json!({
            "loadType": "error",
            "data": {
                "message": "Track blocked",
                "severity": "fault"
            }
        });
        let err = parse_lavalink_loadtracks(&err_payload).expect_err("error should fail");
        assert!(matches!(err, AppError::Unavailable(_)));
        assert!(err.to_string().contains("Track blocked"));
    }

    #[test]
    fn normalizes_all_music_source_prefixes() {
        assert_eq!(normalize_search_prefix("vk"), "vksearch");
        assert_eq!(normalize_search_prefix("vksearch"), "vksearch");
        assert_eq!(normalize_search_prefix("vkmusic"), "vksearch");
        assert_eq!(normalize_search_prefix("ym"), "ymsearch");
        assert_eq!(normalize_search_prefix("yandex"), "ymsearch");
        assert_eq!(normalize_search_prefix("yandexmusic"), "ymsearch");
        assert_eq!(normalize_search_prefix("sc"), "scsearch");
        assert_eq!(normalize_search_prefix("soundcloud"), "scsearch");
        assert_eq!(normalize_search_prefix("ytm"), "ytmsearch");
        assert_eq!(normalize_search_prefix("youtube_music"), "ytmsearch");
        assert_eq!(normalize_search_prefix("yt"), "ytsearch");
        assert_eq!(normalize_search_prefix("unknown"), "ytsearch");
    }

    #[test]
    fn computes_providers_ready_from_lavalink_sources() {
        let partial = vec!["soundcloud".to_string(), "youtube".to_string()];
        let st = compute_providers_ready(&partial);
        assert!(st.soundcloud);
        assert!(st.youtube_music);
        assert!(!st.yandex_music);
        assert!(!st.vk_music);

        let full = vec![
            "soundcloud".to_string(),
            "youtube".to_string(),
            "yandexmusic".to_string(),
            "vkmusic".to_string(),
        ];
        let st_full = compute_providers_ready(&full);
        assert!(st_full.soundcloud);
        assert!(st_full.youtube_music);
        assert!(st_full.yandex_music);
        assert!(st_full.vk_music);
    }

    #[test]
    fn upsert_env_vars_updates_existing_and_preserves_others() {
        let initial = "# Comment\nLAVALINK_PASSWORD=secret\nYANDEX_MUSIC_ENABLED=false\nYANDEX_MUSIC_TOKEN=\nVK_MUSIC_USER_TOKEN=keepme\n";
        let updated = upsert_env_vars(
            initial,
            &[
                ("YANDEX_MUSIC_ENABLED", "true"),
                ("YANDEX_MUSIC_TOKEN", "new_tok"),
            ],
        );
        assert!(updated.contains("# Comment\n"));
        assert!(updated.contains("LAVALINK_PASSWORD=secret\n"));
        assert!(updated.contains("YANDEX_MUSIC_ENABLED=true\n"));
        assert!(updated.contains("YANDEX_MUSIC_TOKEN=new_tok\n"));
        assert!(updated.contains("VK_MUSIC_USER_TOKEN=keepme\n"));
        assert!(!updated.contains("YANDEX_MUSIC_ENABLED=false"));
        assert!(updated.ends_with('\n'));
    }

    #[test]
    fn upsert_env_vars_appends_missing_keys() {
        let updated = upsert_env_vars(
            "LAVALINK_URL=http://127.0.0.1:2333\n",
            &[("YANDEX_MUSIC_ENABLED", "true")],
        );
        assert_eq!(
            updated,
            "LAVALINK_URL=http://127.0.0.1:2333\nYANDEX_MUSIC_ENABLED=true\n"
        );
    }

    #[test]
    fn parses_providers_config_status_from_env() {
        let empty = parse_providers_config_status("YANDEX_MUSIC_ENABLED=true\nYANDEX_MUSIC_TOKEN=\nVK_MUSIC_ENABLED=false\nVK_MUSIC_USER_TOKEN=abc\n");
        assert!(!empty.yandex_configured);
        assert!(!empty.vk_configured);

        let full = parse_providers_config_status("YANDEX_MUSIC_ENABLED=true\nYANDEX_MUSIC_TOKEN=y0_test\nVK_MUSIC_ENABLED=true\nVK_MUSIC_USER_TOKEN=vk_test\n");
        assert!(full.yandex_configured);
        assert!(full.vk_configured);
    }

    #[test]
    fn extracts_yandex_and_vk_ids_and_builds_mp3_url() {
        assert_eq!(
            extract_yandex_track_id("https://music.yandex.com/track/70674415"),
            Some("70674415".to_string())
        );
        assert_eq!(
            extract_yandex_track_id("https://music.yandex.ru/album/1234/track/56789?from=web"),
            Some("56789".to_string())
        );
        assert_eq!(
            extract_vk_audio_id("https://vk.com/audio-12345_67890?extra=1"),
            Some("-12345_67890".to_string())
        );

        let xml = "<download-info><host>s1.example</host><path>/rmusic/test/a.mp3</path><ts>123</ts><s>abc</s></download-info>";
        let url = build_yandex_mp3_url_from_xml(xml).expect("mp3 url");
        assert!(url.starts_with("https://s1.example/get-mp3/"));
        assert!(url.ends_with("/123/rmusic/test/a.mp3"));
    }
}
