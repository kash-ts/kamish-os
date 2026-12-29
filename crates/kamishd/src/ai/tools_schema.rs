use serde_json::{json, Value};

/// Native GigaChat `functions` schema for all 22 speaker & smart-home tools.
pub fn gigachat_functions_schema() -> Value {
    json!([
        {
            "name": "create_alarm",
            "description": "Создать будильник на указанное время",
            "parameters": {
                "type": "object",
                "properties": {
                    "time": { "type": "string", "description": "Время в формате HH:MM" },
                    "recurrence": { "type": "string", "enum": ["once", "daily", "weekdays", "weekends"], "description": "Повторение" },
                    "label": { "type": "string", "description": "Подпись будильника" }
                },
                "required": ["time"]
            }
        },
        {
            "name": "delete_alarm",
            "description": "Удалить будильник по ID (только при явной просьбе пользователя удалить или отменить будильник)",
            "parameters": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "ID будильника" }
                },
                "required": ["id"]
            }
        },
        {
            "name": "list_alarms",
            "description": "Обязательно вызови перед ответом о будильниках: возвращает реальный список всех будильников (не выдумывай)",
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "snooze_alarm",
            "description": "Отложить сработавший будильник на несколько минут",
            "parameters": {
                "type": "object",
                "properties": {
                    "minutes": { "type": "integer", "description": "На сколько минут отложить (по умолчанию 5)" }
                }
            }
        },
        {
            "name": "create_reminder",
            "description": "Создать напоминание или таймер через указанное число минут",
            "parameters": {
                "type": "object",
                "properties": {
                    "text": { "type": "string", "description": "Текст напоминания" },
                    "minutes": { "type": "integer", "description": "Через сколько минут напомнить" }
                },
                "required": ["text"]
            }
        },
        {
            "name": "list_reminders",
            "description": "Обязательно вызови перед ответом о напоминаниях: возвращает реальный список активных напоминаний (не выдумывай)",
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "set_volume",
            "description": "Установить громкость колонки (0-100%)",
            "parameters": {
                "type": "object",
                "properties": {
                    "volume": { "type": "integer", "description": "Громкость от 0 до 100" }
                },
                "required": ["volume"]
            }
        },
        {
            "name": "play_music",
            "description": "Найти и включить музыку или радио по запросу",
            "parameters": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Исполнитель, трек или радиостанция" },
                    "source": { "type": "string", "enum": ["ytsearch", "ytmsearch", "ymsearch", "vksearch", "scsearch"], "description": "Источник поиска" }
                },
                "required": ["query"]
            }
        },
        {
            "name": "pause_music",
            "description": "Поставить воспроизведение музыки на паузу",
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "resume_music",
            "description": "Возобновить воспроизведение музыки",
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "stop_music",
            "description": "Остановить воспроизведение музыки",
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "search_music",
            "description": "Найти музыкальные треки без немедленного запуска",
            "parameters": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Поисковый запрос" },
                    "source": { "type": "string", "enum": ["ytsearch", "ytmsearch", "ymsearch", "vksearch", "scsearch"], "description": "Источник поиска" }
                },
                "required": ["query"]
            }
        },
        {
            "name": "get_current_track",
            "description": "Обязательно вызови перед ответом о текущей музыке: возвращает реально играющий трек и статус плеера (не выдумывай)",
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "get_device_status",
            "description": "Обязательно вызови перед ответом о состоянии колонки: возвращает реальную температуру CPU, память и аптайм (не выдумывай)",
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "list_smart_devices",
            "description": "Обязательно вызови перед перечислением устройств: возвращает реальный список устройств умного дома (не выдумывай)",
            "parameters": {
                "type": "object",
                "properties": {
                    "room": { "type": "string", "description": "Фильтр по комнате" }
                }
            }
        },
        {
            "name": "get_smart_device_state",
            "description": "Обязательно вызови перед ответом о состоянии устройства или датчика: возвращает актуальное состояние из шлюза (не выдумывай)",
            "parameters": {
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": "Название устройства" }
                },
                "required": ["device"]
            }
        },
        {
            "name": "set_smart_device_power",
            "description": "Включить или выключить конкретное устройство умного дома",
            "parameters": {
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": "Название устройства" },
                    "on": { "type": "boolean", "description": "true — включить, false — выключить" }
                },
                "required": ["device", "on"]
            }
        },
        {
            "name": "set_room_power",
            "description": "Включить или выключить все устройства в указанной комнате",
            "parameters": {
                "type": "object",
                "properties": {
                    "room": { "type": "string", "description": "Название комнаты" },
                    "on": { "type": "boolean", "description": "true — включить, false — выключить" }
                },
                "required": ["room", "on"]
            }
        },
        {
            "name": "set_smart_device_brightness",
            "description": "Установить яркость лампы или светильника (в процентах)",
            "parameters": {
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": "Название устройства" },
                    "percent": { "type": "integer", "description": "Яркость 0-100" }
                },
                "required": ["device", "percent"]
            }
        },
        {
            "name": "set_smart_device_color",
            "description": "Установить цвет подсветки устройства",
            "parameters": {
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": "Название устройства" },
                    "color": { "type": "string", "description": "Цвет (название или hex)" }
                },
                "required": ["device", "color"]
            }
        },
        {
            "name": "list_smart_scenes",
            "description": "Обязательно вызови перед перечислением сценариев: возвращает реальный список сценариев умного дома (не выдумывай)",
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "activate_smart_scene",
            "description": "Активировать сценарий умного дома",
            "parameters": {
                "type": "object",
                "properties": {
                    "scene": { "type": "string", "description": "Название сценария" }
                },
                "required": ["scene"]
            }
        }
    ])
}

/// OpenAI-compatible `tools` schema derived from the single 22-tool registry.
pub fn openai_tools_schema() -> Value {
    let fns = gigachat_functions_schema();
    let wrapped: Vec<Value> = fns
        .as_array()
        .map(|arr| {
            arr.iter()
                .map(|f| {
                    json!({
                        "type": "function",
                        "function": f
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Value::Array(wrapped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemas_contain_strictly_22_tools() {
        let giga = gigachat_functions_schema();
        let garr = giga.as_array().expect("functions schema must be array");
        assert_eq!(garr.len(), 22);
        for item in garr {
            assert!(item.get("name").and_then(|v| v.as_str()).is_some());
            assert!(item.get("description").and_then(|v| v.as_str()).is_some());
            assert_eq!(
                item.pointer("/parameters/type").and_then(|v| v.as_str()),
                Some("object")
            );
        }

        let oai = openai_tools_schema();
        let oarr = oai.as_array().expect("openai tools schema must be array");
        assert_eq!(oarr.len(), 22);
        for item in oarr {
            assert_eq!(item.get("type").and_then(|v| v.as_str()), Some("function"));
            assert!(item
                .pointer("/function/name")
                .and_then(|v| v.as_str())
                .is_some());
        }
    }
}
