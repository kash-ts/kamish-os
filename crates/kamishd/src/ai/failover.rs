use crate::ai::config::{
    compute_config_fingerprint, AiFailoverStatusView, AiMultiConfig, AiProviderKind,
    ProviderHealthView,
};
use crate::ai::error::{AiErrorKind, ProviderError};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

const MIN_RETRY_COOLDOWN: Duration = Duration::from_secs(5);
const MAX_RETRY_COOLDOWN: Duration = Duration::from_secs(600);
const LONG_COOLDOWN: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Default)]
struct HealthEntry {
    consecutive_failures: u32,
    cooldown_until: Option<Instant>,
    last_error_kind: Option<AiErrorKind>,
}

impl HealthEntry {
    fn is_in_cooldown(&self, now: Instant) -> bool {
        self.cooldown_until.is_some_and(|until| until > now)
    }

    fn remaining_secs(&self, now: Instant) -> u64 {
        self.cooldown_until
            .and_then(|u| u.checked_duration_since(now))
            .map(|d| d.as_secs().max(1))
            .unwrap_or(0)
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn record(&mut self, kind: AiErrorKind, cooldown: Option<Duration>, now: Instant) {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        self.last_error_kind = Some(kind);
        if let Some(dur) = cooldown {
            self.cooldown_until = Some(now + dur);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttemptTarget {
    pub provider: AiProviderKind,
    pub key_index: usize,
    pub key: String,
    pub model_index: usize,
    pub model: String,
}

impl AttemptTarget {
    pub fn key_fp(&self) -> String {
        key_fingerprint(&self.key)
    }
}

pub fn key_fingerprint(key: &str) -> String {
    hex::encode(&Sha256::digest(key.as_bytes())[..8])
}

#[derive(Debug, Default)]
pub struct FailoverController {
    config_fingerprint: u64,
    initialized: bool,
    providers: HashMap<AiProviderKind, HealthEntry>,
    keys: HashMap<(AiProviderKind, String), HealthEntry>,
    models: HashMap<(AiProviderKind, String), HealthEntry>,
}

impl FailoverController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn sync_config(&mut self, cfg: &AiMultiConfig) -> bool {
        let fp = compute_config_fingerprint(cfg);
        if !self.initialized {
            self.config_fingerprint = fp;
            self.initialized = true;
            return false;
        }
        if self.config_fingerprint != fp {
            self.force_reset();
            self.config_fingerprint = fp;
            return true;
        }
        false
    }

    pub fn force_reset(&mut self) {
        self.providers.clear();
        self.keys.clear();
        self.models.clear();
    }

    pub fn config_fingerprint(&self) -> u64 {
        self.config_fingerprint
    }

    pub fn build_attempt_plan(&mut self, cfg: &AiMultiConfig, now: Instant) -> Vec<AttemptTarget> {
        self.sync_config(cfg);
        let mut providers = vec![cfg.active_provider];
        if cfg.auto_failover {
            providers.push(cfg.active_provider.other());
        }
        let mut plan = Vec::new();
        for provider in providers {
            if self
                .providers
                .get(&provider)
                .is_some_and(|h| h.is_in_cooldown(now))
            {
                continue;
            }
            let (keys, models) = provider_pools(cfg, provider);
            for (model_index, model) in models.iter().enumerate() {
                if self
                    .models
                    .get(&(provider, model.clone()))
                    .is_some_and(|h| h.is_in_cooldown(now))
                {
                    continue;
                }
                for (key_index, key) in keys.iter().enumerate() {
                    let k = (provider, key_fingerprint(key));
                    if self.keys.get(&k).is_some_and(|h| h.is_in_cooldown(now)) {
                        continue;
                    }
                    plan.push(AttemptTarget {
                        provider,
                        key_index,
                        key: key.clone(),
                        model_index,
                        model: model.clone(),
                    });
                }
            }
        }
        plan
    }

    pub fn next_target(
        &mut self,
        cfg: &AiMultiConfig,
        tried: &[AttemptTarget],
        skip_providers: &HashSet<AiProviderKind>,
        now: Instant,
    ) -> Option<AttemptTarget> {
        self.build_attempt_plan(cfg, now)
            .into_iter()
            .find(|c| !skip_providers.contains(&c.provider) && !tried.iter().any(|t| t == c))
    }

    pub fn record_success(&mut self, target: &AttemptTarget) {
        if let Some(p) = self.providers.get_mut(&target.provider) {
            p.reset();
        }
        if let Some(k) = self.keys.get_mut(&(target.provider, target.key_fp())) {
            k.reset();
        }
        if let Some(m) = self
            .models
            .get_mut(&(target.provider, target.model.clone()))
        {
            m.reset();
        }
    }

    pub fn record_failure(
        &mut self,
        target: &AttemptTarget,
        err: &ProviderError,
        now: Instant,
    ) -> bool {
        if !err.kind.should_trip_cooldown() {
            return false;
        }
        let p_entry = self.providers.entry(target.provider).or_default();
        p_entry.record(err.kind, None, now);

        match err.kind {
            AiErrorKind::AuthInvalid | AiErrorKind::AccessDenied | AiErrorKind::QuotaDaily => {
                let dur = bounded_retry(err.retry_after).unwrap_or(LONG_COOLDOWN);
                let k = (target.provider, target.key_fp());
                self.keys
                    .entry(k)
                    .or_default()
                    .record(err.kind, Some(dur), now);
                false
            }
            AiErrorKind::QuotaMinute => {
                let k_entry = self
                    .keys
                    .entry((target.provider, target.key_fp()))
                    .or_default();
                let dur = backoff_short(k_entry.consecutive_failures + 1, err.retry_after);
                k_entry.record(err.kind, Some(dur), now);
                false
            }
            AiErrorKind::ModelUnavailable => {
                let dur = bounded_retry(err.retry_after).unwrap_or(LONG_COOLDOWN);
                let m = (target.provider, target.model.clone());
                self.models
                    .entry(m)
                    .or_default()
                    .record(err.kind, Some(dur), now);
                false
            }
            AiErrorKind::ProviderBusy => {
                let m_entry = self
                    .models
                    .entry((target.provider, target.model.clone()))
                    .or_default();
                let dur = backoff_short(m_entry.consecutive_failures + 1, err.retry_after);
                m_entry.record(err.kind, Some(dur), now);
                false
            }
            AiErrorKind::RegionBlocked => {
                let dur = bounded_retry(err.retry_after).unwrap_or(LONG_COOLDOWN);
                p_entry.cooldown_until = Some(now + dur);
                true
            }
            AiErrorKind::NetworkError | AiErrorKind::VpnBlocked => {
                if p_entry.consecutive_failures >= 2 {
                    let dur = backoff_network(p_entry.consecutive_failures, err.retry_after);
                    p_entry.cooldown_until = Some(now + dur);
                }
                true
            }
            AiErrorKind::PolicyBlocked => false,
        }
    }

    pub fn status_view(&mut self, cfg: &AiMultiConfig, now: Instant) -> AiFailoverStatusView {
        self.sync_config(cfg);
        AiFailoverStatusView {
            auto_failover: cfg.auto_failover,
            openai: self.provider_health(cfg, AiProviderKind::Openai, now),
            gigachat: self.provider_health(cfg, AiProviderKind::Gigachat, now),
        }
    }

    fn provider_health(
        &self,
        cfg: &AiMultiConfig,
        provider: AiProviderKind,
        now: Instant,
    ) -> ProviderHealthView {
        let p_entry = self.providers.get(&provider);
        let p_rem = p_entry.map(|h| h.remaining_secs(now)).unwrap_or(0);
        let (keys, models) = provider_pools(cfg, provider);
        let min_k = min_all_cooled(
            &keys,
            |k| self.keys.get(&(provider, key_fingerprint(k))),
            now,
        );
        let min_m = min_all_cooled(&models, |m| self.models.get(&(provider, m.clone())), now);
        let rem = [p_rem, min_k, min_m].into_iter().max().unwrap_or(0);
        ProviderHealthView {
            in_cooldown: rem > 0,
            cooldown_remaining_secs: rem,
            consecutive_failures: p_entry.map(|h| h.consecutive_failures).unwrap_or(0),
            last_error_kind: p_entry
                .and_then(|h| h.last_error_kind)
                .map(|k| k.as_str().into()),
        }
    }
}

fn min_all_cooled<'a>(
    items: &[String],
    lookup: impl Fn(&String) -> Option<&'a HealthEntry>,
    now: Instant,
) -> u64 {
    if items.is_empty() {
        return 0;
    }
    let rems: Vec<u64> = items
        .iter()
        .map(|i| lookup(i).map(|h| h.remaining_secs(now)).unwrap_or(0))
        .collect();
    if rems.iter().all(|&r| r > 0) {
        *rems.iter().min().unwrap_or(&0)
    } else {
        0
    }
}

fn provider_pools(cfg: &AiMultiConfig, provider: AiProviderKind) -> (Vec<String>, Vec<String>) {
    match provider {
        AiProviderKind::Openai => (cfg.openai.effective_keys(), cfg.openai.effective_models()),
        AiProviderKind::Gigachat => (
            cfg.gigachat.effective_keys(),
            cfg.gigachat.effective_models(),
        ),
    }
}

fn bounded_retry(retry_after: Option<Duration>) -> Option<Duration> {
    retry_after.map(|d| d.clamp(MIN_RETRY_COOLDOWN, MAX_RETRY_COOLDOWN))
}

fn backoff_short(failures: u32, retry_after: Option<Duration>) -> Duration {
    bounded_retry(retry_after).unwrap_or_else(|| {
        Duration::from_secs(match failures {
            0 | 1 => 15,
            2 => 30,
            3 => 60,
            _ => 120,
        })
    })
}

fn backoff_network(failures: u32, retry_after: Option<Duration>) -> Duration {
    bounded_retry(retry_after).unwrap_or_else(|| {
        Duration::from_secs(match failures {
            0..=2 => 30,
            3 => 60,
            _ => 120,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_cfg() -> AiMultiConfig {
        let mut cfg = AiMultiConfig::default();
        cfg.openai.api_key = "sk-oai-key1".into();
        cfg.openai.api_keys = vec!["sk-oai-key2".into()];
        cfg.openai.fallback_models = vec!["gpt-4o".into()];
        cfg.gigachat.auth_key = "giga-key1".into();
        cfg
    }

    fn err(kind: AiErrorKind, retry_after: Option<Duration>) -> ProviderError {
        ProviderError {
            kind,
            provider: "openai".into(),
            status_code: Some(429),
            retry_after,
            detail: "rate limited".into(),
        }
    }

    #[test]
    fn rotates_keys_then_models_then_fails_over_and_resets_on_config_change() {
        let mut cfg = sample_cfg();
        let mut fc = FailoverController::new();
        let (t0, skip) = (Instant::now(), HashSet::new());

        let a1 = fc.next_target(&cfg, &[], &skip, t0).unwrap();
        assert_eq!(
            (a1.key.as_str(), a1.model.as_str()),
            ("sk-oai-key1", "gpt-4o-mini")
        );

        fc.record_failure(
            &a1,
            &err(AiErrorKind::QuotaMinute, Some(Duration::from_secs(45))),
            t0,
        );
        let a2 = fc.next_target(&cfg, &[], &skip, t0).unwrap();
        assert_eq!(
            (a2.key.as_str(), a2.model.as_str()),
            ("sk-oai-key2", "gpt-4o-mini")
        );

        fc.record_failure(&a2, &err(AiErrorKind::ProviderBusy, None), t0);
        let a3 = fc.next_target(&cfg, &[], &skip, t0).unwrap();
        assert_eq!(
            (a3.key.as_str(), a3.model.as_str()),
            ("sk-oai-key2", "gpt-4o")
        );

        fc.record_failure(&a3, &err(AiErrorKind::RegionBlocked, None), t0);
        assert_eq!(
            fc.next_target(&cfg, &[], &skip, t0).unwrap().provider,
            AiProviderKind::Gigachat
        );

        cfg.openai.api_key = "sk-oai-fresh-key".into();
        assert!(fc.sync_config(&cfg));
        assert_eq!(
            fc.next_target(&cfg, &[], &skip, t0).unwrap().key,
            "sk-oai-fresh-key"
        );
    }

    #[test]
    fn network_error_trips_cooldown_after_two_failures() {
        let cfg = sample_cfg();
        let mut fc = FailoverController::new();
        let t0 = Instant::now();
        let target = AttemptTarget {
            provider: AiProviderKind::Openai,
            key_index: 0,
            key: "sk-oai-key1".into(),
            model_index: 0,
            model: "gpt-4o-mini".into(),
        };
        assert!(fc.record_failure(&target, &err(AiErrorKind::NetworkError, None), t0));
        assert!(!fc.status_view(&cfg, t0).openai.in_cooldown);
        assert!(fc.record_failure(&target, &err(AiErrorKind::NetworkError, None), t0));
        let view = fc.status_view(&cfg, t0);
        assert!(view.openai.in_cooldown && view.openai.cooldown_remaining_secs == 30);
    }
}
