use crate::ai::config::{
    default_base_url, default_gigachat_model, default_gigachat_scope, default_model,
    AiFailoverStatusView, AiMultiConfig, AiProviderKind, AiProviderStatus, GigaChatStatusView,
    OpenAiConfig, OpenAiStatusView, UpdateAiConfigRequest, KV_AI_OPENAI_CFG, KV_AI_PROVIDER_CFG,
};
use crate::db::{get_kv, set_kv};
use crate::error::{AppError, AppResult};
use crate::smarthome::discovery::mask_id;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use std::collections::HashSet;

fn sanitize_list(items: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    items
        .into_iter()
        .filter_map(|s| {
            let t = s.trim().to_string();
            (!t.is_empty() && seen.insert(t.clone())).then_some(t)
        })
        .collect()
}

fn apply_str_or_default(
    opt: Option<String>,
    dst: &mut String,
    strip_slash: bool,
    def: fn() -> String,
) {
    if let Some(raw) = opt {
        let t = raw.trim();
        let clean = if strip_slash {
            t.trim_end_matches('/')
        } else {
            t
        };
        *dst = if clean.is_empty() {
            def()
        } else {
            clean.to_string()
        };
    }
}

pub fn apply_config_update(cfg: &mut AiMultiConfig, req: UpdateAiConfigRequest) {
    if let Some(p) = req.active_provider {
        cfg.active_provider = p;
    }
    if let Some(af) = req.auto_failover {
        cfg.auto_failover = af;
    }
    if let Some(pid) = req.active_persona_id.filter(|s| !s.trim().is_empty()) {
        cfg.active_persona_id = pid.trim().to_string();
    }
    if let Some(o) = req.openai {
        apply_str_or_default(o.base_url, &mut cfg.openai.base_url, true, default_base_url);
        apply_str_or_default(o.model, &mut cfg.openai.model, false, default_model);
        if let Some(k) = o.api_key.filter(|s| !s.trim().is_empty()) {
            cfg.openai.api_key = k.trim().into();
        }
        if let Some(keys) = o.api_keys {
            cfg.openai.api_keys = sanitize_list(keys);
        }
        if let Some(models) = o.fallback_models {
            cfg.openai.fallback_models = sanitize_list(models);
        }
    }
    if let Some(g) = req.gigachat {
        apply_str_or_default(
            g.scope,
            &mut cfg.gigachat.scope,
            false,
            default_gigachat_scope,
        );
        apply_str_or_default(
            g.model,
            &mut cfg.gigachat.model,
            false,
            default_gigachat_model,
        );
        if let Some(ins) = g.insecure_tls {
            cfg.gigachat.insecure_tls = ins;
        }
        if let Some(k) = g.auth_key.filter(|s| !s.trim().is_empty()) {
            cfg.gigachat.auth_key = k.trim().into();
        }
        if let Some(keys) = g.auth_keys {
            cfg.gigachat.auth_keys = sanitize_list(keys);
        }
        if let Some(models) = g.fallback_models {
            cfg.gigachat.fallback_models = sanitize_list(models);
        }
    }
}

pub fn build_status(cfg: &AiMultiConfig, failover: AiFailoverStatusView) -> AiProviderStatus {
    let openai_keys = cfg.openai.effective_keys();
    let giga_keys = cfg.gigachat.effective_keys();
    let openai_ok = !openai_keys.is_empty();
    let giga_ok = !giga_keys.is_empty();
    AiProviderStatus {
        active_provider: cfg.active_provider,
        configured: match cfg.active_provider {
            AiProviderKind::Openai => openai_ok,
            AiProviderKind::Gigachat => giga_ok,
        },
        auto_failover: cfg.auto_failover,
        active_persona_id: cfg.active_persona_id.clone(),
        openai: OpenAiStatusView {
            configured: openai_ok,
            base_url: cfg.openai.base_url.clone(),
            model: cfg.openai.model.clone(),
            api_key_masked: (!cfg.openai.api_key.trim().is_empty())
                .then(|| mask_id(cfg.openai.api_key.trim())),
            api_keys_masked: cfg.openai.api_keys.iter().map(|k| mask_id(k)).collect(),
            fallback_models: cfg.openai.fallback_models.clone(),
            key_pool_size: openai_keys.len(),
        },
        gigachat: GigaChatStatusView {
            configured: giga_ok,
            scope: cfg.gigachat.scope.clone(),
            model: cfg.gigachat.model.clone(),
            auth_key_masked: (!cfg.gigachat.auth_key.trim().is_empty())
                .then(|| mask_id(cfg.gigachat.auth_key.trim())),
            insecure_tls: cfg.gigachat.insecure_tls,
            auth_keys_masked: cfg.gigachat.auth_keys.iter().map(|k| mask_id(k)).collect(),
            fallback_models: cfg.gigachat.fallback_models.clone(),
            key_pool_size: giga_keys.len(),
        },
        failover,
    }
}

