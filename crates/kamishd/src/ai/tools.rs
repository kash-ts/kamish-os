use crate::ai::ToolCallRecord;
use crate::audio::AudioManager;
use crate::error::{AppError, AppResult};
use crate::events::EventBus;
use crate::music::MusicManager;
use crate::scheduler::SchedulerService;
use crate::smarthome::SmartHomeManager;
use crate::system::collect_hardware_status;
use crate::AppState;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::sync::{Arc, Weak};

/// Non-cyclic subsystem handles used by tool execution and background workers.
#[derive(Clone)]
pub struct ToolDeps {
    pub db: SqlitePool,
    pub events: EventBus,
    pub scheduler: SchedulerService,
    pub smarthome: Weak<SmartHomeManager>,
    pub audio: Weak<AudioManager>,
    pub music: Weak<MusicManager>,
}

impl ToolDeps {
    pub fn from_state(state: &AppState) -> Self {
        Self {
            db: state.db.clone(),
            events: state.events.clone(),
            scheduler: state.scheduler.clone(),
            smarthome: Arc::downgrade(&state.smarthome),
            audio: Arc::downgrade(&state.audio),
            music: Arc::downgrade(&state.music),
        }
    }

    fn upgrade_smarthome(&self) -> AppResult<Arc<SmartHomeManager>> {
        self.smarthome
            .upgrade()
            .ok_or_else(|| AppError::Unavailable("Подсистема умного дома недоступна".into()))
    }

    fn upgrade_audio(&self) -> AppResult<Arc<AudioManager>> {
        self.audio
            .upgrade()
            .ok_or_else(|| AppError::Unavailable("Подсистема аудио недоступна".into()))
    }

    fn upgrade_music(&self) -> AppResult<Arc<MusicManager>> {
        self.music
            .upgrade()
            .ok_or_else(|| AppError::Unavailable("Подсистема музыки недоступна".into()))
    }
}

/// Collect valid rooms and device names to attach to smart-home tool errors so the LLM can self-correct.
pub async fn smart_home_hint(deps: &ToolDeps) -> Value {
    let Some(smarthome) = deps.smarthome.upgrade() else {
        return json!({ "available_rooms": [], "available_devices": [] });
    };
    let devs = smarthome.list_devices().await.unwrap_or_default();
    let mut rooms: Vec<String> = Vec::new();
    let mut names: Vec<String> = Vec::with_capacity(devs.len());
    for d in devs {
        let r = d.room.trim();
        if !r.is_empty() && !rooms.iter().any(|x| x.eq_ignore_ascii_case(r)) {
            rooms.push(r.to_string());
        }
        names.push(format!("{} ({})", d.name, d.room));
    }
    json!({
        "available_rooms": rooms,
        "available_devices": names,
    })
}

