pub use crate::ai::config_store::*;

use crate::smarthome::discovery::mask_id;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;

pub const KV_AI_PROVIDER_CFG: &str = "ai:provider_config";
pub const KV_AI_OPENAI_CFG: &str = "ai:openai_config";

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AiProviderKind {
    #[default]
    Openai,
    Gigachat,
}

impl AiProviderKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Openai => "openai",
            Self::Gigachat => "gigachat",
        }
    }
    pub fn other(self) -> Self {
        match self {
            Self::Openai => Self::Gigachat,
            Self::Gigachat => Self::Openai,
        }
    }
}

pub fn default_base_url() -> String {
    "https://api.openai.com/v1".into()
}
pub fn default_model() -> String {
    "gpt-4o-mini".into()
}
pub fn default_gigachat_scope() -> String {
    "GIGACHAT_API_PERS".into()
}
pub fn default_gigachat_model() -> String {
    "GigaChat".into()
}
pub fn default_auto_failover() -> bool {
    true
}
pub fn default_persona_id() -> String {
    "default".into()
}

#[derive(Clone, Serialize, Deserialize)]
pub struct OpenAiConfig {
    #[serde(default = "default_base_url")]
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_model")]
    pub model: String,
    #[serde(default)]
    pub api_keys: Vec<String>,
    #[serde(default)]
    pub fallback_models: Vec<String>,
}

impl Default for OpenAiConfig {
    fn default() -> Self {
        Self {
            base_url: default_base_url(),
            api_key: String::new(),
            model: default_model(),
            api_keys: Vec::new(),
            fallback_models: Vec::new(),
        }
    }
}

impl fmt::Debug for OpenAiConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiConfig")
            .field("base_url", &self.base_url)
            .field("api_key", &mask_id(&self.api_key))
            .field("model", &self.model)
            .field("api_keys_len", &self.api_keys.len())
            .field("fallback_models", &self.fallback_models)
            .finish()
    }
}

impl OpenAiConfig {
    pub fn effective_keys(&self) -> Vec<String> {
        dedup_pool(&self.api_key, &self.api_keys)
    }
    pub fn effective_models(&self) -> Vec<String> {
        let p = if self.model.trim().is_empty() {
            default_model()
        } else {
            self.model.trim().into()
        };
        dedup_pool(&p, &self.fallback_models)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct GigaChatConfig {
    #[serde(default)]
    pub auth_key: String,
    #[serde(default = "default_gigachat_scope")]
    pub scope: String,
    #[serde(default = "default_gigachat_model")]
    pub model: String,
    #[serde(default)]
    pub insecure_tls: bool,
    #[serde(default)]
    pub auth_keys: Vec<String>,
    #[serde(default)]
    pub fallback_models: Vec<String>,
}

impl Default for GigaChatConfig {
    fn default() -> Self {
        Self {
            auth_key: String::new(),
            scope: default_gigachat_scope(),
            model: default_gigachat_model(),
            insecure_tls: false,
            auth_keys: Vec::new(),
            fallback_models: Vec::new(),
        }
    }
}

impl fmt::Debug for GigaChatConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GigaChatConfig")
            .field("auth_key", &mask_id(&self.auth_key))
            .field("scope", &self.scope)
            .field("model", &self.model)
            .field("insecure_tls", &self.insecure_tls)
            .field("auth_keys_len", &self.auth_keys.len())
            .field("fallback_models", &self.fallback_models)
            .finish()
    }
}

impl GigaChatConfig {
    pub fn effective_keys(&self) -> Vec<String> {
        dedup_pool(&self.auth_key, &self.auth_keys)
    }
    pub fn effective_models(&self) -> Vec<String> {
        let p = if self.model.trim().is_empty() {
            default_gigachat_model()
        } else {
            self.model.trim().into()
        };
        dedup_pool(&p, &self.fallback_models)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiMultiConfig {
    #[serde(default)]
    pub active_provider: AiProviderKind,
    #[serde(default = "default_auto_failover")]
    pub auto_failover: bool,
    #[serde(default = "default_persona_id")]
    pub active_persona_id: String,
    #[serde(default)]
    pub openai: OpenAiConfig,
    #[serde(default)]
    pub gigachat: GigaChatConfig,
}

impl Default for AiMultiConfig {
    fn default() -> Self {
        Self {
            active_provider: AiProviderKind::default(),
            auto_failover: default_auto_failover(),
            active_persona_id: default_persona_id(),
            openai: OpenAiConfig::default(),
            gigachat: GigaChatConfig::default(),
        }
    }
}

#[derive(Default, Deserialize)]
pub struct OpenAiConfigUpdate {
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub api_keys: Option<Vec<String>>,
    #[serde(default)]
    pub fallback_models: Option<Vec<String>>,
}

impl fmt::Debug for OpenAiConfigUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiConfigUpdate")
            .field("model", &self.model)
            .finish()
    }
}

#[derive(Default, Deserialize)]
pub struct GigaChatConfigUpdate {
    #[serde(default)]
    pub auth_key: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub insecure_tls: Option<bool>,
    #[serde(default)]
    pub auth_keys: Option<Vec<String>>,
    #[serde(default)]
    pub fallback_models: Option<Vec<String>>,
}

impl fmt::Debug for GigaChatConfigUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GigaChatConfigUpdate")
            .field("model", &self.model)
            .finish()
    }
}

#[derive(Debug, Default, Deserialize)]
pub struct UpdateAiConfigRequest {
    #[serde(default)]
    pub active_provider: Option<AiProviderKind>,
    #[serde(default)]
    pub auto_failover: Option<bool>,
    #[serde(default)]
    pub active_persona_id: Option<String>,
    #[serde(default)]
    pub openai: Option<OpenAiConfigUpdate>,
    #[serde(default)]
    pub gigachat: Option<GigaChatConfigUpdate>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OpenAiStatusView {
    pub configured: bool,
    pub base_url: String,
    pub model: String,
    pub api_key_masked: Option<String>,
    pub api_keys_masked: Vec<String>,
    pub fallback_models: Vec<String>,
    pub key_pool_size: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct GigaChatStatusView {
    pub configured: bool,
    pub scope: String,
    pub model: String,
    pub auth_key_masked: Option<String>,
    pub insecure_tls: bool,
    pub auth_keys_masked: Vec<String>,
    pub fallback_models: Vec<String>,
    pub key_pool_size: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ProviderHealthView {
    pub in_cooldown: bool,
    pub cooldown_remaining_secs: u64,
    pub consecutive_failures: u32,
    pub last_error_kind: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AiFailoverStatusView {
    pub auto_failover: bool,
    pub openai: ProviderHealthView,
    pub gigachat: ProviderHealthView,
}

impl Default for AiFailoverStatusView {
    fn default() -> Self {
        Self {
            auto_failover: true,
            openai: Default::default(),
            gigachat: Default::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AiProviderStatus {
    pub active_provider: AiProviderKind,
    pub configured: bool,
    pub auto_failover: bool,
    pub active_persona_id: String,
    pub openai: OpenAiStatusView,
    pub gigachat: GigaChatStatusView,
    pub failover: AiFailoverStatusView,
}

fn dedup_pool(primary: &str, extras: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in std::iter::once(primary).chain(extras.iter().map(String::as_str)) {
        let t = raw.trim();
        if !t.is_empty() && seen.insert(t.to_string()) {
            out.push(t.to_string());
        }
    }
    out
}
