use crate::ai::local_parser::{has_negation, normalize_command_text};
use crate::ai::tools::{execute_tool_with_deps, ToolDeps};
use crate::ai::ToolCallRecord;
use crate::AppState;
use chrono::NaiveTime;
use serde_json::{json, Value};

const DANGEROUS_DEVICE_MARKERS: &[&str] = &[
    "ворот",
    "гараж",
    "замок",
    "замк",
    "двер",
    "калитк",
    "шлагбаум",
    "домофон",
    "сигнализац",
    "gate",
    "garage",
    "lock",
    "door",
];

const HEATING_APPLIANCE_MARKERS: &[&str] = &[
    "плит",
    "духов",
    "котёл",
    "котел",
    "обогрев",
    "утюг",
    "heater",
    "oven",
    "stove",
];

const ACTION_VERBS: &[&str] = &[
    "включ",
    "выключ",
    "отключ",
    "откр",
    "закр",
    "разблок",
    "заблок",
    "запр",
    "отомк",
    "постав",
    "установ",
    "сдела",
    "активир",
    "запуст",
    "измен",
    "поменя",
    "open",
    "close",
    "lock",
    "unlock",
    "turn",
];

const STATUS_QUESTION_MARKERS: &[&str] = &[
    "горит ли",
    "включен ли",
    "включён ли",
    "выключен ли",
    "работает ли",
    "открыт ли",
    "открыта ли",
    "закрыт ли",
    "закрыта ли",
    "какой статус",
    "какое состояние",
    "какая температур",
    "что со свет",
    "проверь ",
    "посмотри ",
    "узнай ",
];

pub fn is_dangerous_device_target(target: &str) -> bool {
    let low = target.trim().to_lowercase();
    DANGEROUS_DEVICE_MARKERS.iter().any(|m| low.contains(m))
}

pub fn is_heating_appliance_target(target: &str) -> bool {
    let low = target.trim().to_lowercase();
    HEATING_APPLIANCE_MARKERS.iter().any(|m| low.contains(m))
}

fn has_action_verb(low_prompt: &str) -> bool {
    ACTION_VERBS.iter().any(|v| low_prompt.contains(v))
}

fn is_pure_status_query(raw_prompt: &str, low_prompt: &str) -> bool {
    if has_action_verb(low_prompt) {
        return false;
    }
    raw_prompt.contains('?')
        || STATUS_QUESTION_MARKERS
            .iter()
            .any(|m| low_prompt.contains(m))
}

fn has_delete_alarm_intent(low_prompt: &str) -> bool {
    let delete_verb = [
        "удал",
        "убер",
        "убрат",
        "отмен",
        "сотр",
        "стерет",
        "сброс",
        "выключ",
        "отключ",
        "delete",
        "remove",
        "cancel",
    ]
    .iter()
    .any(|v| low_prompt.contains(v));
    let alarm_word = low_prompt.contains("будильник") || low_prompt.contains("alarm");
    delete_verb && alarm_word
}

fn has_bulk_room_intent(low_prompt: &str) -> bool {
    [
        "все",
        "всё",
        "весь",
        "всю",
        "везде",
        "всюду",
        "дом",
        "квартир",
        "all",
        "everything",
    ]
    .iter()
    .any(|w| low_prompt.contains(w))
}

fn prompt_mentions_target(low_prompt: &str, target: &str) -> bool {
    let low_target = target.trim().to_lowercase();
    if low_target.is_empty() {
        return false;
    }
    if low_prompt.contains(&low_target) {
        return true;
    }
    let prompt_words: Vec<&str> = low_prompt
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3)
        .collect();
    low_target
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3)
        .any(|tw| {
            let t_stem: String = tw.chars().take(4).collect();
            prompt_words.iter().any(|pw| {
                let p_stem: String = pw.chars().take(4).collect();
                !t_stem.is_empty() && t_stem == p_stem
            })
        })
}

