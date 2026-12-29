use crate::plugins::manifest::PluginManifest;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const DEFAULT_CATALOG_URL: &str =
    "https://raw.githubusercontent.com/kash-ts/kamish-os/main/plugins/index.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_category")]
    pub category: String,
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub provides: Vec<String>,
    #[serde(default)]
    pub repo: String,
    #[serde(default = "default_branch")]
    pub branch: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub manifest_url: Option<String>,
    #[serde(default)]
    pub binary_url: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub signature: Option<String>,
    #[serde(default)]
    pub public_key: Option<String>,
    #[serde(default)]
    pub official: bool,
    #[serde(default)]
    pub settings: Vec<Value>,
}

fn default_category() -> String {
    "general".to_string()
}

fn default_kind() -> String {
    "rust".to_string()
}

fn default_branch() -> String {
    "main".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginCatalog {
    #[serde(default = "default_api")]
    pub api: u32,
    #[serde(default)]
    pub plugins: Vec<CatalogEntry>,
}

fn default_api() -> u32 {
    1
}

/// Convert a GitHub repository URL or `owner/repo` shorthand into a raw `plugin.json` URL
/// without requiring a GitHub Release.
pub fn github_raw_manifest_url(repo_input: &str, branch: &str, subpath: &str) -> Option<String> {
    let trimmed = repo_input.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }

    let owner_repo = if let Some(rest) = trimmed.strip_prefix("https://github.com/") {
        rest.trim_end_matches(".git")
    } else if let Some(rest) = trimmed.strip_prefix("http://github.com/") {
        rest.trim_end_matches(".git")
    } else if trimmed.starts_with("https://raw.githubusercontent.com/") {
        return Some(trimmed.to_string());
    } else if trimmed.split('/').count() == 2 && !trimmed.contains(':') {
        trimmed
    } else {
        return None;
    };

    let parts: Vec<&str> = owner_repo.split('/').collect();
    if parts.len() < 2 || parts[0].is_empty() || parts[1].is_empty() {
        return None;
    }
    let clean_branch = if branch.trim().is_empty() {
        "main"
    } else {
        branch.trim()
    };
    let clean_sub = subpath.trim().trim_matches('/');
    if clean_sub.is_empty() {
        Some(format!(
            "https://raw.githubusercontent.com/{}/{}/{}/plugin.json",
            parts[0], parts[1], clean_branch
        ))
    } else {
        Some(format!(
            "https://raw.githubusercontent.com/{}/{}/{}/{}/plugin.json",
            parts[0], parts[1], clean_branch, clean_sub
        ))
    }
}

pub async fn fetch_catalog(client: &reqwest::Client, url: &str) -> Result<PluginCatalog, String> {
    let resp = client
        .get(url)
        .header("User-Agent", "kamishd-plugins/0.3")
        .send()
        .await
        .map_err(|e| format!("Не удалось загрузить каталог плагинов: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Каталог вернул статус HTTP {}", resp.status()));
    }
    resp.json::<PluginCatalog>()
        .await
        .map_err(|e| format!("Ошибка разбора каталога плагинов: {e}"))
}

pub async fn fetch_manifest(client: &reqwest::Client, url: &str) -> Result<PluginManifest, String> {
    let resp = client
        .get(url)
        .header("User-Agent", "kamishd-plugins/0.3")
        .send()
        .await
        .map_err(|e| format!("Не удалось загрузить plugin.json: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("plugin.json вернул статус HTTP {}", resp.status()));
    }
    let manifest: PluginManifest = resp
        .json()
        .await
        .map_err(|e| format!("Ошибка разбора plugin.json: {e}"))?;
    manifest.validate()?;
    Ok(manifest)
}

/// Standard candidate raw `plugin.json` URLs for a GitHub repository URL or `owner/repo`
/// shorthand, so users never need to specify branch or subpath manually.
pub fn github_manifest_candidates(repo_input: &str) -> Vec<String> {
    let mut out = Vec::new();
    for branch in ["main", "master"] {
        if let Some(url) = github_raw_manifest_url(repo_input, branch, "") {
            if !out.contains(&url) {
                out.push(url);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_github_urls_without_releases() {
        assert_eq!(
            github_raw_manifest_url(
                "https://github.com/kash-ts/kamish-os",
                "0.3",
                "plugins/tuya"
            ),
            Some(
                "https://raw.githubusercontent.com/kash-ts/kamish-os/0.3/plugins/tuya/plugin.json"
                    .to_string()
            )
        );
        assert_eq!(
            github_raw_manifest_url("owner/my-plugin", "main", ""),
            Some("https://raw.githubusercontent.com/owner/my-plugin/main/plugin.json".to_string())
        );
        assert_eq!(
            github_raw_manifest_url("https://example.com/not-github", "main", ""),
            None
        );
    }

    #[test]
    fn generates_standard_github_candidates_without_branch_or_path() {
        let c = github_manifest_candidates("https://github.com/owner/my-plugin");
        assert_eq!(
            c,
            vec![
                "https://raw.githubusercontent.com/owner/my-plugin/main/plugin.json",
                "https://raw.githubusercontent.com/owner/my-plugin/master/plugin.json",
            ]
        );
    }
}
