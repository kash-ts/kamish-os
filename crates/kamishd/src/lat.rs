//! Метки времени отклика: от активации до первого звука.
//! Только лог (`⏱ +N мс …`), на работу не влияет.
//!
//! Adapted from `newfpv/YaJarvis` (`jarvis/core/src/lat.rs`, MIT License).

use std::sync::Mutex;
use std::time::{Duration, Instant};
use tracing::info;

/// Дальше это уже не ответ на активацию, а посторонний запрос (чат панели, автоматика).
const MAX_AGE: Duration = Duration::from_secs(180);

static ANCHOR: Mutex<Option<Instant>> = Mutex::new(None);

/// Начало отсчёта (момент активации).
pub fn start(at: Instant) {
    if let Ok(mut guard) = ANCHOR.lock() {
        *guard = Some(at);
    }
}

/// Записать в лог, сколько прошло с активации.
pub fn mark(label: &str) {
    let at = ANCHOR.lock().ok().and_then(|g| *g);
    if let Some(age) = at.map(|at| at.elapsed()).filter(|age| *age < MAX_AGE) {
        info!("⏱ +{} мс {label}", age.as_millis());
    }
}
