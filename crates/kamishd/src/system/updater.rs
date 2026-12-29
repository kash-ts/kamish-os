use crate::error::{AppError, AppResult};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tracing::{info, warn};

pub const DEFAULT_RELEASE_API_URL: &str =
    "https://api.github.com/repos/kash-ts/kamish-os/releases/latest";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub release_url: Option<String>,
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub sha256_url: Option<String>,
    pub notes: String,
    pub rollback_available: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateApplyResult {
    pub ok: bool,
    pub installed_version: String,
    pub message: String,
    pub restart_scheduled: bool,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn default_binary_path() -> PathBuf {
    std::env::var("KAMISH_BIN_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            std::env::current_exe().unwrap_or_else(|_| PathBuf::from("/opt/kamish/bin/kamishd"))
        })
}

pub fn backup_path(bin_path: &Path) -> PathBuf {
    let mut name = bin_path
        .file_name()
        .map(|s| s.to_os_string())
        .unwrap_or_else(|| "kamishd".into());
    name.push(".bak");
    bin_path.with_file_name(name)
}

fn parse_version(raw: &str) -> Option<Version> {
    let cleaned = raw.trim().trim_start_matches(['v', 'V']);
    Version::parse(cleaned).ok()
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_version(current), parse_version(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

pub async fn check_for_updates() -> AppResult<UpdateCheckResult> {
    let api_url = std::env::var("KAMISH_UPDATE_API_URL")
        .unwrap_or_else(|_| DEFAULT_RELEASE_API_URL.to_string());
    let bin = default_binary_path();
    let rollback_available = backup_path(&bin).is_file();

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| AppError::Internal(e.to_string()))?;

    let resp = client
        .get(&api_url)
        .header("User-Agent", "kamishd-updater/0.3")
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| AppError::BadRequest(format!("Не удалось проверить обновления: {e}")))?;

    if !resp.status().is_success() {
        return Err(AppError::BadRequest(format!(
            "GitHub Releases вернул HTTP {}",
            resp.status()
        )));
    }

    let release: GithubRelease = resp
        .json()
        .await
        .map_err(|e| AppError::BadRequest(format!("Ошибка разбора ответа GitHub: {e}")))?;

    let cur = current_version();
    let latest = release.tag_name.trim_start_matches(['v', 'V']).to_string();
    let update_available = is_newer_version(cur, &latest);

    let bundle_asset = release
        .assets
        .iter()
        .find(|a| a.name.contains("arm64") && a.name.ends_with(".tar.gz"));
    let sha_asset = bundle_asset.and_then(|b| {
        let expected = format!("{}.sha256", b.name);
        release.assets.iter().find(|a| a.name == expected)
    });

    Ok(UpdateCheckResult {
        current_version: cur.to_string(),
        latest_version: Some(latest),
        update_available,
        release_url: Some(release.html_url),
        asset_name: bundle_asset.map(|a| a.name.clone()),
        asset_url: bundle_asset.map(|a| a.browser_download_url.clone()),
        sha256_url: sha_asset.map(|a| a.browser_download_url.clone()),
        notes: release.body.unwrap_or_default(),
        rollback_available,
    })
}

