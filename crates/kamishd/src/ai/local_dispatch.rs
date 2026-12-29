use crate::ai::local_parser::{parse_local_intent, LocalParseOutcome, LocalReplyKind};
use crate::ai::memory::{MemoryManager, UpsertMemoryFactRequest};
use crate::ai::pending_actions::{PendingActionsManager, SchedulePendingRequest};
use crate::ai::personas::AiPersona;
use crate::ai::tools::execute_tool;
use crate::ai::{ToolCallRecord, SYSTEM_PROMPT};
use crate::error::{AppError, AppResult};
use crate::AppState;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::Notify;

const MAX_CONTEXT_DEVICES: usize = 25;
const MAX_VOICE_RESPONSE_CHARS: usize = 300;

pub async fn try_tier1_local(
    clean: &str,
    sid: &str,
    memory_scope: &str,
    memory: &MemoryManager,
    pending: &PendingActionsManager,
    pending_notify: &Arc<Notify>,
    state: &AppState,
) -> AppResult<Option<(String, Vec<ToolCallRecord>)>> {
    let outcome = parse_local_intent(
        clean,
        state.audio.get_volume(),
        state.audio.is_alarm_ringing(),
    );
    let Some(outcome) = outcome else {
        return Ok(None);
    };

    match outcome {
        LocalParseOutcome::StopRingingAlarm => {
            state.audio.stop_alarm().await;
            Ok(Some(("Будильник выключен.".into(), vec![])))
        }
        LocalParseOutcome::Mute(m) => {
            state.audio.set_muted(m);
            let msg = if m {
                "Звук выключен."
            } else {
                "Звук включён."
            };
            Ok(Some((msg.into(), vec![])))
        }
        LocalParseOutcome::SaveFact {
            category,
            fact_key,
            fact_value,
        } => {
            let req = UpsertMemoryFactRequest {
                memory_scope: memory_scope.into(),
                category,
                fact_key,
                fact_value,
                pinned: false,
                source_session_id: Some(sid.into()),
            };
            memory.upsert_fact(req).await?;
            Ok(Some(("Хорошо, запомнил.".into(), vec![])))
        }
        LocalParseOutcome::RecallMemory { query } => {
            let ans = memory.recall_for_query(memory_scope, &query).await;
            Ok(Some((ans, vec![])))
        }
        LocalParseOutcome::DeferredTool {
            mut tool,
            mut args,
            delay_secs,
            description_ru,
        } => {
            if tool == "play_music"
                && args.get("source").is_none()
                && (description_ru.starts_with("включи ") || description_ru.starts_with("зажги "))
            {
                if let Some(target) = args
                    .get("query")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                {
                    if state.smarthome.find_device_by_query(&target).await.is_ok() {
                        tool = "set_smart_device_power";
                        args = json!({ "device": target, "on": true });
                    }
                }
            }
            let req = SchedulePendingRequest {
                memory_scope: memory_scope.into(),
                session_id: Some(sid.into()),
                tool_name: tool.into(),
                arguments: args,
                description_ru: description_ru.clone(),
                delay_secs,
                grace_secs: None,
            };
            match pending.schedule_action(req, Some(&state.events)).await {
                Ok(action) => {
                    pending_notify.notify_one();
                    let res = json!({
                        "scheduled": true,
                        "id": action.id,
                        "execute_at": action.execute_at
                    });
                    let tc = ToolCallRecord {
                        tool: tool.into(),
                        success: true,
                        result: res,
                    };
                    Ok(Some((
                        format!("Хорошо, запланировал: {description_ru}."),
                        vec![tc],
                    )))
                }
                Err(AppError::BadRequest(msg)) => {
                    let res = json!({ "error": msg, "blocked_safety": true });
                    let tc = ToolCallRecord {
                        tool: tool.into(),
                        success: false,
                        result: res,
                    };
                    Ok(Some((msg, vec![tc])))
                }
                Err(e) => Err(e),
            }
        }
        LocalParseOutcome::DirectTool {
            tool,
            args,
            reply_kind,
        } => run_local_direct_tool(tool, args, reply_kind, state).await,
    }
}

