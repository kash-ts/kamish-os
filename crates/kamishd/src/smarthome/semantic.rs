use serde::Serialize;
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize)]
pub struct DeviceCapabilities {
    pub power: bool,
    pub brightness: bool,
    pub color: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SemanticDeviceState {
    pub power: Option<bool>,
    pub brightness_pct: Option<u8>,
    pub color_mode: Option<String>,
    pub sensors: Value,
}

fn find_spec_item<'a>(schema: &'a Value, code: &str) -> Option<(Option<String>, &'a Value)> {
    // 1. Tuya Cloud specification format: { "functions": [...], "status": [...] }
    for section in ["functions", "status"] {
        if let Some(arr) = schema.get(section).and_then(|v| v.as_array()) {
            if let Some(item) = arr
                .iter()
                .find(|it| it.get("code").and_then(|v| v.as_str()) == Some(code))
            {
                let dp = item
                    .get("dp_id")
                    .and_then(|v| v.as_u64())
                    .map(|id| id.to_string());
                return Some((dp, item));
            }
        }
    }
    // 2. Canonical flat map format: { "<dp_id>": { "code": "...", "type": "...", ... } }
    if let Some(obj) = schema.as_object() {
        for (dp_id, item) in obj {
            if item.get("code").and_then(|v| v.as_str()) == Some(code) {
                return Some((Some(dp_id.clone()), item));
            }
        }
    }
    None
}

fn dp_id_from_found(found: &(Option<String>, &Value), default_id: &str) -> String {
    found.0.clone().unwrap_or_else(|| default_id.to_string())
}

pub fn device_type_label(category: &str) -> &'static str {
    match category {
        "light" => "Свет",
        "chandelier" => "Люстра",
        "led_strip" | "dd" | "dj" | "dc" => "Светодиодная лента",
        "switch" | "kg" => "Выключатель",
        "socket" | "cz" | "pc" => "Розетка",
        "sensor" | "wsdcg" | "pir" | "mcs" => "Датчик",
        "climate" | "wk" | "kt" => "Климат",
        "curtain" | "cl" => "Шторы",
        _ => "Другое",
    }
}

pub fn validate_russian_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Название не может быть пустым".into());
    }
    let has_letter = trimmed
        .chars()
        .any(|c| matches!(c, 'а'..='я' | 'А'..='Я' | 'ё' | 'Ё'));
    let all_valid = trimmed
        .chars()
        .all(|c| matches!(c, 'а'..='я' | 'А'..='Я' | 'ё' | 'Ё' | ' '));
    if !has_letter || !all_valid {
        return Err("Название должно содержать только русские буквы и пробелы".into());
    }
    Ok(trimmed.to_string())
}

pub fn infer_capabilities(schema: &Value, category: &str) -> DeviceCapabilities {
    let is_sensor = matches!(category, "sensor" | "wsdcg" | "mcs" | "pir");
    let has_bright = find_spec_item(schema, "bright_value_v2").is_some()
        || find_spec_item(schema, "bright_value").is_some()
        || matches!(
            category,
            "dj" | "dd" | "dc" | "fwd" | "light" | "chandelier" | "led_strip"
        );
    let has_color = find_spec_item(schema, "colour_data_v2").is_some()
        || find_spec_item(schema, "colour_data").is_some()
        || matches!(category, "dj" | "dd" | "dc" | "led_strip");
    DeviceCapabilities {
        power: !is_sensor,
        brightness: has_bright,
        color: has_color,
    }
}

pub fn build_brightness_dps(schema: &Value, power_dp: &str, percent: u8) -> Value {
    let pct = percent.clamp(1, 100) as u64;
    if let Some(found) = find_spec_item(schema, "bright_value_v2") {
        let dp = dp_id_from_found(&found, "22");
        let val = (10 + (pct * 990) / 100).min(1000);
        return json!({ power_dp: true, dp: val });
    }
    if let Some(found) = find_spec_item(schema, "bright_value") {
        let dp = dp_id_from_found(&found, "3");
        let val = (10 + (pct * 245) / 100).min(255);
        return json!({ power_dp: true, dp: val });
    }
    // Fallback for v3.5 LED strips when schema has not been synced yet
    let val = (10 + (pct * 990) / 100).min(1000);
    json!({ power_dp: true, "22": val })
}

pub fn parse_color_hsv(input: &str) -> Option<(u16, u16, u16)> {
    let s = input.trim().to_lowercase();
    if let Some(hex) = s.strip_prefix('#') {
        if hex.len() == 6 {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()? as f64 / 255.0;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()? as f64 / 255.0;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()? as f64 / 255.0;
            return Some(rgb_to_hsv_1000(r, g, b));
        }
    }

    match s.as_str() {
        "красный" | "red" => Some((0, 1000, 1000)),
        "оранжевый" | "orange" => Some((30, 1000, 1000)),
        "жёлтый" | "желтый" | "yellow" => Some((60, 1000, 1000)),
        "зелёный" | "зеленый" | "green" => Some((120, 1000, 1000)),
        "голубой" | "бирюзовый" | "cyan" => Some((185, 900, 1000)),
        "синий" | "blue" => Some((240, 1000, 1000)),
        "фиолетовый" | "пурпурный" | "purple" | "violet" => {
            Some((275, 1000, 1000))
        }
        "розовый" | "pink" | "magenta" => Some((320, 850, 1000)),
        "белый" | "холодный белый" | "white" => Some((0, 0, 1000)),
        "тёплый" | "теплый" | "тёплый белый" | "теплый белый" | "warm" => {
            Some((35, 350, 1000))
        }
        _ => None,
    }
}

