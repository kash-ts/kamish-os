use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PluginKind {
    Rust,
}

impl Default for PluginKind {
    fn default() -> Self {
        Self::Rust
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PluginSettingField {
    pub key: String,
    pub label: String,
    #[serde(default = "default_field_type")]
    pub r#type: String,
    #[serde(default)]
    pub hint: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub default: Option<Value>,
}

fn default_field_type() -> String {
    "text".to_string()
}

fn default_api_version() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_category")]
    pub category: String,
    #[serde(default)]
    pub kind: PluginKind,
    #[serde(default = "default_api_version")]
    pub api: u32,
    #[serde(default)]
    pub arch: Option<String>,
    pub entry: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub provides: Vec<String>,
    #[serde(default)]
    pub settings: Vec<PluginSettingField>,
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub signature: Option<String>,
    #[serde(default)]
    pub public_key: Option<String>,
}

fn default_category() -> String {
    "general".to_string()
}

impl PluginManifest {
    pub fn validate(&self) -> Result<(), String> {
        let id = self.id.trim();
        if id.is_empty()
            || id.len() > 64
            || !id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        {
            return Err(format!(
                "Invalid plugin id '{id}': use lowercase letters, digits, '-' or '_'"
            ));
        }
        if self.name.trim().is_empty() {
            return Err("Plugin name must not be empty".to_string());
        }
        if self.version.trim().is_empty() {
            return Err("Plugin version must not be empty".to_string());
        }
        if self.api != 1 {
            return Err(format!("Unsupported plugin API version: {}", self.api));
        }
        let entry = self.entry.trim();
        if entry.is_empty() || entry.contains("..") || entry.starts_with('/') {
            return Err(format!("Invalid plugin entry path: '{entry}'"));
        }
        // Passwords/tokens must only live at top-level settings for masking safety.
        for field in &self.settings {
            if field.key.trim().is_empty() {
                return Err("Plugin setting key must not be empty".to_string());
            }
        }
        Ok(())
    }

    pub fn provides_smarthome(&self) -> bool {
        self.provides.iter().any(|p| p == "smarthome")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_validation_accepts_valid_rust_plugin() {
        let m = PluginManifest {
            id: "tuya".into(),
            name: "Tuya Local & Cloud".into(),
            version: "0.3.0".into(),
            description: "Smart home".into(),
            category: "smarthome".into(),
            kind: PluginKind::Rust,
            api: 1,
            arch: Some("aarch64".into()),
            entry: "kamish-plugin-tuya".into(),
            icon: Some("home".into()),
            permissions: vec!["network".into()],
            provides: vec!["smarthome".into()],
            settings: vec![],
            repo: None,
            sha256: None,
            signature: None,
            public_key: None,
        };
        assert!(m.validate().is_ok());
        assert!(m.provides_smarthome());
    }

    #[test]
    fn manifest_validation_rejects_path_traversal() {
        let m = PluginManifest {
            id: "bad-plugin".into(),
            name: "Bad".into(),
            version: "1.0.0".into(),
            description: "".into(),
            category: "general".into(),
            kind: PluginKind::Rust,
            api: 1,
            arch: None,
            entry: "../evil".into(),
            icon: None,
            permissions: vec![],
            provides: vec![],
            settings: vec![],
            repo: None,
            sha256: None,
            signature: None,
            public_key: None,
        };
        assert!(m.validate().is_err());
    }
}