async fn run_local_direct_tool(
    mut tool: &'static str,
    mut args: Value,
    reply_kind: LocalReplyKind,
    state: &AppState,
) -> AppResult<Option<(String, Vec<ToolCallRecord>)>> {
    if let LocalReplyKind::PlayMusicOrDevice { ref target } = reply_kind {
        if state.smarthome.find_device_by_query(target).await.is_ok() {
            tool = "set_smart_device_power";
            args = json!({ "device": target, "on": true });
            let tc = execute_tool(tool, args, state).await;
            if tc.success {
                let dev = tc
                    .result
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or(target);
                return Ok(Some((format!("Включаю: {dev}."), vec![tc])));
            }
            return Ok(None);
        }
    }

    let tc = execute_tool(tool, args, state).await;
    match reply_kind {
        LocalReplyKind::SmartScene => Ok(tc.success.then(|| {
            let sname = tc.result.get("name").and_then(|v| v.as_str()).unwrap_or("");
            (format!("Активирую сценарий «{sname}»."), vec![tc])
        })),
        LocalReplyKind::SmartRoomPower { room, on } => Ok(tc.success.then(|| {
            let verb = if on {
                "Включаю"
            } else {
                "Выключаю"
            };
            let msg = if room == "все" {
                format!("{verb} все устройства.")
            } else {
                format!("{verb} устройства в комнате «{room}».")
            };
            (msg, vec![tc])
        })),
        LocalReplyKind::SmartDevicePower { device, on } => Ok(tc.success.then(|| {
            let verb = if on {
                "Включаю"
            } else {
                "Выключаю"
            };
            let dev = tc
                .result
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(&device);
            (format!("{verb}: {dev}."), vec![tc])
        })),
        LocalReplyKind::Fixed(msg) => Ok(Some((msg.into(), vec![tc]))),
        LocalReplyKind::VolumeSet => {
            let vol = tc
                .result
                .get("volume")
                .and_then(|v| v.as_u64())
                .unwrap_or(50);
            Ok(Some((
                format!("Громкость установлена на {vol}%."),
                vec![tc],
            )))
        }
        LocalReplyKind::VolumeStepped { delta } => {
            let vol = tc
                .result
                .get("volume")
                .and_then(|v| v.as_u64())
                .unwrap_or(50);
            let dir = if delta < 0 {
                "тише"
            } else {
                "громче"
            };
            Ok(Some((
                format!("Сделала {dir}, громкость {vol}%."),
                vec![tc],
            )))
        }
        LocalReplyKind::AlarmCreated { time } => {
            Ok(Some((format!("Будильник установлен на {time}."), vec![tc])))
        }
        LocalReplyKind::PlaybackPaused => Ok(Some(("Музыка на паузе.".into(), vec![tc]))),
        LocalReplyKind::PlaybackResumed => {
            Ok(Some(("Продолжаю воспроизведение.".into(), vec![tc])))
        }
        LocalReplyKind::PlaybackStopped => {
            Ok(Some(("Воспроизведение остановлено.".into(), vec![tc])))
        }
        LocalReplyKind::PlayMusic { query }
        | LocalReplyKind::PlayMusicOrDevice { target: query } => {
            let msg = if tc.success {
                let title = tc
                    .result
                    .pointer("/current_track/title")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&query);
                format!("Включаю: {title}.")
            } else {
                let err = tc
                    .result
                    .get("error")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if err.to_lowercase().contains("не найдено") {
                    format!("Не нашёл «{query}».")
                } else {
                    "Не получилось включить.".into()
                }
            };
            Ok(Some((msg, vec![tc])))
        }
        LocalReplyKind::DeviceStatus => {
            let temp = tc
                .result
                .get("cpu_temp_c")
                .and_then(|v| v.as_f64())
                .map(|t| format!("{t:.0}°C"))
                .unwrap_or_else(|| "неизвестна".into());
            Ok(Some((
                format!("Колонка работает в штатном режиме, температура процессора {temp}."),
                vec![tc],
            )))
        }
    }
}

pub fn assemble_system_prompt(
    persona: &AiPersona,
    memory_block: &str,
    runtime_ctx: &str,
) -> String {
    let mut parts = vec![SYSTEM_PROMPT.trim().to_string()];
    let addon = persona.system_prompt_addon.trim();
    if !addon.is_empty() {
        parts.push(format!("Профиль ассистента «{}»:\n{addon}", persona.name));
    }
    if !memory_block.is_empty() {
        parts.push(memory_block.to_string());
    }
    parts.push(runtime_ctx.to_string());
    parts.join("\n\n")
}

