use kamishd::ai::chunking::SmartSentenceChunker;
use kamishd::ai::local_parser::{
    has_negation, is_strict_stop_phrase, parse_local_intent, LocalParseOutcome,
};
use kamishd::speech::{extract_wake_command, SentenceBuffer};
use serde_json::json;

#[test]
fn offline_parser_handles_negations_vs_music_titles_stop_phrases_and_deferred_commands() {
    // Negated commands are rejected locally
    for negated in [
        "не выключай свет",
        "не ставь будильник на 07:00",
        "не включай музыку",
        "без звука не надо",
        "отмени будильник",
        "перестань играть музыку",
    ] {
        assert!(has_negation(negated), "expected negation for: {negated}");
        assert!(
            parse_local_intent(negated, 50, false).is_none(),
            "negated command should not trigger local action: {negated}"
        );
    }

    // Music titles containing negation-like words ("без", "не") still trigger play_music
    for (prompt, expected_query) in [
        ("включи песню без тебя", "песню без тебя"),
        ("поставь не для меня", "не для меня"),
    ] {
        assert!(!has_negation(prompt), "false negation for: {prompt}");
        match parse_local_intent(prompt, 50, false) {
            Some(LocalParseOutcome::DirectTool { tool, args, .. }) => {
                assert_eq!(tool, "play_music");
                assert_eq!(args["query"], expected_query);
            }
            other => panic!("expected play_music for {prompt}, got {other:?}"),
        }
    }

    // Strict stop phrases accept true stop commands
    for valid_stop in ["стоп", "хватит", "замолчи", "тихо", "выключи музыку"]
    {
        assert!(
            is_strict_stop_phrase(valid_stop),
            "expected strict stop for: {valid_stop}"
        );
        assert!(matches!(
            parse_local_intent(valid_stop, 50, false),
            Some(LocalParseOutcome::DirectTool {
                tool: "stop_music",
                ..
            })
        ));
    }

    // Strict stop phrases reject compound words and music queries
    for non_stop in [
        "остановка",
        "тихоня",
        "стоп-кран",
        "автостоп",
        "тихоокеанский",
        "включи стоп кран",
        "поставь тихо в лесу",
        "найди песню хватит",
    ] {
        assert!(
            !is_strict_stop_phrase(non_stop),
            "false positive strict stop for: {non_stop}"
        );
    }
    assert!(matches!(
        parse_local_intent("включи стоп кран", 50, false),
        Some(LocalParseOutcome::DirectTool {
            tool: "play_music",
            ..
        })
    ));
    assert!(matches!(
        parse_local_intent("поставь тихо в лесу", 50, false),
        Some(LocalParseOutcome::DirectTool {
            tool: "play_music",
            ..
        })
    ));

    // Deferred command parsing vs song title containing "через"
    assert_eq!(
        parse_local_intent("выключи свет через 10 минут", 50, false),
        Some(LocalParseOutcome::DeferredTool {
            tool: "set_smart_device_power",
            args: json!({ "device": "свет", "on": false }),
            delay_secs: 600,
            description_ru: "выключи свет".into(),
        })
    );
    match parse_local_intent("включи песню через тернии к звёздам", 50, false)
    {
        Some(LocalParseOutcome::DirectTool { tool, args, .. }) => {
            assert_eq!(tool, "play_music");
            assert_eq!(args["query"], "песню через тернии к звёздам");
        }
        other => panic!("expected play_music for song with 'через', got {other:?}"),
    }
}

#[test]
fn wake_word_accepts_valid_commands_and_rejects_derivatives_and_nature_idioms() {
    let positive = [
        (
            "Эй камыш, поставь будильник на 07:30",
            "поставь будильник на 07:30",
        ),
        ("тамыш привет", "привет"),
        ("камыши я здесь", "я здесь"),
        ("Камыш, включи свет. Камыш, свет включи", "включи свет"),
        ("слушай, комыш, какая погода", "какая погода"),
        ("Камыш, на кухне включи свет", "на кухне включи свет"),
    ];
    for (transcript, expected_cmd) in positive {
        let (wake, cmd) = extract_wake_command(transcript)
            .unwrap_or_else(|| panic!("expected wake match for: {transcript}"));
        assert_eq!(wake, "камыш");
        assert_eq!(cmd, expected_cmd);
    }

    let false_positives = [
        // Derivatives / compounds
        "камышовый кот",
        "камышовка поет утром",
        "камышник растет у реки",
        "камышин красивый город",
        "тамышев сказал правду",
        "камыш-трава колышется",
        // Nature idioms / topics
        "камыш на болоте",
        "камыш у озера",
        "смотри какой красивый камыш",
        "про камыш",
        "о камыше",
        "там камыши растут",
    ];
    for noise in false_positives {
        assert!(
            extract_wake_command(noise).is_none(),
            "unexpected wake match for: {noise}"
        );
    }
}

#[test]
fn smart_sentence_chunker_and_sentence_buffer_handle_abbreviations_quotes_and_safety_valve() {
    // 1. Abbreviations, initials, decimals
    let mut chunker = SmartSentenceChunker::new();
    let sample = "Магазин на ул. Тверской в г. Москве продаёт 23.5 кг и т.д. за 500 руб. и А. С. Пушкин там бывал! А теперь дальше";
    let chunks = chunker.push(sample);
    assert_eq!(
        chunks,
        vec![
            "Магазин на ул. Тверской в г. Москве продаёт 23.5 кг и т.д. за 500 руб. и А. С. Пушкин там бывал!"
        ]
    );
    assert_eq!(chunker.flush().as_deref(), Some("А теперь дальше"));

    // 2. Balanced quotes stay together via SentenceBuffer
    let mut sb = SentenceBuffer::new();
    let quoted = sb.push("Диктор произнёс: «Привет! Как дела?» А затем продолжил");
    assert_eq!(quoted, vec!["Диктор произнёс: «Привет! Как дела?»"]);
    assert_eq!(sb.flush().as_deref(), Some("А затем продолжил"));

    // 3. Short fragments merge instead of firing tiny clips
    let mut short_sb = SentenceBuffer::new();
    assert!(short_sb.push("Привет! ").is_empty());
    assert!(short_sb.push("Как дела?").is_empty());
    assert_eq!(short_sb.flush().as_deref(), Some("Привет! Как дела?"));

    // 4. Unclosed-delimiter safety valve (~180 chars) prevents infinite buffering
    let mut valve_sb = SentenceBuffer::new();
    let long_payload = "слово ".repeat(34); // > 180 chars
    let text = format!("Начало «{long_payload}первое предложение. Второе предложение ");
    let emitted = valve_sb.push(&text);
    assert_eq!(emitted.len(), 1);
    assert!(emitted[0].ends_with("первое предложение."));
    assert_eq!(valve_sb.flush().as_deref(), Some("Второе предложение"));
}
