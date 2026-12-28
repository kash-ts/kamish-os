#!/usr/bin/env python3
import inspect
import json
import os
import re
import sys
import uuid
import wave
import numpy as np
import torch

try:
    os.sched_setaffinity(0, {6, 7})
except Exception:
    pass

torch.set_num_threads(int(os.environ.get("KAMISH_TTS_THREADS", "2")))
# PyTorch 2.9 JIT profiling executor miscompiles Silero after the first call
# ("Kernel size can't be greater than actual input size"); disable graph optimization.
torch._C._set_graph_executor_optimize(False)

model_path = os.environ.get("KAMISH_SILERO_MODEL", "/opt/kamish/models/v5_ru.pt")
if not os.path.exists(model_path):
    model_path = "/opt/kamish/models/v4_ru.pt"

importer = torch.package.PackageImporter(model_path)
model = importer.load_pickle("tts_models", "model")
model.to(torch.device("cpu"))

SAMPLE_RATE = 48000
VALID_SPEAKERS = {"xenia", "baya", "kseniya", "aidar", "eugene"}
APPLY_PARAMS = set(inspect.signature(model.apply_tts).parameters.keys())
IS_V5 = "put_stress_homo" in APPLY_PARAMS

LATIN_WORDS = {
    "bluetooth": "блутуз",
    "wifi": "вай фай",
    "kamish": "камыш",
    "silero": "силеро",
    "yandex": "яндекс",
    "youtube": "ютуб",
    "telegram": "телеграм",
    "linux": "линукс",
    "rust": "раст",
    "python": "пайтон",
    "ok": "окей",
    "usb": "ю эс би",
    "hdmi": "эйч ди эм ай",
    "tts": "ти ти эс",
    "stt": "эс ти ти",
    "ai": "эй ай",
    "cpu": "си пи ю",
    "npu": "эн пи ю",
    "vpn": "ви пи эн",
    "http": "эйч ти ти пи",
    "https": "эйч ти ти пи эс",
    "hello": "хэллоу",
    "world": "ворлд",
}

DIGRAPHS = [
    ("tion", "шн"),
    ("sion", "жн"),
    ("igh", "ай"),
    ("sh", "ш"),
    ("ch", "ч"),
    ("th", "з"),
    ("ph", "ф"),
    ("wh", "в"),
    ("qu", "кв"),
    ("ck", "к"),
    ("oo", "у"),
    ("ee", "и"),
    ("ea", "и"),
    ("ai", "эй"),
    ("ay", "эй"),
    ("ou", "ау"),
    ("ow", "ау"),
]

CHAR_MAP = {
    "a": "а", "b": "б", "c": "к", "d": "д", "e": "е", "f": "ф",
    "g": "г", "h": "х", "i": "и", "j": "дж", "k": "к", "l": "л",
    "m": "м", "n": "н", "o": "о", "p": "п", "q": "к", "r": "р",
    "s": "с", "t": "т", "u": "у", "v": "в", "w": "в", "x": "кс",
    "y": "й", "z": "з",
}


def transliterate_word(match: re.Match) -> str:
    word = match.group(0).lower()
    if word in LATIN_WORDS:
        return LATIN_WORDS[word]
    out = []
    i = 0
    while i < len(word):
        matched = False
        for dg, rep in DIGRAPHS:
            if word.startswith(dg, i):
                out.append(rep)
                i += len(dg)
                matched = True
                break
        if not matched:
            out.append(CHAR_MAP.get(word[i], ""))
            i += 1
    return "".join(out)