/// Build a compact, secret-free snapshot of speaker & smart-home state for the LLM system prompt.
pub async fn build_runtime_context(state: &AppState) -> String {
    let vol = state.audio.get_volume();
    let muted = state.audio.is_muted();
    let music = state.music.get_status().await;
    let music_line = match music.current_track {
        Some(ref t) if music.status == crate::music::PlaybackStatus::Playing => {
            format!("играет «{}»", t.title)
        }
        Some(ref t) => format!("на паузе «{}»", t.title),
        None => "не играет".to_string(),
    };

    let mut lines = vec![
        "Текущее состояние колонки и умного дома:".to_string(),
        format!(
            "- Громкость: {vol}%{}",
            if muted { " (без звука)" } else { "" }
        ),
        format!("- Музыка: {music_line}"),
    ];

    if let Ok(devs) = state.smarthome.list_devices().await {
        let mut rooms: Vec<String> = Vec::new();
        for d in &devs {
            let r = d.room.trim();
            if !r.is_empty() && !rooms.iter().any(|x| x.eq_ignore_ascii_case(r)) {
                rooms.push(r.to_string());
            }
        }
        lines.push(if rooms.is_empty() {
            "- Комнаты: нет".into()
        } else {
            format!("- Комнаты: {}", rooms.join(", "))
        });
        if devs.is_empty() {
            lines.push("- Устройства: нет добавленных".into());
        } else {
            lines.push("- Устройства:".into());
            for d in devs.iter().take(MAX_CONTEXT_DEVICES) {
                let status = if d.online {
                    "онлайн"
                } else {
                    "оффлайн"
                };
                let power = d
                    .state
                    .power
                    .map(|on| if on { "вкл" } else { "выкл" })
                    .unwrap_or("?");
                lines.push(format!(
                    "  • «{}» [комната: {}, тип: {}, {}, {}]",
                    d.name, d.room, d.type_label, status, power
                ));
            }
            if devs.len() > MAX_CONTEXT_DEVICES {
                lines.push(format!(
                    "  • …и ещё {} (вызови list_smart_devices)",
                    devs.len() - MAX_CONTEXT_DEVICES
                ));
            }
        }
    }

    if let Ok(scenes) = state.smarthome.list_scenes().await {
        if !scenes.is_empty() {
            let names: Vec<String> = scenes
                .into_iter()
                .map(|s| format!("«{}»", s.name))
                .collect();
            lines.push(format!("- Сценарии: {}", names.join(", ")));
        }
    }

    lines.push(
        "Для одного устройства вызывай set_smart_device_power с точным именем из списка; для всей комнаты — set_room_power с точным названием комнаты.".into(),
    );
    lines.join("\n")
}

pub fn sanitize_voice_response(raw: &str) -> String {
    let mut no_code = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("```") {
        no_code.push_str(&rest[..start]);
        let after_start = &rest[start + 3..];
        if let Some(end) = after_start.find("```") {
            rest = &after_start[end + 3..];
        } else {
            rest = "";
            break;
        }
    }
    no_code.push_str(rest);

    let cleaned: String = no_code
        .chars()
        .map(|c| match c {
            '`' | '*' | '#' | '~' | '\n' | '\r' | '\t' => ' ',
            _ => c,
        })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return "Я не могу озвучить программный код.".into();
    }
    if collapsed.chars().count() <= MAX_VOICE_RESPONSE_CHARS {
        return collapsed;
    }
    let cut: String = collapsed.chars().take(MAX_VOICE_RESPONSE_CHARS).collect();
    if let Some(idx) = cut.rfind(['.', '!', '?']) {
        if idx > cut.len() / 3 {
            return cut[..=idx].trim().to_string();
        }
    }
    if let Some(idx) = cut.rfind(' ') {
        return cut[..idx].trim().to_string();
    }
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_voice_response_strips_code_and_caps_length() {
        let with_code = "Вот пример:\n```rust\nfn main() { println!(\"hi\"); }\n```\nГотово!";
        assert_eq!(sanitize_voice_response(with_code), "Вот пример: Готово!");
        let code_only = "```python\nprint(123)\n```";
        assert_eq!(
            sanitize_voice_response(code_only),
            "Я не могу озвучить программный код."
        );
        let long = "Первое короткое предложение. ".repeat(20);
        let out = sanitize_voice_response(&long);
        assert!(out.chars().count() <= MAX_VOICE_RESPONSE_CHARS && out.ends_with('.'));
    }
}