/// Validate an LLM-invoked tool call against the user's real transcript before execution.
pub fn validate_tool_call(
    tool_name: &str,
    mut args: Value,
    user_prompt: &str,
    _state: Option<&AppState>,
) -> Result<Value, String> {
    let low = normalize_command_text(user_prompt);
    let negated = has_negation(user_prompt);

    match tool_name {
        "delete_alarm" => {
            if !has_delete_alarm_intent(&low) || negated {
                return Err("Удаление будильника требует явной просьбы в запросе.".into());
            }
        }
        "create_alarm" => {
            if negated {
                return Err("Запрос содержит отрицание на создание будильника.".into());
            }
            let time = args
                .get("time")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            if NaiveTime::parse_from_str(time, "%H:%M").is_err() {
                return Err("Время будильника должно быть в формате HH:MM.".into());
            }
        }
        "create_reminder" => {
            if negated {
                return Err("Запрос содержит отрицание на создание напоминания.".into());
            }
            let text = args
                .get("text")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            if text.is_empty() {
                return Err("Текст напоминания не может быть пустым.".into());
            }
        }
        "set_volume" => {
            if negated {
                return Err("Запрос содержит отрицание на изменение громкости.".into());
            }
            if let Some(obj) = args.as_object_mut() {
                let v = obj.get("volume").and_then(|x| x.as_i64()).unwrap_or(50);
                obj.insert("volume".into(), json!(v.clamp(0, 100)));
            }
        }
        "set_room_power" => {
            if negated || is_pure_status_query(user_prompt, &low) {
                return Err("Команда управления комнатой отклонена валидатором.".into());
            }
            let room = args
                .get("room")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            let room_low = room.to_lowercase();
            if matches!(room_low.as_str(), "все" | "всё" | "дом" | "везде" | "all")
                && !has_bulk_room_intent(&low)
            {
                return Err(
                    "Массовое управление всеми устройствами требует явного указания в запросе."
                        .into(),
                );
            }
        }
        "set_smart_device_power"
        | "control_smart_device"
        | "set_smart_device_brightness"
        | "set_smart_device_color" => {
            if negated || is_pure_status_query(user_prompt, &low) {
                return Err("Команда управления устройством отклонена валидатором.".into());
            }
            let dev = args
                .get("device")
                .or_else(|| args.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if is_dangerous_device_target(dev)
                && (!has_action_verb(&low) || !prompt_mentions_target(&low, dev))
            {
                return Err(
                    "Управление устройством безопасности требует явного глагола действия и названия устройства."
                        .into(),
                );
            }
            if tool_name == "set_smart_device_brightness" {
                if let Some(obj) = args.as_object_mut() {
                    let pct = obj.get("percent").and_then(|x| x.as_i64()).unwrap_or(50);
                    obj.insert("percent".into(), json!(pct.clamp(0, 100)));
                }
            }
        }
        "activate_smart_scene" => {
            if negated || is_pure_status_query(user_prompt, &low) {
                return Err("Активация сценария отклонена валидатором.".into());
            }
        }
        _ => {}
    }

    Ok(args)
}

/// Validate an LLM tool call against the user transcript, then execute it if allowed.
pub async fn execute_tool_validated_with_deps(
    name: &str,
    args: Value,
    user_prompt: &str,
    deps: &ToolDeps,
    state: Option<&AppState>,
) -> ToolCallRecord {
    match validate_tool_call(name, args, user_prompt, state) {
        Ok(valid_args) => execute_tool_with_deps(name, valid_args, deps).await,
        Err(reason) => ToolCallRecord {
            tool: name.to_string(),
            success: false,
            result: json!({
                "error": reason,
                "blocked_by_validator": true
            }),
        },
    }
}

pub async fn execute_tool_validated(
    name: &str,
    args: Value,
    user_prompt: &str,
    state: &AppState,
) -> ToolCallRecord {
    execute_tool_validated_with_deps(
        name,
        args,
        user_prompt,
        &ToolDeps::from_state(state),
        Some(state),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_hallucinated_delete_and_bulk_room_power() {
        assert!(validate_tool_call(
            "delete_alarm",
            json!({ "id": "a1" }),
            "поставь будильник на семь утра",
            None,
        )
        .is_err());

        assert!(validate_tool_call(
            "delete_alarm",
            json!({ "id": "a1" }),
            "удали будильник на семь",
            None,
        )
        .is_ok());

        assert!(validate_tool_call(
            "set_room_power",
            json!({ "room": "все", "on": false }),
            "выключи свет в спальне",
            None,
        )
        .is_err());

        assert!(validate_tool_call(
            "set_room_power",
            json!({ "room": "все", "on": false }),
            "выключи всё в доме",
            None,
        )
        .is_ok());
    }

    #[test]
    fn blocks_negations_status_questions_and_unconfirmed_locks() {
        assert!(validate_tool_call(
            "set_smart_device_power",
            json!({ "device": "люстра", "on": false }),
            "не выключай люстру",
            None,
        )
        .is_err());

        assert!(validate_tool_call(
            "set_smart_device_power",
            json!({ "device": "люстра", "on": true }),
            "горит ли люстра в гостиной?",
            None,
        )
        .is_err());

        assert!(validate_tool_call(
            "set_smart_device_power",
            json!({ "device": "входной замок", "on": true }),
            "привет, как дела",
            None,
        )
        .is_err());

        assert!(validate_tool_call(
            "set_smart_device_power",
            json!({ "device": "входной замок", "on": true }),
            "открой входной замок",
            None,
        )
        .is_ok());

        let clamped = validate_tool_call(
            "set_volume",
            json!({ "volume": 250 }),
            "сделай громкость сто",
            None,
        )
        .unwrap();
        assert_eq!(clamped["volume"], 100);
    }
}