pub fn compute_config_fingerprint(cfg: &AiMultiConfig) -> u64 {
    let mut h = Sha256::new();
    let mut feed = |tag: &str, val: &str| {
        h.update(tag.as_bytes());
        h.update(b":");
        h.update((val.len() as u64).to_le_bytes());
        h.update(val.as_bytes());
    };
    feed("p", cfg.active_provider.as_str());
    feed("af", if cfg.auto_failover { "1" } else { "0" });
    feed("ob", &cfg.openai.base_url);
    feed("om", &cfg.openai.model);
    feed("ok", &cfg.openai.api_key);
    for k in &cfg.openai.api_keys {
        feed("oks", k);
    }
    for m in &cfg.openai.fallback_models {
        feed("ofm", m);
    }
    feed("gs", &cfg.gigachat.scope);
    feed("gm", &cfg.gigachat.model);
    feed("gk", &cfg.gigachat.auth_key);
    feed("gt", if cfg.gigachat.insecure_tls { "1" } else { "0" });
    for k in &cfg.gigachat.auth_keys {
        feed("gks", k);
    }
    for m in &cfg.gigachat.fallback_models {
        feed("gfm", m);
    }
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&h.finalize()[..8]);
    u64::from_le_bytes(bytes)
}

pub async fn load_config(db: &SqlitePool) -> AiMultiConfig {
    if let Some(raw) = get_kv(db, KV_AI_PROVIDER_CFG).await {
        if let Ok(cfg) = serde_json::from_str::<AiMultiConfig>(&raw) {
            return cfg;
        }
    }
    if let Some(raw) = get_kv(db, KV_AI_OPENAI_CFG).await {
        if let Ok(openai) = serde_json::from_str::<OpenAiConfig>(&raw) {
            return AiMultiConfig {
                openai,
                ..AiMultiConfig::default()
            };
        }
    }
    AiMultiConfig::default()
}

pub async fn save_config(db: &SqlitePool, cfg: &AiMultiConfig) -> AppResult<()> {
    let json_str = serde_json::to_string(cfg)
        .map_err(|e| AppError::Internal(format!("Ошибка сериализации: {e}")))?;
    set_kv(db, KV_AI_PROVIDER_CFG, &json_str).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serde_defaults_and_preserve_vs_clear_semantics() {
        let mut cfg: AiMultiConfig = serde_json::from_str("{}").unwrap();
        assert!(cfg.auto_failover);
        assert_eq!(cfg.active_persona_id, "default");
        cfg.openai.api_key = "sk-primary-123456".into();
        cfg.openai.api_keys = vec!["sk-backup-1".into(), "sk-backup-2".into()];
        cfg.openai.fallback_models = vec!["gpt-4o".into()];

        let legacy: UpdateAiConfigRequest = serde_json::from_str(
            r#"{"openai":{"base_url":"https://api.example.com/v1/","api_key":"","model":"gpt-4.1"}}"#,
        )
        .unwrap();
        apply_config_update(&mut cfg, legacy);
        assert_eq!(cfg.openai.api_key, "sk-primary-123456");
        assert_eq!(cfg.openai.api_keys, vec!["sk-backup-1", "sk-backup-2"]);
        assert_eq!(cfg.openai.fallback_models, vec!["gpt-4o"]);

        let clear: UpdateAiConfigRequest = serde_json::from_str(
            r#"{"openai":{"api_keys":[],"fallback_models":[" gpt-4o ","gpt-4o",""]}}"#,
        )
        .unwrap();
        apply_config_update(&mut cfg, clear);
        assert!(cfg.openai.api_keys.is_empty());
        assert_eq!(cfg.openai.fallback_models, vec!["gpt-4o"]);
    }

    #[test]
    fn fingerprint_and_masked_status() {
        let mut cfg = AiMultiConfig::default();
        cfg.openai.api_key = "sk-secret-key-abcdef".into();
        cfg.openai.api_keys = vec!["sk-backup-key-uvwxyz".into()];
        let fp1 = compute_config_fingerprint(&cfg);
        cfg.openai.model = "gpt-4o".into();
        assert_ne!(fp1, compute_config_fingerprint(&cfg));
        let st = build_status(&cfg, AiFailoverStatusView::default());
        assert!(st.configured);
        assert_eq!(st.openai.key_pool_size, 2);
        let raw = serde_json::to_string(&st).unwrap();
        assert!(!raw.contains("sk-secret-key-abcdef") && !raw.contains("sk-backup-key-uvwxyz"));
    }
}