/// Execute one of the strictly typed tools using non-cyclic `ToolDeps`.
pub async fn execute_tool_with_deps(name: &str, args: Value, deps: &ToolDeps) -> ToolCallRecord {
    let res: AppResult<Value> = match name {
        "create_alarm" => {
            let time = args.get("time").and_then(|v| v.as_str()).unwrap_or("");
            let rec = args.get("recurrence").and_then(|v| v.as_str());
            let lbl = args.get("label").and_then(|v| v.as_str());
            deps.scheduler
                .create_alarm(time, rec, lbl, None)
                .await
                .map(|a| json!(a))
        }
        "delete_alarm" => {
            let id = args.get("id").and_then(|v| v.as_str()).unwrap_or("");
            deps.scheduler
                .delete_alarm(id)
                .await
                .map(|_| json!({ "deleted": id }))
        }
        "list_alarms" => deps.scheduler.list_alarms().await.map(|a| json!(a)),
        "snooze_alarm" => match deps.upgrade_audio() {
            Ok(audio) => {
                audio.stop_alarm().await;
                let mins = args.get("minutes").and_then(|v| v.as_i64()).unwrap_or(5);
                deps.scheduler
                    .create_reminder("Отложенный будильник", Some(mins), None)
                    .await
                    .map(|r| json!(r))
            }
            Err(e) => Err(e),
        },
        "create_reminder" => {
            let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
            let mins = args.get("minutes").and_then(|v| v.as_i64()).or(Some(10));
            deps.scheduler
                .create_reminder(text, mins, None)
                .await
                .map(|r| json!(r))
        }
        "list_reminders" => deps.scheduler.list_reminders().await.map(|r| json!(r)),
        "set_volume" => match deps.upgrade_audio() {
            Ok(audio) => {
                let vol = args.get("volume").and_then(|v| v.as_u64()).unwrap_or(50) as u8;
                let applied = audio.set_volume(vol);
                Ok(json!({ "volume": applied, "safe_ceiling": audio.get_safe_ceiling() }))
            }
            Err(e) => Err(e),
        },
        "play_music" => match deps.upgrade_music() {
            Ok(music) => {
                let q = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
                let src = args
                    .get("source")
                    .and_then(|v| v.as_str())
                    .unwrap_or("ytsearch");
                music.play_query(q, src).await.map(|s| json!(s))
            }
            Err(e) => Err(e),
        },
        "pause_music" => match deps.upgrade_music() {
            Ok(music) => music.pause().await.map(|s| json!(s)),
            Err(e) => Err(e),
        },
        "resume_music" => match deps.upgrade_music() {
            Ok(music) => music.resume().await.map(|s| json!(s)),
            Err(e) => Err(e),
        },
        "stop_music" => match deps.upgrade_music() {
            Ok(music) => music.stop().await.map(|s| json!(s)),
            Err(e) => Err(e),
        },
        "search_music" => match deps.upgrade_music() {
            Ok(music) => {
                let q = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
                let src = args
                    .get("source")
                    .and_then(|v| v.as_str())
                    .unwrap_or("ytsearch");
                music.search(q, src).await.map(|r| json!(r))
            }
            Err(e) => Err(e),
        },
        "get_current_track" => match deps.upgrade_music() {
            Ok(music) => Ok(json!(music.get_status().await)),
            Err(e) => Err(e),
        },
        "get_device_status" => Ok(json!(collect_hardware_status())),
        "list_smart_devices" => match deps.upgrade_smarthome() {
            Ok(smarthome) => {
                let room_filter = args
                    .get("room")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_lowercase())
                    .filter(|s| !s.is_empty());
                smarthome.list_devices().await.map(|devs| {
                    let semantic: Vec<Value> = devs
                        .into_iter()
                        .filter(|d| {
                            room_filter
                                .as_ref()
                                .map(|rf| d.room.to_lowercase().contains(rf))
                                .unwrap_or(true)
                        })
                        .map(|d| {
                            json!({
                                "name": d.name,
                                "room": d.room,
                                "aliases": d.aliases,
                                "type": d.type_label,
                                "category": d.category,
                                "online": d.online,
                                "capabilities": d.capabilities,
                                "state": d.state,
                            })
                        })
                        .collect();
                    json!(semantic)
                })
            }
            Err(e) => Err(e),
        },
        "get_smart_device_state" => match deps.upgrade_smarthome() {
            Ok(smarthome) => {
                let q = args.get("device").and_then(|v| v.as_str()).unwrap_or("");
                smarthome.find_device_by_query(q).await.map(|d| {
                    json!({
                        "name": d.name,
                        "room": d.room,
                        "type": d.type_label,
                        "online": d.online,
                        "state": d.state,
                    })
                })
            }
            Err(e) => Err(e),
        },
        "set_smart_device_power" | "control_smart_device" => match deps.upgrade_smarthome() {
            Ok(smarthome) => {
                let dev_name = args
                    .get("device")
                    .or_else(|| args.get("name"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let on = args.get("on").and_then(|v| v.as_bool()).unwrap_or(true);
                smarthome
                    .set_device_power_by_name(dev_name, on)
                    .await
                    .map(|d| json!({ "name": d.name, "room": d.room, "on": on }))
            }
            Err(e) => Err(e),
        },
        "set_room_power" => match deps.upgrade_smarthome() {
            Ok(smarthome) => {
                let room = args.get("room").and_then(|v| v.as_str()).unwrap_or("");
                let on = args.get("on").and_then(|v| v.as_bool()).unwrap_or(true);
                let low = room.trim().to_lowercase();
                if matches!(low.as_str(), "все" | "всё" | "дом" | "везде" | "all") {
                    smarthome
                        .set_all_power(on)
                        .await
                        .map(|count| json!({ "room": "все", "count": count, "on": on }))
                } else {
                    smarthome
                        .set_room_power(room, on)
                        .await
                        .map(|devs| json!({ "room": room, "count": devs.len(), "on": on }))
                }
            }
            Err(e) => Err(e),
        },
        "set_smart_device_brightness" => match deps.upgrade_smarthome() {
            Ok(smarthome) => {
                let dev = args.get("device").and_then(|v| v.as_str()).unwrap_or("");
                let pct = args.get("percent").and_then(|v| v.as_u64()).unwrap_or(50) as u8;
                smarthome
                    .set_device_brightness(dev, pct)
                    .await
                    .map(|d| json!({ "name": d.name, "brightness_pct": pct }))
            }
            Err(e) => Err(e),
        },
        "set_smart_device_color" => match deps.upgrade_smarthome() {
            Ok(smarthome) => {
                let dev = args.get("device").and_then(|v| v.as_str()).unwrap_or("");
                let color = args.get("color").and_then(|v| v.as_str()).unwrap_or("");
                smarthome
                    .set_device_color(dev, color)
                    .await
                    .map(|d| json!({ "name": d.name, "color": color }))
            }
            Err(e) => Err(e),
        },
        "list_smart_scenes" => match deps.upgrade_smarthome() {
            Ok(smarthome) => smarthome.list_scenes().await.map(|s| json!(s)),
            Err(e) => Err(e),
        },
        "activate_smart_scene" => match deps.upgrade_smarthome() {
            Ok(smarthome) => {
                let scene = args.get("scene").and_then(|v| v.as_str()).unwrap_or("");
                smarthome
                    .activate_scene(scene)
                    .await
                    .map(|s| json!({ "name": s.name, "actions": s.actions.len() }))
            }
            Err(e) => Err(e),
        },
        _ => Err(AppError::BadRequest(format!(
            "Неизвестный инструмент: {name}"
        ))),
    };

    match res {
        Ok(val) => ToolCallRecord {
            tool: name.to_string(),
            success: true,
            result: val,
        },
        Err(e) => {
            let mut result = json!({ "error": e.to_string() });
            if matches!(
                name,
                "get_smart_device_state"
                    | "set_smart_device_power"
                    | "control_smart_device"
                    | "set_room_power"
                    | "set_smart_device_brightness"
                    | "set_smart_device_color"
            ) {
                result["hint"] = smart_home_hint(deps).await;
            }
            ToolCallRecord {
                tool: name.to_string(),
                success: false,
                result,
            }
        }
    }
}

/// Execute one of the strictly typed tools (preserving public signature).
pub async fn execute_tool(name: &str, args: Value, state: &AppState) -> ToolCallRecord {
    execute_tool_with_deps(name, args, &ToolDeps::from_state(state)).await
}
