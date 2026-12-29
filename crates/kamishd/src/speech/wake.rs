const WAKE_WORDS: &[(&str, &str)] = &[
    ("камыш", "камыш"),
    ("камыж", "камыш"),
    ("комыш", "камыш"),
    ("камуш", "камыш"),
    ("комош", "камыш"),
    ("тамыш", "камыш"),
    ("тамыж", "камыш"),
];

/// Short greeting/attention words allowed directly before the wake word.
const WAKE_LEAD_IN_WORDS: &[&str] = &["эй", "хей", "окей", "ок", "слушай", "привет", "ну", "алло"];

/// Valid Russian case / vocative / ASR inflectional endings for the wake-word stem.
/// Rejects derivational/compound suffixes like `-овый`, `-овка`, `-евка`, `-ник`, `-ин`, `-ев`.
const VALID_WAKE_SUFFIXES: &[&str] = &[
    "", "а", "у", "е", "и", "ы", "ом", "ем", "ём", "ей", "ам", "ами", "ах",
];

const TOPIC_PREPOSITIONS: &[&str] = &[
    "на",
    "у",
    "в",
    "во",
    "под",
    "над",
    "возле",
    "около",
    "вдоль",
    "среди",
    "между",
    "из",
    "от",
    "про",
    "о",
    "об",
    "за",
];

const NATURE_VERBS_OR_COPULA: &[&str] = &[
    "растет",
    "растёт",
    "растут",
    "рос",
    "росла",
    "росли",
    "шумит",
    "шумят",
    "шелестит",
    "шелестят",
    "колышется",
    "колышатся",
    "качается",
    "качаются",
    "зеленеет",
    "зеленеют",
    "цветет",
    "цветёт",
    "цветут",
    "сохнет",
    "сохнут",
    "торчит",
    "торчат",
    "стоит",
    "стоят",
    "это",
];

const COMMAND_OR_QUERY_WORDS: &[&str] = &[
    "включи",
    "выключи",
    "поставь",
    "установи",
    "сделай",
    "добавь",
    "убавь",
    "прибавь",
    "открой",
    "закрой",
    "запусти",
    "останови",
    "переключи",
    "найди",
    "сыграй",
    "скажи",
    "подскажи",
    "расскажи",
    "напомни",
    "удали",
    "убери",
    "отмени",
    "проверь",
    "покажи",
    "приглуши",
    "погромче",
    "потише",
    "привет",
    "здравствуй",
    "помоги",
    "запомни",
    "переведи",
    "посчитай",
    "сколько",
    "какая",
    "какой",
    "какие",
    "что",
    "где",
    "когда",
    "почему",
    "зачем",
    "кто",
    "как",
];

pub fn extract_wake_command(transcript: &str) -> Option<(&'static str, &str)> {
    let trimmed = transcript.trim_start_matches(|c: char| !c.is_alphanumeric());
    let low = trimmed.to_lowercase();

    // Candidate start offsets (in `trimmed`): phrase start, or right after a single lead-in word.
    let mut candidates = vec![0usize];
    for &lead in WAKE_LEAD_IN_WORDS {
        if let Some(rest) = low.strip_prefix(lead) {
            if let Some(first_sep) = rest.chars().next() {
                if !first_sep.is_alphanumeric() {
                    let after_lead = rest.trim_start_matches(|c: char| !c.is_alphanumeric());
                    let offset = low.len() - after_lead.len();
                    if offset < trimmed.len() {
                        candidates.push(offset);
                    }
                    break;
                }
            }
        }
    }

    for start in candidates {
        let slice_low = &low[start..];
        for &(alias, canonical) in WAKE_WORDS {
            if slice_low.starts_with(alias) {
                let mut end = start + alias.len();
                while end < trimmed.len() {
                    let ch = trimmed[end..].chars().next().unwrap();
                    if ch.is_alphanumeric() {
                        end += ch.len_utf8();
                    } else {
                        break;
                    }
                }
                if trimmed[end..].starts_with('-') {
                    continue;
                }
                let suffix = &low[start + alias.len()..end];
                if !VALID_WAKE_SUFFIXES.contains(&suffix) {
                    continue;
                }

                let mut after = trimmed[end..].trim_start_matches(|c: char| !c.is_alphanumeric());
                // If the user repeated the wakeword in the same utterance
                // (e.g. "Камыш, включи свет. Камыш, свет включи"),
                // keep only the first command segment before the next standalone wakeword.
                let after_low = after.to_lowercase();
                let mut cut_at: Option<usize> = None;
                for &(next_alias, _) in WAKE_WORDS {
                    for (next_pos, _) in after_low.match_indices(next_alias) {
                        if next_pos == 0 {
                            continue;
                        }
                        let prev_ok = after_low[..next_pos]
                            .chars()
                            .next_back()
                            .is_some_and(|c| !c.is_alphanumeric());
                        if prev_ok {
                            cut_at = Some(cut_at.map_or(next_pos, |cur| cur.min(next_pos)));
                            break;
                        }
                    }
                }
                if let Some(cut) = cut_at {
                    after = &after[..cut];
                }
                let after = after
                    .trim_end_matches(['.', '!', '?', ',', ';', ':', ' '])
                    .trim();
                if is_nature_or_topic_continuation(after) {
                    continue;
                }
                return Some((canonical, after));
            }
        }
    }
    None
}

