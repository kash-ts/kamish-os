use crate::audio::AudioManager;
use crate::error::{AppError, AppResult};
use crate::events::EventBus;
use chrono::{Datelike, NaiveTime, TimeZone, Utc, Weekday};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::SqlitePool;
use std::collections::HashSet;
use std::sync::Arc;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Alarm {
    pub id: String,
    pub time: String,
    pub timezone: String,
    pub recurrence: String,
    pub label: String,
    pub enabled: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Reminder {
    pub id: String,
    pub trigger_at: String,
    pub text: String,
    pub status: String,
    pub created_at: String,
}

#[derive(Clone)]
pub struct SchedulerService {
    db: SqlitePool,
    audio: Arc<AudioManager>,
    events: EventBus,
    notify: Arc<Notify>,
}

impl SchedulerService {
    pub fn new(db: SqlitePool, audio: Arc<AudioManager>, events: EventBus) -> Self {
        Self {
            db,
            audio,
            events,
            notify: Arc::new(Notify::new()),
        }
    }

    pub async fn list_alarms(&self) -> AppResult<Vec<Alarm>> {
        Ok(sqlx::query_as::<_, Alarm>(
            "SELECT id, time, timezone, recurrence, label, enabled, created_at FROM alarms ORDER BY time ASC",
        )
        .fetch_all(&self.db)
        .await?)
    }

    pub async fn create_alarm(
        &self,
        time: &str,
        recurrence: Option<&str>,
        label: Option<&str>,
        timezone: Option<&str>,
    ) -> AppResult<Alarm> {
        let trimmed = time.trim();
        NaiveTime::parse_from_str(trimmed, "%H:%M").map_err(|_| {
            AppError::BadRequest("Формат времени должен быть HH:MM (например 07:30)".into())
        })?;

        let tz_str = timezone.unwrap_or("Asia/Vladivostok");
        let _: Tz = tz_str
            .parse()
            .map_err(|_| AppError::BadRequest(format!("Неизвестный часовой пояс: {tz_str}")))?;

        let rec = recurrence.unwrap_or("once").to_lowercase();
        if !matches!(rec.as_str(), "once" | "daily" | "weekdays" | "weekends") {
            return Err(AppError::BadRequest(
                "Допустимые повторения: once, daily, weekdays, weekends".into(),
            ));
        }

        let id = Uuid::new_v4().to_string();
        let lbl = label.unwrap_or("").trim().to_string();

        sqlx::query(
            "INSERT INTO alarms (id, time, timezone, recurrence, label, enabled) VALUES (?, ?, ?, ?, ?, 1)",
        )
        .bind(&id)
        .bind(trimmed)
        .bind(tz_str)
        .bind(&rec)
        .bind(&lbl)
        .execute(&self.db)
        .await?;

        let alarm = sqlx::query_as::<_, Alarm>(
            "SELECT id, time, timezone, recurrence, label, enabled, created_at FROM alarms WHERE id = ?",
        )
        .bind(&id)
        .fetch_one(&self.db)
        .await?;

        self.notify.notify_one();
        self.events
            .emit("alarms_updated", json!({ "id": alarm.id }));
        Ok(alarm)
    }

    pub async fn toggle_alarm(&self, id: &str, enabled: bool) -> AppResult<()> {
        let res = sqlx::query("UPDATE alarms SET enabled = ? WHERE id = ?")
            .bind(if enabled { 1 } else { 0 })
            .bind(id)
            .execute(&self.db)
            .await?;
        if res.rows_affected() == 0 {
            return Err(AppError::NotFound("Будильник не найден".into()));
        }
        self.notify.notify_one();
        self.events.emit("alarms_updated", json!({ "id": id }));
        Ok(())
    }

    pub async fn delete_alarm(&self, id: &str) -> AppResult<()> {
        let res = sqlx::query("DELETE FROM alarms WHERE id = ?")
            .bind(id)
            .execute(&self.db)
            .await?;
        if res.rows_affected() == 0 {
            return Err(AppError::NotFound("Будильник не найден".into()));
        }
        self.notify.notify_one();
        self.events.emit("alarms_updated", json!({ "id": id }));
        Ok(())
    }

    pub async fn list_reminders(&self) -> AppResult<Vec<Reminder>> {
        Ok(sqlx::query_as::<_, Reminder>(
            "SELECT id, trigger_at, text, status, created_at FROM reminders ORDER BY trigger_at ASC",
        )
        .fetch_all(&self.db)
        .await?)
    }

    pub async fn create_reminder(
        &self,
        text: &str,
        minutes_from_now: Option<i64>,
        trigger_at: Option<&str>,
    ) -> AppResult<Reminder> {
        let clean = text.trim();
        if clean.is_empty() {
            return Err(AppError::BadRequest("Текст напоминания пуст".into()));
        }

        let target = if let Some(mins) = minutes_from_now {
            (Utc::now() + chrono::Duration::minutes(mins.max(1))).to_rfc3339()
        } else if let Some(ts) = trigger_at {
            chrono::DateTime::parse_from_rfc3339(ts)
                .map_err(|_| AppError::BadRequest("Неверный формат времени RFC3339".into()))?
                .to_utc()
                .to_rfc3339()
        } else {
            return Err(AppError::BadRequest(
                "Укажите minutes или trigger_at".into(),
            ));
        };

        let id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO reminders (id, trigger_at, text, status) VALUES (?, ?, ?, 'pending')",
        )
        .bind(&id)
        .bind(&target)
        .bind(clean)
        .execute(&self.db)
        .await?;

        let rem = sqlx::query_as::<_, Reminder>(
            "SELECT id, trigger_at, text, status, created_at FROM reminders WHERE id = ?",
        )
        .bind(&id)
        .fetch_one(&self.db)
        .await?;

        self.notify.notify_one();
        self.events
            .emit("reminders_updated", json!({ "id": rem.id }));
        Ok(rem)
    }

    pub async fn delete_reminder(&self, id: &str) -> AppResult<()> {
        let res = sqlx::query("DELETE FROM reminders WHERE id = ?")
            .bind(id)
            .execute(&self.db)
            .await?;
        if res.rows_affected() == 0 {
            return Err(AppError::NotFound("Напоминание не найдено".into()));
        }
        self.events.emit("reminders_updated", json!({ "id": id }));
        Ok(())
    }

    pub fn spawn_worker(self, cancel: CancellationToken) {
        tokio::spawn(async move {
            let mut fired_minute_keys: HashSet<String> = HashSet::new();
            loop {
                if let Err(e) = self.tick(&mut fired_minute_keys).await {
                    warn!("Scheduler tick error: {e}");
                }
                tokio::select! {
                    _ = cancel.cancelled() => {
                        self.audio.stop_alarm().await;
                        break;
                    }
                    _ = self.notify.notified() => {},
                    _ = tokio::time::sleep(tokio::time::Duration::from_secs(5)) => {},
                }
            }
        });
    }

    async fn tick(&self, fired_keys: &mut HashSet<String>) -> AppResult<()> {
        let now_utc = Utc::now();

        // 1. Check alarms
        let alarms = self.list_alarms().await?;
        for alarm in alarms {
            if alarm.enabled == 0 {
                continue;
            }
            let tz: Tz = alarm.timezone.parse().unwrap_or(chrono_tz::UTC);
            let local_now = tz.from_utc_datetime(&now_utc.naive_utc());
            let hh_mm = local_now.format("%H:%M").to_string();
            let date_key = format!("{}:{}:{}", alarm.id, local_now.format("%Y-%m-%d"), hh_mm);

            if hh_mm == alarm.time
                && !fired_keys.contains(&date_key)
                && matches_recurrence(&alarm.recurrence, local_now.weekday())
            {
                fired_keys.insert(date_key);
                info!("Alarm triggered: {} ({})", alarm.time, alarm.label);
                self.events.emit(
                    "alarm_triggered",
                    json!({ "id": alarm.id, "time": alarm.time, "label": alarm.label }),
                );
                let audio = self.audio.clone();
                tokio::spawn(async move {
                    audio.play_alarm_tone().await;
                });

                if alarm.recurrence == "once" {
                    let _ = sqlx::query("UPDATE alarms SET enabled = 0 WHERE id = ?")
                        .bind(&alarm.id)
                        .execute(&self.db)
                        .await;
                }
            }
        }

        // Keep set bounded
        if fired_keys.len() > 256 {
            fired_keys.clear();
        }

        // 2. Check reminders
        let reminders = self.list_reminders().await?;
        for rem in reminders {
            if rem.status != "pending" {
                continue;
            }
            if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(&rem.trigger_at) {
                if dt.to_utc() <= now_utc {
                    info!("Reminder triggered: {}", rem.text);
                    let _ = sqlx::query("UPDATE reminders SET status = 'triggered' WHERE id = ?")
                        .bind(&rem.id)
                        .execute(&self.db)
                        .await;
                    self.events.emit(
                        "reminder_triggered",
                        json!({ "id": rem.id, "text": rem.text }),
                    );
                    let audio = self.audio.clone();
                    tokio::spawn(async move {
                        audio.play_chime().await;
                    });
                }
            }
        }

        Ok(())
    }
}

fn matches_recurrence(rec: &str, wd: Weekday) -> bool {
    match rec {
        "once" | "daily" => true,
        "weekdays" => !matches!(wd, Weekday::Sat | Weekday::Sun),
        "weekends" => matches!(wd, Weekday::Sat | Weekday::Sun),
        _ => true,
    }
}
