pub use crate::ai::local_parser_rules::*;

use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalReplyKind {
    Fixed(&'static str),
    VolumeSet,
    VolumeStepped { delta: i8 },
    AlarmCreated { time: String },
    PlaybackPaused,
    PlaybackResumed,
    PlaybackStopped,
    SmartScene,
    SmartRoomPower { room: String, on: bool },
    SmartDevicePower { device: String, on: bool },
    PlayMusic { query: String },
    PlayMusicOrDevice { target: String },
    DeviceStatus,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LocalParseOutcome {
    StopRingingAlarm,
    Mute(bool),
    DirectTool {
        tool: &'static str,
        args: Value,
        reply_kind: LocalReplyKind,
    },
    DeferredTool {
        tool: &'static str,
        args: Value,
        delay_secs: i64,
        description_ru: String,
    },
    SaveFact {
        category: String,
        fact_key: String,
        fact_value: String,
    },
    RecallMemory {
        query: String,
    },
}

fn direct(
    tool: &'static str,
    args: Value,
    reply_kind: LocalReplyKind,
) -> Option<LocalParseOutcome> {
    Some(LocalParseOutcome::DirectTool {
        tool,
        args,
        reply_kind,
    })
}

pub fn parse_local_intent(
    text: &str,
    current_volume: u8,
    alarm_ringing: bool,
) -> Option<LocalParseOutcome> {
    let low = normalize_command_text(text);
    if low.is_empty() || has_negation(&low) {
        return None;
    }
    if matches!(
        low.as_str(),
        "выключи будильник"
            | "отключи будильник"
            | "останови будильник"
            | "стоп будильник"
            | "убери будильник"
    ) || (alarm_ringing
        && matches!(
            low.as_str(),
            "стоп"
                | "хватит"
                | "выключи"
                | "отключи"
                | "замолчи"
                | "отбой"
                | "тихо"
                | "прекрати"
                | "остановись"
        ))
    {
        return Some(LocalParseOutcome::StopRingingAlarm);
    }
    if let Some(mem) = try_parse_memory_shortcut(text, &low) {
        return Some(mem);
    }
    if !text.contains('?') && !low.starts_with("напомни") {
        if let Some((cmd_part, delay_secs)) = split_deferred_command(&low) {
            if let Some(LocalParseOutcome::DirectTool { tool, args, .. }) =
                parse_direct_command(cmd_part, current_volume)
            {
                return Some(LocalParseOutcome::DeferredTool {
                    tool,
                    args,
                    delay_secs,
                    description_ru: cmd_part.to_string(),
                });
            }
        }
    }
    parse_direct_command(&low, current_volume)
}

fn try_parse_memory_shortcut(raw: &str, low: &str) -> Option<LocalParseOutcome> {
    for prefix in ["запомни, что ", "запомни что ", "запомни: ", "запомни "]
    {
        if let Some(fact) = low.strip_prefix(prefix).map(str::trim) {
            if fact.chars().count() >= 3 && !raw.contains('?') {
                let key = fact
                    .split_whitespace()
                    .take(5)
                    .collect::<Vec<_>>()
                    .join(" ");
                return Some(LocalParseOutcome::SaveFact {
                    category: "note".into(),
                    fact_key: key,
                    fact_value: fact.into(),
                });
            }
        }
    }
    if let Some(name) = low.strip_prefix("меня зовут ").map(str::trim) {
        if (1..=3).contains(&name.split_whitespace().count()) && !raw.contains('?') {
            return Some(LocalParseOutcome::SaveFact {
                category: "profile".into(),
                fact_key: "имя пользователя".into(),
                fact_value: name.into(),
            });
        }
    }
    if matches!(
        low,
        "что ты знаешь обо мне" | "что ты обо мне помнишь" | "что ты помнишь"
    ) {
        return Some(LocalParseOutcome::RecallMemory {
            query: String::new(),
        });
    }
    for prefix in ["помнишь ", "напомни что мы обсуждали ", "мы обсуждали "]
    {
        if let Some(q) = low.strip_prefix(prefix).map(str::trim) {
            if !q.is_empty() {
                return Some(LocalParseOutcome::RecallMemory { query: q.into() });
            }
        }
    }
    None
}

fn split_deferred_command(low: &str) -> Option<(&str, i64)> {
    let pos = low.rfind(" через ")?;
    let cmd = low[..pos].trim();
    let tail = low[pos + " через ".len()..].trim();
    if cmd.is_empty() || tail.is_empty() {
        return None;
    }
    Some((cmd, parse_delay_secs(tail)?))
}

fn parse_delay_secs(tail: &str) -> Option<i64> {
    let cleaned = tail.trim();
    if cleaned == "полчаса" {
        return Some(1800);
    }
    if matches!(cleaned, "час" | "один час") {
        return Some(3600);
    }
    if matches!(cleaned, "минуту" | "одну минуту") {
        return Some(60);
    }
    let parts: Vec<&str> = cleaned.split_whitespace().collect();
    if parts.len() != 2 {
        return None;
    }
    let num: i64 = parts[0].parse().ok()?;
    if num <= 0 {
        return None;
    }
    let mult = if parts[1].starts_with("сек") {
        1
    } else if parts[1].starts_with("мин") {
        60
    } else if parts[1] == "ч" || parts[1].starts_with("час") {
        3600
    } else {
        return None;
    };
    let total = num.saturating_mul(mult);
    (1..=86_400).contains(&total).then_some(total)
}

fn parse_direct_command(low_in: &str, current_volume: u8) -> Option<LocalParseOutcome> {
    if is_strict_stop_phrase(low_in) {
        return direct("stop_music", json!({}), LocalReplyKind::PlaybackStopped);
    }
    let mut low = low_in.to_string();
    if let Some(dev) = low
        .strip_suffix(" включи")
        .map(str::trim)
        .filter(|d| !d.is_empty() && !d.contains("включи"))
    {
        low = format!("включи {dev}");
    } else if let Some(dev) = low
        .strip_suffix(" выключи")
        .map(str::trim)
        .filter(|d| !d.is_empty() && !d.contains("выключи"))
    {
        low = format!("выключи {dev}");
    }

    if low.contains("громкост") || low.starts_with("звук ") {
        if let Some(num) = extract_first_number(&low) {
            return direct(
                "set_volume",
                json!({ "volume": num.min(100) as u8 }),
                LocalReplyKind::VolumeSet,
            );
        }
        if low.contains("тише") {
            return direct(
                "set_volume",
                json!({ "volume": current_volume.saturating_sub(15) }),
                LocalReplyKind::VolumeStepped { delta: -15 },
            );
        }
        if low.contains("громче") {
            return direct(
                "set_volume",
                json!({ "volume": current_volume.saturating_add(15).min(100) }),
                LocalReplyKind::VolumeStepped { delta: 15 },
            );
        }
    }
    if matches!(low.as_str(), "выключи звук" | "без звука" | "мут") {
        return Some(LocalParseOutcome::Mute(true));
    }
    if low == "включи звук" {
        return Some(LocalParseOutcome::Mute(false));
    }
    if low.contains("будильник")
        && (low.contains("поставь") || low.contains("создай") || low.contains("заведи"))
    {
        if let Some(hhmm) = extract_hh_mm(&low) {
            let rec = if low.contains("будням") {
                "weekdays"
            } else if low.contains("выходным") {
                "weekends"
            } else if low.contains("каждый день") {
                "daily"
            } else {
                "once"
            };
            return direct(
                "create_alarm",
                json!({ "time": hhmm, "recurrence": rec }),
                LocalReplyKind::AlarmCreated { time: hhmm },
            );
        }
    }
    if matches!(low.as_str(), "пауза" | "поставь на паузу" | "приостанови")
    {
        return direct("pause_music", json!({}), LocalReplyKind::PlaybackPaused);
    }
    if matches!(
        low.as_str(),
        "продолжи" | "продолжай" | "играй" | "возобнови"
    ) {
        return direct("resume_music", json!({}), LocalReplyKind::PlaybackResumed);
    }
    if let Some(rest) = strip_any(
        &low,
        &["активируй сценарий ", "запусти сценарий ", "сценарий "],
    ) {
        return direct(
            "activate_smart_scene",
            json!({ "scene": rest }),
            LocalReplyKind::SmartScene,
        );
    }
    if let Some(rest) = strip_any(&low, &["выключи ", "отключи "]) {
        if matches!(
            rest,
            "всё" | "все" | "все устройства" | "всё в доме" | "все в доме" | "весь свет"
        ) {
            return direct(
                "set_room_power",
                json!({ "room": "все", "on": false }),
                LocalReplyKind::SmartRoomPower {
                    room: "все".into(),
                    on: false,
                },
            );
        }
        if let Some(room) = strip_any(rest, &["всё в ", "все в ", "свет в "]) {
            return direct(
                "set_room_power",
                json!({ "room": room, "on": false }),
                LocalReplyKind::SmartRoomPower {
                    room: room.into(),
                    on: false,
                },
            );
        }
        return direct(
            "set_smart_device_power",
            json!({ "device": rest, "on": false }),
            LocalReplyKind::SmartDevicePower {
                device: rest.into(),
                on: false,
            },
        );
    }
    if let Some(rest) = strip_any(&low, &["включи ", "зажги "]) {
        if let Some(room) = strip_any(rest, &["всё в ", "все в "]) {
            return direct(
                "set_room_power",
                json!({ "room": room, "on": true }),
                LocalReplyKind::SmartRoomPower {
                    room: room.into(),
                    on: true,
                },
            );
        }
        if low.starts_with("зажги ") {
            return direct(
                "set_smart_device_power",
                json!({ "device": rest, "on": true }),
                LocalReplyKind::SmartDevicePower {
                    device: rest.into(),
                    on: true,
                },
            );
        }
    }
    if let Some(rest) = strip_any(
        &low,
        &["включи музыку ", "включи радио ", "поставь ", "включи "],
    ) {
        let explicit = low.starts_with("включи музыку ")
            || low.starts_with("включи радио ")
            || low.starts_with("поставь ");
        let (src, q) = extract_music_source_and_query(rest);
        let args = src.map_or_else(
            || json!({ "query": q }),
            |s| json!({ "query": q, "source": s }),
        );
        let kind = if explicit || src.is_some() {
            LocalReplyKind::PlayMusic { query: q }
        } else {
            LocalReplyKind::PlayMusicOrDevice { target: q }
        };
        return direct("play_music", args, kind);
    }
    if low.contains("статус")
        || low.contains("температур")
        || (low.contains("как дела") && low.contains("колонк"))
    {
        return direct("get_device_status", json!({}), LocalReplyKind::DeviceStatus);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_intent_negation_deferred_and_memory() {
        assert!(parse_local_intent("не ставь будильник на 07:00", 50, false).is_none());
        assert!(matches!(
            parse_local_intent("включи песню без тебя", 50, false),
            Some(LocalParseOutcome::DirectTool {
                tool: "play_music",
                ..
            })
        ));
        assert_eq!(
            parse_local_intent("выключи свет через 10 минут", 50, false),
            Some(LocalParseOutcome::DeferredTool {
                tool: "set_smart_device_power",
                args: json!({ "device": "свет", "on": false }),
                delay_secs: 600,
                description_ru: "выключи свет".into(),
            })
        );
        assert!(matches!(
            parse_local_intent("включи песню через тернии к звёздам", 50, false),
            Some(LocalParseOutcome::DirectTool {
                tool: "play_music",
                ..
            })
        ));
        assert!(matches!(
            parse_local_intent("запомни, что я люблю джаз", 50, false),
            Some(LocalParseOutcome::SaveFact { .. })
        ));
    }
}