def tighten_tts_pauses(pcm: np.ndarray, sample_rate: int) -> np.ndarray:
    """Trim excessive leading/trailing silence and shorten long interior pauses.

    Keeps a small safety pad at the edges (especially the tail) so quiet final
    consonants such as 'ш' in 'Камыш' are never clipped.
    """
    if pcm.size == 0:
        return pcm
    peak = int(np.max(np.abs(pcm)))
    if peak < 100:
        return pcm

    frame_len = max(1, sample_rate // 100)  # 10 ms frame
    threshold = max(120, int(peak * 0.015))
    n_frames = pcm.size // frame_len
    if n_frames == 0:
        return pcm

    frames = pcm[: n_frames * frame_len].reshape(n_frames, frame_len)
    active = np.max(np.abs(frames), axis=1) > threshold
    active_idx = np.flatnonzero(active)
    if active_idx.size == 0:
        return pcm

    lead_pad = 2   # 20 ms
    trail_pad = 5  # 50 ms to preserve trailing sibilants
    start_f = max(0, int(active_idx[0]) - lead_pad)
    end_f = min(n_frames, int(active_idx[-1]) + 1 + trail_pad)

    max_pause_f = 22  # shorten silent gaps longer than 220 ms
    keep_head_f = 7   # 70 ms after speech ends
    keep_tail_f = 8   # 80 ms before next speech starts (150 ms total pause)

    chunks = []
    i = start_f
    while i < end_f:
        if active[i]:
            j = i
            while j < end_f and active[j]:
                j += 1
            chunks.append(frames[i:j].reshape(-1))
            i = j
        else:
            j = i
            while j < end_f and not active[j]:
                j += 1
            gap = j - i
            if i > start_f and j < end_f and gap > max_pause_f:
                chunks.append(frames[i : i + keep_head_f].reshape(-1))
                chunks.append(frames[j - keep_tail_f : j].reshape(-1))
            else:
                chunks.append(frames[i:j].reshape(-1))
            i = j

    if end_f == n_frames and pcm.size > n_frames * frame_len:
        chunks.append(pcm[n_frames * frame_len :])
    return np.concatenate(chunks) if chunks else pcm


_ONES_M = (
    "", "один", "два", "три", "четыре", "пять", "шесть", "семь", "восемь", "девять",
    "десять", "одиннадцать", "двенадцать", "тринадцать", "четырнадцать", "пятнадцать",
    "шестнадцать", "семнадцать", "восемнадцать", "девятнадцать",
)
_ONES_F = (
    "", "одна", "две", "три", "четыре", "пять", "шесть", "семь", "восемь", "девять",
    "десять", "одиннадцать", "двенадцать", "тринадцать", "четырнадцать", "пятнадцать",
    "шестнадцать", "семнадцать", "восемнадцать", "девятнадцать",
)
_TENS = (
    "", "", "двадцать", "тридцать", "сорок", "пятьдесят",
    "шестьдесят", "семьдесят", "восемьдесят", "девяносто",
)
_HUNDREDS = (
    "", "сто", "двести", "триста", "четыреста", "пятьсот",
    "шестьсот", "семьсот", "восемьсот", "девятьсот",
)
_SCALES = (
    ("", "", "", False),
    ("тысяча", "тысячи", "тысяч", True),
    ("миллион", "миллиона", "миллионов", False),
    ("миллиард", "миллиарда", "миллиардов", False),
)


def _plural_ru(n: int, form1: str, form2: str, form5: str) -> str:
    n_abs = abs(n) % 100
    if 11 <= n_abs <= 19:
        return form5
    last = n_abs % 10
    if last == 1:
        return form1
    if 2 <= last <= 4:
        return form2
    return form5


def _triplet_to_ru(n: int, feminine: bool = False) -> list[str]:
    words: list[str] = []
    h, rem = divmod(n, 100)
    if h:
        words.append(_HUNDREDS[h])
    ones = _ONES_F if feminine else _ONES_M
    if rem >= 20:
        t, u = divmod(rem, 10)
        words.append(_TENS[t])
        if u:
            words.append(ones[u])
    elif rem > 0:
        words.append(ones[rem])
    return words


def int_to_ru(n: int, feminine: bool = False) -> str:
    if n == 0:
        return "ноль"
    if n < 0:
        return "минус " + int_to_ru(-n, feminine=feminine)
    if n >= 10**12:
        return " ".join(int_to_ru(int(ch)) for ch in str(n))

    parts: list[str] = []
    scale_idx = 0
    while n > 0:
        n, chunk = divmod(n, 1000)
        if chunk:
            f1, f2, f5, is_fem = _SCALES[scale_idx]
            use_fem = is_fem or (scale_idx == 0 and feminine)
            chunk_words = _triplet_to_ru(chunk, feminine=use_fem)
            if scale_idx > 0:
                chunk_words.append(_plural_ru(chunk, f1, f2, f5))
            parts = chunk_words + parts
        scale_idx += 1
    return " ".join(parts)


def _time_to_ru(match: re.Match) -> str:
    h_str, m_str = match.group(1), match.group(2)
    h, m = int(h_str), int(m_str)
    if h > 23 or m > 59:
        return match.group(0)
    h_word = int_to_ru(h)
    if m == 0:
        return f"{h_word} ноль ноль"
    if m < 10:
        return f"{h_word} ноль {int_to_ru(m)}"
    return f"{h_word} {int_to_ru(m)}"


def _num_with_unit(match: re.Match, f1: str, f2: str, f5: str, decimal_unit: str) -> str:
    sign = "минус " if match.group(1) == "-" else ""
    int_part = match.group(2)
    frac_part = match.group(3)
    if frac_part is not None:
        return f"{sign}{int_to_ru(int(int_part))} и {int_to_ru(int(frac_part))} {decimal_unit}"
    val = int(int_part)
    return f"{sign}{int_to_ru(val)} {_plural_ru(val, f1, f2, f5)}"


def _plain_number_to_ru(match: re.Match) -> str:
    sign = "минус " if match.group(1) == "-" else ""
    int_part = match.group(2)
    frac_part = match.group(3)
    if frac_part is not None:
        if len(frac_part) > 1 and frac_part.startswith("0"):
            frac_words = " ".join(int_to_ru(int(ch)) for ch in frac_part)
        else:
            frac_words = int_to_ru(int(frac_part))
        return f"{sign}{int_to_ru(int(int_part))} и {frac_words}"
    if len(int_part) > 1 and int_part.startswith("0"):
        return sign + " ".join(int_to_ru(int(ch)) for ch in int_part)
    return sign + int_to_ru(int(int_part))


def normalize_numbers(text: str) -> str:
    # Collapse space-grouped thousands like "1 000 000" -> "1000000"
    while re.search(r"\b(\d+) (\d{3})\b", text):
        text = re.sub(r"\b(\d+) (\d{3})\b", r"\1\2", text)
    # Time HH:MM (e.g. 07:30, 19:05)
    text = re.sub(r"\b(\d{1,2}):(\d{2})\b", _time_to_ru, text)
    # Temperature (e.g. -5°C, 47°C, 23.5°, 23,5 °С)
    text = re.sub(
        r"(?:(?<=^)|(?<=[\s(]))(-)?(\d+)(?:[.,](\d+))?\s*°\s*[cсCС]?\b",
        lambda m: _num_with_unit(m, "градус", "градуса", "градусов", "градуса"),
        text,
    )
    # Percentages (e.g. 85%, 1%, 22.5%)
    text = re.sub(
        r"(?:(?<=^)|(?<=[\s(]))(-)?(\d+)(?:[.,](\d+))?\s*%",
        lambda m: _num_with_unit(m, "процент", "процента", "процентов", "процента"),
        text,
    )
    # Remaining signed/decimal/integer numbers
    text = re.sub(
        r"(?:(?<=^)|(?<=[\s(№#]))(-)?(\d+)(?:[.,](\d+))?(?=$|[\s.,!?;:)\]])",
        _plain_number_to_ru,
        text,
    )
    return text


def prepare_tts_text(raw: str) -> str:
    text = raw.strip()
    if not text:
        return ""
    text = normalize_numbers(text)
    # Replace Wi-Fi / hyphenated latin terms cleanly
    text = re.sub(r"\bwi-fi\b", "вай фай", text, flags=re.IGNORECASE)
    text = re.sub(r"[A-Za-z]+", transliterate_word, text)
    # Shorten long Silero pauses between sentences while keeping terminal punctuation
    # so Silero v5 does not clip the final consonant (e.g. "Камыш.").
    text = re.sub(r"\.{2,}", ", ", text)
    text = re.sub(r"\.\s+", ", ", text)
    text = re.sub(r"\s+", " ", text).strip()
    if text and text[-1] not in ".!?":
        text += "."
    return text


# Silent cold-start warmup so the first real TTS request has no PyTorch compilation lag.
try:
    warm_kwargs = {
        "text": "тест",
        "speaker": "baya",
        "sample_rate": SAMPLE_RATE,
        "put_accent": True,
        "put_yo": True,
    }
    if IS_V5:
        warm_kwargs["put_stress_homo"] = True
        warm_kwargs["put_yo_homo"] = True
        if "stress_single_vowel" in APPLY_PARAMS:
            warm_kwargs["stress_single_vowel"] = True
    _ = model.apply_tts(**warm_kwargs)
except Exception:
    pass

print(json.dumps({"ok": True, "ready": True, "model": os.path.basename(model_path), "v5": IS_V5}), flush=True)

for raw_line in sys.stdin:
    line = raw_line.strip()
    if not line:
        continue
    try:
        req = json.loads(line)
        text = prepare_tts_text(str(req.get("text", "")))
        if not text:
            print(json.dumps({"ok": False, "error": "Пустой текст для синтеза"}, ensure_ascii=False), flush=True)
            continue
        speaker = str(req.get("speaker", "baya"))
        if speaker not in VALID_SPEAKERS:
            speaker = "baya"

        kwargs = {
            "text": text,
            "speaker": speaker,
            "sample_rate": SAMPLE_RATE,
            "put_accent": True,
            "put_yo": True,
        }
        if IS_V5:
            kwargs["put_stress_homo"] = True
            kwargs["put_yo_homo"] = True
            if "stress_single_vowel" in APPLY_PARAMS:
                kwargs["stress_single_vowel"] = True

        audio = model.apply_tts(**kwargs)
        pcm = (audio.numpy() * 32767.0).clip(-32768, 32767).astype(np.int16)
        pcm = tighten_tts_pauses(pcm, SAMPLE_RATE)
        wav_path = f"/tmp/kamish_tts_{uuid.uuid4().hex}.wav"
        with wave.open(wav_path, "wb") as wf:
            wf.setnchannels(1)
            wf.setsampwidth(2)
            wf.setframerate(SAMPLE_RATE)
            wf.writeframes(pcm.tobytes())

        print(json.dumps({"ok": True, "wav_path": wav_path}, ensure_ascii=False), flush=True)
    except Exception as exc:
        print(json.dumps({"ok": False, "error": str(exc)}, ensure_ascii=False), flush=True)