fn rgb_to_hsv_1000(r: f64, g: f64, b: f64) -> (u16, u16, u16) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let h = if delta < 1e-6 {
        0.0
    } else if (max - r).abs() < 1e-6 {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() < 1e-6 {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };
    let s = if max < 1e-6 { 0.0 } else { delta / max };
    (
        (h.round() as u16).min(360),
        (s * 1000.0).round() as u16,
        (max * 1000.0).round() as u16,
    )
}

pub fn build_color_dps(schema: &Value, power_dp: &str, color: &str) -> Result<Value, String> {
    let (h, s, v) = parse_color_hsv(color)
        .ok_or_else(|| format!("Неизвестный цвет «{color}». Используйте название (красный, синий, тёплый...) или #RRGGBB"))?;

    if s == 0 && find_spec_item(schema, "work_mode").is_some() {
        let mode_dp = find_spec_item(schema, "work_mode")
            .map(|it| dp_id_from_found(&it, "21"))
            .unwrap_or_else(|| "21".to_string());
        return Ok(json!({ power_dp: true, mode_dp: "white" }));
    }

    let mode_dp = find_spec_item(schema, "work_mode")
        .map(|it| dp_id_from_found(&it, "21"))
        .unwrap_or_else(|| "21".to_string());

    if let Some(item) = find_spec_item(schema, "colour_data") {
        let dp = dp_id_from_found(&item, "5");
        let hex = format!("{h:04x}{s:04x}{v:04x}");
        return Ok(json!({ power_dp: true, mode_dp: "colour", dp: hex }));
    }

    let dp = find_spec_item(schema, "colour_data_v2")
        .map(|it| dp_id_from_found(&it, "24"))
        .unwrap_or_else(|| "24".to_string());
    let colour_json = serde_json::to_string(&json!({ "h": h, "s": s, "v": v })).unwrap();
    Ok(json!({ power_dp: true, mode_dp: "colour", dp: colour_json }))
}

pub fn extract_semantic_state(schema: &Value, power_dp: &str, dps: &Value) -> SemanticDeviceState {
    let power = dps.get(power_dp).and_then(|v| v.as_bool());
    let brightness_pct = dps
        .get("22")
        .and_then(|v| v.as_u64())
        .map(|v| ((v * 100) / 1000).clamp(1, 100) as u8)
        .or_else(|| {
            dps.get("3")
                .and_then(|v| v.as_u64())
                .map(|v| ((v * 100) / 255).clamp(1, 100) as u8)
        });
    let color_mode = dps
        .get("21")
        .and_then(|v| v.as_str())
        .map(ToString::to_string);

    // Map known sensor DP codes if present in schema
    let mut sensors = serde_json::Map::new();
    if let Some(arr) = schema.get("status").and_then(|v| v.as_array()) {
        for item in arr {
            let code = item.get("code").and_then(|v| v.as_str()).unwrap_or("");
            if let Some(dp_id) = item.get("dp_id").and_then(|v| v.as_u64()) {
                if let Some(val) = dps.get(dp_id.to_string()) {
                    sensors.insert(code.to_string(), val.clone());
                }
            }
        }
    }

    SemanticDeviceState {
        power,
        brightness_pct,
        color_mode,
        sensors: Value::Object(sensors),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_russian_colors_and_hex() {
        assert_eq!(parse_color_hsv("Красный"), Some((0, 1000, 1000)));
        assert_eq!(parse_color_hsv("#00ff00"), Some((120, 1000, 1000)));
        assert!(parse_color_hsv("неизвестный_цвет").is_none());
    }

    #[test]
    fn builds_brightness_and_color_dps_from_schema() {
        let schema = json!({
            "functions": [
                { "code": "switch_led", "dp_id": 20 },
                { "code": "work_mode", "dp_id": 21 },
                { "code": "bright_value_v2", "dp_id": 22 },
                { "code": "colour_data_v2", "dp_id": 24 }
            ]
        });
        let b = build_brightness_dps(&schema, "20", 50);
        assert_eq!(b["20"], true);
        assert_eq!(b["22"], 505);

        let c = build_color_dps(&schema, "20", "синий").unwrap();
        assert_eq!(c["20"], true);
        assert_eq!(c["21"], "colour");
        assert!(c["24"].as_str().unwrap().contains("\"h\":240"));
    }
}
