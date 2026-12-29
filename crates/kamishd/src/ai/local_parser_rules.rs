const FILLERS: &[&str] = &[
    "э-э,",
    "э-э",
    "ээ,",
    "ээ",
    "эм,",
    "ну,",
    "ну",
    "эй,",
    "эй",
    "слушай,",
    "слушай",
    "короче,",
    "короче",
    "так,",
    "пожалуйста,",
    "пожалуйста",
];

const COMMAND_VERBS: &[&str] = &[
    "надо",
    "нужно",
    "стоит",
    "хочу",
    "буду",
    "могу",
    "включай",
    "включи",
    "включать",
    "включить",
    "выключай",
    "выключи",
    "выключать",
    "выключить",
    "отключай",
    "отключи",
    "отключить",
    "открывай",
    "открой",
    "открывать",
    "закрывай",
    "закрой",
    "закрывать",
    "отменяй",
    "отменить",
    "отменять",
    "ставь",
    "поставь",
    "ставить",
    "поставить",
    "заводи",
    "заведи",
    "завести",
    "создавай",
    "создай",
    "создать",
    "делай",
    "сделай",
    "делать",
    "сделать",
    "меняй",
    "убирай",
    "убери",
    "убрать",
    "удаляй",
    "удали",
    "удалить",
    "активируй",
    "активировать",
    "запускай",
    "запусти",
    "запустить",
    "играй",
    "продолжай",
    "останавливай",
    "останови",
    "приостанови",
    "напомни",
    "запомни",
];

pub fn clean_asr_artifacts(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(pos) = trimmed.rfind(['.', ',', '!', '?']) {
        let tail = trimmed[pos + 1..].trim();
        let tail_chars = tail.chars().count();
        if (tail_chars == 1 || tail_chars == 2) && tail.chars().all(|c| c.is_alphabetic()) {
            let head = trimmed[..pos].trim_end_matches(['.', '!', '?', ',', ';', ':', ' ']);
            if !head.is_empty() {
                return head.to_string();
            }
        }
    }
    trimmed.to_string()
}

pub fn normalize_command_text(raw: &str) -> String {
    let mut low = clean_asr_artifacts(raw)
        .to_lowercase()
        .trim_end_matches(['.', '!', '?', ',', ';', ':'])
        .trim()
        .to_string();
    loop {
        let mut stripped = false;
        for filler in FILLERS {
            if let Some(rest) = low.strip_prefix(filler) {
                if rest.is_empty() || rest.starts_with(char::is_whitespace) || filler.ends_with(',')
                {
                    low = rest.trim().to_string();
                    stripped = true;
                    break;
                }
            }
        }
        if !stripped {
            break;
        }
    }
    low.strip_suffix(" пожалуйста")
        .map(str::trim)
        .unwrap_or(&low)
        .to_string()
}

pub(crate) fn word_tokens(low: &str) -> Vec<&str> {
    low.split_whitespace()
        .map(|t| t.trim_matches(|c: char| !c.is_alphanumeric() && c != '-'))
        .filter(|t| !t.is_empty())
        .collect()
}

/// Verb-windowed negation detector: rejects negated commands while leaving music titles
/// like `"включи песню без тебя"` or `"поставь не для меня"` intact.
pub fn has_negation(text: &str) -> bool {
    let low = normalize_command_text(text);
    let tokens = word_tokens(&low);
    if tokens.is_empty() {
        return false;
    }
    let is_neg = |t: &str| {
        matches!(
            t,
            "не" | "нельзя" | "перестань" | "перестаньте" | "отмени" | "отмените"
        )
    };
    if is_neg(tokens[0]) {
        return true;
    }
    tokens
        .windows(2)
        .any(|w| is_neg(w[0]) && COMMAND_VERBS.contains(&w[1]))
}

