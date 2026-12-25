//! 本机配置持久化：扫描后缀过滤、大模型配置与范围开关。
//! 配置保存在用户配置目录，Unix 下文件权限收紧为 0600（含 API Key）。

use std::path::{Path, PathBuf};

use crate::llm::LlmFormat;

#[derive(Debug, Clone, PartialEq)]
pub struct AppConfig {
    pub file_ext_text: String,
    pub llm_base_url: String,
    pub llm_api_key: String,
    pub llm_model_id: String,
    pub llm_format: LlmFormat,
    pub scope_only: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            file_ext_text: String::new(),
            llm_base_url: String::new(),
            llm_api_key: String::new(),
            llm_model_id: String::new(),
            llm_format: LlmFormat::OpenAiChat,
            scope_only: true,
        }
    }
}

pub fn config_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata).join("ns-clean").join("config.json");
        }
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".config").join("ns-clean").join("config.json")
}

pub fn load() -> AppConfig {
    load_from(&config_path())
}

pub fn load_from(path: &Path) -> AppConfig {
    let Ok(text) = std::fs::read_to_string(path) else {
        return AppConfig::default();
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
        return AppConfig::default();
    };
    let default = AppConfig::default();
    AppConfig {
        file_ext_text: json
            .get("file_ext_text")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or(default.file_ext_text),
        llm_base_url: json
            .get("llm_base_url")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or(default.llm_base_url),
        llm_api_key: json
            .get("llm_api_key")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or(default.llm_api_key),
        llm_model_id: json
            .get("llm_model_id")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or(default.llm_model_id),
        llm_format: json
            .get("llm_format")
            .and_then(|v| v.as_str())
            .map(LlmFormat::from_str)
            .unwrap_or(default.llm_format),
        scope_only: json
            .get("scope_only")
            .and_then(|v| v.as_bool())
            .unwrap_or(default.scope_only),
    }
}

pub fn save_to(path: &Path, cfg: &AppConfig) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败：{e}"))?;
    }
    let json = serde_json::json!({
        "file_ext_text": cfg.file_ext_text,
        "llm_base_url": cfg.llm_base_url,
        "llm_api_key": cfg.llm_api_key,
        "llm_model_id": cfg.llm_model_id,
        "llm_format": cfg.llm_format.as_str(),
        "scope_only": cfg.scope_only,
    });
    let text = serde_json::to_string_pretty(&json).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true).mode(0o600);
        let mut file = opts.open(path).map_err(|e| format!("写入配置失败：{e}"))?;
        // 已有文件可能权限更宽；写入密钥前先收紧为仅当前用户可读写。
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("收紧配置权限失败：{e}"))?;
        file.write_all(text.as_bytes())
            .map_err(|e| format!("写入配置失败：{e}"))?;
        let _ = file.sync_all();
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, text).map_err(|e| format!("写入配置失败：{e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_and_defaults() {
        let dir = std::env::temp_dir().join(format!("ns-clean-config-test-{}", std::process::id()));
        let path = dir.join("config.json");
        let _ = std::fs::remove_dir_all(&dir);
        let cfg = AppConfig {
            file_ext_text: "log,txt".into(),
            llm_base_url: "https://api.example.com/v1".into(),
            llm_api_key: "sk-test".into(),
            llm_model_id: "model-a".into(),
            llm_format: LlmFormat::AnthropicMessages,
            scope_only: false,
        };
        save_to(&path, &cfg).unwrap();
        assert_eq!(load_from(&path), cfg);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "含密钥的配置文件应仅当前用户可读");
            // 已有文件权限过宽时，再次保存应收紧回 0600。
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
            save_to(&path, &cfg).unwrap();
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "覆盖保存后权限应保持 0600");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_or_broken_config_falls_back_to_defaults() {
        let dir = std::env::temp_dir().join(format!("ns-clean-config-bad-{}", std::process::id()));
        let path = dir.join("config.json");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(load_from(&path), AppConfig::default());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(load_from(&path), AppConfig::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