fn is_nature_or_topic_continuation(after: &str) -> bool {
    if after.is_empty() {
        return false;
    }
    let low = after.to_lowercase();
    let tokens: Vec<&str> = low
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let Some(&first) = tokens.first() else {
        return false;
    };
    if NATURE_VERBS_OR_COPULA.contains(&first) {
        return true;
    }
    if TOPIC_PREPOSITIONS.contains(&first) {
        let has_command_or_query =
            after.contains('?') || tokens.iter().any(|t| COMMAND_OR_QUERY_WORDS.contains(t));
        if !has_command_or_query {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_wake_word_and_command() {
        let (w, cmd) = extract_wake_command("Эй камыш, поставь будильник на 07:30").unwrap();
        assert_eq!(w, "камыш");
        assert_eq!(cmd, "поставь будильник на 07:30");

        let (w2, cmd2) = extract_wake_command("тамыш привет").unwrap();
        assert_eq!(w2, "камыш");
        assert_eq!(cmd2, "привет");

        let (w3, cmd3) = extract_wake_command("камыши я здесь").unwrap();
        assert_eq!(w3, "камыш");
        assert_eq!(cmd3, "я здесь");

        let (w4, cmd4) = extract_wake_command("Камыш, включи свет. Камыш, свет включи").unwrap();
        assert_eq!(w4, "камыш");
        assert_eq!(cmd4, "включи свет");

        let (w5, cmd5) = extract_wake_command("слушай, комыш, какая погода").unwrap();
        assert_eq!(w5, "камыш");
        assert_eq!(cmd5, "какая погода");

        let (w6, cmd6) = extract_wake_command("Камыш, на кухне включи свет").unwrap();
        assert_eq!(w6, "камыш");
        assert_eq!(cmd6, "на кухне включи свет");
    }

    #[test]
    fn rejects_false_positives_derivatives_and_nature_idioms() {
        for noise in [
            "думаешь как меня слышно",
            "что ты думаешь о погоде",
            "там же написано отлично",
            "тамж отлично",
            "тамы ж отлично",
            "помышляют о новом проекте",
            "помыш отлично",
            "памыш отлично",
            "а мышь побежала под диван",
            "амыш привет",
            "мамыш привет",
            "канюшить хватит",
            "смотри какой красивый камыш на озере",
            "смотри какой красивый камыш",
            "салют привет",
            "алиса привет",
            "камышовый кот сидит на диване",
            "камышовка поет в саду",
            "камышевка прилетела",
            "камышник вырос у воды",
            "камышин красивый город",
            "тамышев сказал правду",
            "камыш на болоте",
            "камыш у озера",
            "про камыш",
            "о камыше",
            "там камыши растут",
            "камыши растут у берега",
            "камыш-трава зеленая",
        ] {
            assert!(
                extract_wake_command(noise).is_none(),
                "false positive for: {noise}"
            );
        }
    }
}