/// Strict word-boundary stop-phrase matcher rejecting compound words and music queries.
pub fn is_strict_stop_phrase(text: &str) -> bool {
    let low = normalize_command_text(text);
    let tokens = word_tokens(&low);
    match tokens.as_slice() {
        [s] => matches!(
            *s,
            "стоп"
                | "хватит"
                | "замолчи"
                | "отбой"
                | "тихо"
                | "прекрати"
                | "остановись"
                | "молчи"
                | "довольно"
        ),
        [a, b] => matches!(
            (*a, *b),
            ("стоп", "говорить")
                | ("хватит", "говорить")
                | ("хватит", "болтать")
                | ("прекрати", "говорить")
                | ("перестань", "говорить")
                | ("выключи", "музыку")
                | ("останови", "музыку")
                | ("останови", "воспроизведение")
        ),
        _ => false,
    }
}

pub(crate) fn strip_any<'a>(s: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    prefixes
        .iter()
        .find_map(|p| s.strip_prefix(p).map(str::trim).filter(|t| !t.is_empty()))
}

pub(crate) fn extract_first_number(s: &str) -> Option<u32> {
    s.split(|c: char| !c.is_ascii_digit())
        .find(|t| !t.is_empty())
        .and_then(|t| t.parse().ok())
}

pub(crate) fn extract_hh_mm(s: &str) -> Option<String> {
    s.split_whitespace().find_map(|tok| {
        let clean = tok.trim_matches(|c: char| !c.is_ascii_digit() && c != ':');
        let (h, m) = clean.split_once(':')?;
        let (hh, mm): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
        (hh < 24 && mm < 60).then(|| format!("{hh:02}:{mm:02}"))
    })
}

pub fn extract_music_source_and_query(raw: &str) -> (Option<&'static str>, String) {
    const SUFFIXES: &[(&str, &str)] = &[
        ("в яндекс музыке", "ymsearch"),
        ("на яндекс музыке", "ymsearch"),
        ("с яндекс музыки", "ymsearch"),
        ("яндекс музыка", "ymsearch"),
        ("в вк музыке", "vksearch"),
        ("на вк музыке", "vksearch"),
        ("в vk музыке", "vksearch"),
        ("в вконтакте", "vksearch"),
        ("во вконтакте", "vksearch"),
        ("вконтакте", "vksearch"),
        ("в вк", "vksearch"),
        ("в vk", "vksearch"),
        ("на саундклауде", "scsearch"),
        ("в саундклауде", "scsearch"),
        ("в саундклауд", "scsearch"),
        ("на soundcloud", "scsearch"),
        ("в soundcloud", "scsearch"),
        ("на ютуб музыке", "ytmsearch"),
        ("в ютуб музыке", "ytmsearch"),
        ("на youtube music", "ytmsearch"),
        ("в youtube music", "ytmsearch"),
        ("на ютубе", "ytsearch"),
        ("в ютубе", "ytsearch"),
        ("на youtube", "ytsearch"),
        ("в youtube", "ytsearch"),
    ];
    let trimmed = raw.trim();
    for &(suffix, source) in SUFFIXES {
        if let Some(prefix) = trimmed.strip_suffix(suffix) {
            let q = prefix.trim().trim_end_matches(',').trim();
            if !q.is_empty() {
                return (Some(source), q.to_string());
            }
        }
    }
    (None, trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_asr_artifacts_keeps_decimals() {
        assert_eq!(clean_asr_artifacts("выключи свет.ы"), "выключи свет");
        assert_eq!(clean_asr_artifacts("включи лампу. а"), "включи лампу");
        assert_eq!(clean_asr_artifacts("температура 23.5"), "температура 23.5");
    }

    #[test]
    fn negation_inflections_fillers_and_stop_phrases() {
        assert!(has_negation("не выключай свет"));
        assert!(has_negation("без звука не надо"));
        assert!(has_negation("пожалуйста, не открывай входной замок"));
        assert!(has_negation("входной замок не открывай"));
        assert!(has_negation("пожалуйста, не отменяй будильник"));
        assert!(has_negation("будильник не отменяй"));
        assert!(!has_negation("включи песню без тебя"));
        assert!(!has_negation("поставь не для меня"));
        for bad in [
            "остановка",
            "тихоня",
            "стоп-кран",
            "автостоп",
            "включи стоп кран",
            "поставь тихо в лесу",
            "хватит ли",
        ] {
            assert!(!is_strict_stop_phrase(bad), "false stop: {bad}");
        }
        assert!(is_strict_stop_phrase("стоп") && is_strict_stop_phrase("выключи музыку"));
    }
}