pub async fn apply_update() -> AppResult<UpdateApplyResult> {
    let info = check_for_updates().await?;
    if !info.update_available {
        return Ok(UpdateApplyResult {
            ok: true,
            installed_version: info.current_version,
            message: "Установлена актуальная версия".to_string(),
            restart_scheduled: false,
        });
    }
    let asset_url = info
        .asset_url
        .ok_or_else(|| AppError::BadRequest("В релизе не найден архив arm64 (.tar.gz)".into()))?;
    let sha_url = info.sha256_url.ok_or_else(|| {
        AppError::BadRequest("В релизе отсутствует файл контрольной суммы .sha256".into())
    })?;

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(120))
        .build()
        .map_err(|e| AppError::Internal(e.to_string()))?;

    let expected_sha_text = client
        .get(&sha_url)
        .header("User-Agent", "kamishd-updater/0.3")
        .send()
        .await
        .map_err(|e| AppError::BadRequest(format!("Не удалось скачать .sha256: {e}")))?
        .text()
        .await
        .map_err(|e| AppError::BadRequest(format!("Ошибка чтения .sha256: {e}")))?;
    let expected_sha = expected_sha_text
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if expected_sha.len() != 64 {
        return Err(AppError::BadRequest(
            "Некорректный формат файла .sha256".into(),
        ));
    }

    let archive = client
        .get(&asset_url)
        .header("User-Agent", "kamishd-updater/0.3")
        .send()
        .await
        .map_err(|e| AppError::BadRequest(format!("Не удалось скачать обновление: {e}")))?
        .bytes()
        .await
        .map_err(|e| AppError::BadRequest(format!("Ошибка загрузки архива: {e}")))?;

    let actual_sha = sha256_hex(&archive);
    if !actual_sha.eq_ignore_ascii_case(&expected_sha) {
        return Err(AppError::BadRequest(
            "Контрольная сумма SHA-256 обновления не совпадает — установка отменена".into(),
        ));
    }

    let bin_path = default_binary_path();
    let bak_path = backup_path(&bin_path);
    let tmp_bin = bin_path.with_extension("new");

    // Extract kamish/bin/kamishd from the verified tarball on a blocking thread.
    let archive_vec = archive.to_vec();
    let extracted_bin =
        tokio::task::spawn_blocking(move || extract_kamishd_from_tar_gz(&archive_vec))
            .await
            .map_err(|e| AppError::Internal(e.to_string()))?
            .map_err(AppError::BadRequest)?;

    tokio::fs::write(&tmp_bin, &extracted_bin)
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o755);
        let _ = tokio::fs::set_permissions(&tmp_bin, perms).await;
    }

    if bin_path.is_file() {
        if let Err(err) = tokio::fs::copy(&bin_path, &bak_path).await {
            warn!(%err, "Failed to create backup before self-update");
        }
    }
    tokio::fs::rename(&tmp_bin, &bin_path)
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;

    let installed = info.latest_version.unwrap_or(info.current_version);
    info!(version = %installed, "Self-update applied; scheduling restart");

    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let _ = tokio::process::Command::new("systemctl")
            .args(["restart", "kamishd"])
            .status()
            .await;
    });

    Ok(UpdateApplyResult {
        ok: true,
        installed_version: installed.clone(),
        message: format!("Обновление {installed} установлено, выполняется перезапуск kamishd"),
        restart_scheduled: true,
    })
}

pub async fn rollback_update() -> AppResult<UpdateApplyResult> {
    let bin_path = default_binary_path();
    let bak_path = backup_path(&bin_path);
    if !bak_path.is_file() {
        return Err(AppError::NotFound(
            "Резервная копия kamishd.bak не найдена".into(),
        ));
    }
    tokio::fs::rename(&bak_path, &bin_path)
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;
    info!("Rolled back kamishd binary from backup; scheduling restart");

    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let _ = tokio::process::Command::new("systemctl")
            .args(["restart", "kamishd"])
            .status()
            .await;
    });

    Ok(UpdateApplyResult {
        ok: true,
        installed_version: current_version().to_string(),
        message: "Откат выполнен, перезапуск kamishd".to_string(),
        restart_scheduled: true,
    })
}

fn extract_kamishd_from_tar_gz(bytes: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let gz = flate2::read::GzDecoder::new(bytes);
    let mut tar = tar::Archive::new(gz);
    for entry in tar
        .entries()
        .map_err(|e| format!("Ошибка чтения tar: {e}"))?
    {
        let mut entry = entry.map_err(|e| format!("Ошибка записи tar: {e}"))?;
        let path = entry
            .path()
            .map_err(|e| format!("Ошибка пути в tar: {e}"))?
            .to_string_lossy()
            .to_string();
        if path.ends_with("/bin/kamishd") || path == "kamishd" || path == "bin/kamishd" {
            let mut out = Vec::new();
            entry
                .read_to_end(&mut out)
                .map_err(|e| format!("Ошибка распаковки kamishd: {e}"))?;
            if out.is_empty() {
                return Err("Распакованный бинарник kamishd пуст".into());
            }
            return Ok(out);
        }
    }
    Err("В архиве обновления не найден kamishd".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_versions() {
        assert!(is_newer_version("0.2.0", "0.3.0"));
        assert!(is_newer_version("0.2.0", "v0.2.1"));
        assert!(!is_newer_version("0.3.0", "0.3.0"));
        assert!(!is_newer_version("0.3.0", "0.2.9"));
    }
}
