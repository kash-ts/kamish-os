use crate::error::{AppError, AppResult};
use crate::plugins::manifest::PluginManifest;
use std::io::{Cursor, Read};
use std::path::Path;
use zip::ZipArchive;

const MAX_ARCHIVE_BYTES: usize = 24 * 1024 * 1024;
const MAX_UNPACKED_BYTES: u64 = 48 * 1024 * 1024;

pub struct ExtractedArchive {
    pub manifest: PluginManifest,
    pub entry_bytes: Vec<u8>,
}

pub fn is_supported_archive_name(filename: &str) -> bool {
    let lower = filename.trim().to_ascii_lowercase();
    lower.ends_with(".plugin") || lower.ends_with(".plagin") || lower.ends_with(".zip")
}

/// Safely extract a `.plugin` / `.plagin` / `.zip` archive in memory.
/// Expects standardized layout: `plugin.json` and the `entry` file at archive root
/// (or inside a single top-level directory).
pub fn parse_plugin_archive(bytes: &[u8], filename: &str) -> AppResult<ExtractedArchive> {
    if !is_supported_archive_name(filename) {
        return Err(AppError::BadRequest(
            "Поддерживаются только файлы .plugin, .plagin и .zip".into(),
        ));
    }
    if bytes.is_empty() || bytes.len() > MAX_ARCHIVE_BYTES {
        return Err(AppError::BadRequest(
            "Размер архива должен быть от 1 байта до 24 МБ".into(),
        ));
    }

    let reader = Cursor::new(bytes);
    let mut archive = ZipArchive::new(reader)
        .map_err(|e| AppError::BadRequest(format!("Некорректный ZIP-архив плагина: {e}")))?;

    let mut total_unpacked = 0u64;
    let mut manifest_raw: Option<(String, Vec<u8>)> = None;
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();

    for i in 0..archive.len() {
        let mut file = archive
            .by_index(i)
            .map_err(|e| AppError::BadRequest(format!("Ошибка чтения архива: {e}")))?;
        if file.is_dir() {
            continue;
        }
        let name = file.name().replace('\\', "/");
        if name.starts_with('/') || name.contains("..") {
            return Err(AppError::BadRequest(format!(
                "Запрещённый путь в архиве: {name}"
            )));
        }
        total_unpacked = total_unpacked.saturating_add(file.size());
        if total_unpacked > MAX_UNPACKED_BYTES {
            return Err(AppError::BadRequest(
                "Распакованный архив превышает лимит 48 МБ".into(),
            ));
        }

        let mut buf = Vec::new();
        file.read_to_end(&mut buf)
            .map_err(|e| AppError::BadRequest(format!("Ошибка распаковки {name}: {e}")))?;

        let parts: Vec<&str> = name.split('/').filter(|p| !p.is_empty()).collect();
        if (parts.len() == 1 || parts.len() == 2) && parts.last() == Some(&"plugin.json") {
            let prefix = if parts.len() == 2 {
                format!("{}/", parts[0])
            } else {
                String::new()
            };
            manifest_raw = Some((prefix, buf));
        } else {
            files.push((name, buf));
        }
    }

    let (prefix, raw) = manifest_raw.ok_or_else(|| {
        AppError::BadRequest("В архиве не найден plugin.json (ожидается в корне)".into())
    })?;
    let manifest: PluginManifest = serde_json::from_slice(&raw)
        .map_err(|e| AppError::BadRequest(format!("Ошибка разбора plugin.json: {e}")))?;
    manifest.validate().map_err(AppError::BadRequest)?;

    let expected_entry = format!("{prefix}{}", manifest.entry.trim_start_matches('/'));
    let entry_path = Path::new(&expected_entry)
        .to_string_lossy()
        .replace('\\', "/");
    let (_, entry_bytes) = files
        .into_iter()
        .find(|(name, _)| name == &entry_path)
        .ok_or_else(|| {
            AppError::BadRequest(format!(
                "В архиве не найден исполняемый файл '{}'",
                manifest.entry
            ))
        })?;

    Ok(ExtractedArchive {
        manifest,
        entry_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn make_zip(manifest: &str, entry_name: &str, entry_data: &[u8]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default();
            z.start_file("plugin.json", opts).unwrap();
            z.write_all(manifest.as_bytes()).unwrap();
            z.start_file(entry_name, opts).unwrap();
            z.write_all(entry_data).unwrap();
            z.finish().unwrap();
        }
        cursor.into_inner()
    }

    #[test]
    fn parses_plugin_and_plagin_and_zip_archives() {
        let manifest = r#"{"id":"demo","name":"Demo","version":"1.0.0","kind":"rust","api":1,"entry":"kamish-plugin-demo"}"#;
        let bytes = make_zip(manifest, "kamish-plugin-demo", b"bin-data");
        for name in ["demo.plugin", "demo.plagin", "demo.zip"] {
            let parsed = parse_plugin_archive(&bytes, name).unwrap();
            assert_eq!(parsed.manifest.id, "demo");
            assert_eq!(parsed.entry_bytes, b"bin-data");
        }
    }

    #[test]
    fn rejects_unsupported_extension() {
        assert!(parse_plugin_archive(b"abc", "demo.tar.gz").is_err());
    }
}
