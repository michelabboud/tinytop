use serde::{Deserialize, Serialize};

use crate::{StoreError, env_names::validate_env_var_name};

pub const EXPORT_INTERVAL_SEC_RANGE: (i64, i64) = (60, 86_400);
pub const EXPORT_WINDOW_SEC_RANGE: (i64, i64) = (60, 86_400);
pub const SCP_PORT_RANGE: (i64, i64) = (1, 65_535);

pub const RUNTIME_MODES: &[&str] = &["full", "dashboard-only", "api-only", "headless"];
pub const EXPORT_FORMATS: &[&str] = &["jsonl", "json", "toml", "csv"];
pub const EXPORT_COMPRESSIONS: &[&str] = &["none", "gzip"];
pub const EXPORT_DESTINATIONS: &[&str] = &["local", "s3", "azure", "scp"];

fn default_interval_sec() -> i64 {
    300
}

fn default_window_sec() -> i64 {
    300
}

fn default_format() -> String {
    "jsonl".to_string()
}

fn default_compression() -> String {
    "gzip".to_string()
}

fn default_destination() -> String {
    "local".to_string()
}

fn default_prefix() -> String {
    "tinytop".to_string()
}

fn default_s3_region() -> String {
    "us-east-1".to_string()
}

fn default_s3_access_key_env() -> String {
    "TINYTOP_S3_ACCESS_KEY_ID".to_string()
}

fn default_s3_signing_key_env() -> String {
    "TINYTOP_S3_SECRET_ACCESS_KEY".to_string()
}

fn default_true() -> bool {
    true
}

fn default_azure_sas_env() -> String {
    "TINYTOP_AZURE_BLOB_SAS".to_string()
}

fn default_scp_port() -> i64 {
    22
}

/// Persisted scheduled telemetry export settings.
///
/// Credentials (S3 access/secret keys, Azure SAS token, SSH private key
/// passphrases) are NEVER stored in SQLite; TinyTop reads them only from
/// environment variables or the host's native `ssh-agent` / `~/.ssh/config`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_interval_sec")]
    pub interval_sec: i64,
    #[serde(default = "default_window_sec")]
    pub window_sec: i64,
    #[serde(default = "default_format")]
    pub format: String,
    #[serde(default = "default_compression")]
    pub compression: String,
    #[serde(default = "default_destination")]
    pub destination: String,
    #[serde(default)]
    pub local_dir: String,
    #[serde(default = "default_prefix")]
    pub prefix: String,
    #[serde(default)]
    pub s3_endpoint: String,
    #[serde(default = "default_s3_region")]
    pub s3_region: String,
    #[serde(default)]
    pub s3_bucket: String,
    #[serde(default = "default_s3_access_key_env")]
    pub s3_access_key_env: String,
    #[serde(default = "default_s3_signing_key_env")]
    pub s3_signing_key_env: String,
    #[serde(default = "default_true")]
    pub s3_path_style: bool,
    #[serde(default)]
    pub azure_account: String,
    #[serde(default)]
    pub azure_container: String,
    #[serde(default = "default_azure_sas_env")]
    pub azure_sas_env: String,
    #[serde(default)]
    pub scp_target: String,
    #[serde(default = "default_scp_port")]
    pub scp_port: i64,
    #[serde(default)]
    pub scp_identity_file: String,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_sec: default_interval_sec(),
            window_sec: default_window_sec(),
            format: default_format(),
            compression: default_compression(),
            destination: default_destination(),
            local_dir: String::new(),
            prefix: default_prefix(),
            s3_endpoint: String::new(),
            s3_region: default_s3_region(),
            s3_bucket: String::new(),
            s3_access_key_env: default_s3_access_key_env(),
            s3_signing_key_env: default_s3_signing_key_env(),
            s3_path_style: true,
            azure_account: String::new(),
            azure_container: String::new(),
            azure_sas_env: default_azure_sas_env(),
            scp_target: String::new(),
            scp_port: default_scp_port(),
            scp_identity_file: String::new(),
        }
    }
}

impl ExportSettings {
    pub fn default_for_serde() -> Self {
        Self::default()
    }

    pub fn validate(&self) -> Result<(), StoreError> {
        if !(EXPORT_INTERVAL_SEC_RANGE.0..=EXPORT_INTERVAL_SEC_RANGE.1).contains(&self.interval_sec)
        {
            return Err(StoreError::Validation(format!(
                "export.intervalSec must be between {} and {}",
                EXPORT_INTERVAL_SEC_RANGE.0, EXPORT_INTERVAL_SEC_RANGE.1
            )));
        }
        if !(EXPORT_WINDOW_SEC_RANGE.0..=EXPORT_WINDOW_SEC_RANGE.1).contains(&self.window_sec) {
            return Err(StoreError::Validation(format!(
                "export.windowSec must be between {} and {}",
                EXPORT_WINDOW_SEC_RANGE.0, EXPORT_WINDOW_SEC_RANGE.1
            )));
        }
        if !EXPORT_FORMATS.contains(&self.format.as_str()) {
            return Err(StoreError::Validation(format!(
                "export.format must be one of {}",
                EXPORT_FORMATS.join(", ")
            )));
        }
        if !EXPORT_COMPRESSIONS.contains(&self.compression.as_str()) {
            return Err(StoreError::Validation(format!(
                "export.compression must be one of {}",
                EXPORT_COMPRESSIONS.join(", ")
            )));
        }
        if !EXPORT_DESTINATIONS.contains(&self.destination.as_str()) {
            return Err(StoreError::Validation(format!(
                "export.destination must be one of {}",
                EXPORT_DESTINATIONS.join(", ")
            )));
        }
        if !(SCP_PORT_RANGE.0..=SCP_PORT_RANGE.1).contains(&self.scp_port) {
            return Err(StoreError::Validation(format!(
                "export.scpPort must be between {} and {}",
                SCP_PORT_RANGE.0, SCP_PORT_RANGE.1
            )));
        }

        validate_env_var_name("export.s3AccessKeyEnv", &self.s3_access_key_env)?;
        validate_env_var_name("export.s3SigningKeyEnv", &self.s3_signing_key_env)?;
        validate_env_var_name("export.azureSasEnv", &self.azure_sas_env)?;

        if !self.s3_endpoint.is_empty() {
            validate_http_url_without_credentials("export.s3Endpoint", &self.s3_endpoint)?;
        }
        if self.scp_target.starts_with('-') {
            return Err(StoreError::Validation(
                "export.scpTarget must not start with '-'".to_string(),
            ));
        }
        if self.scp_identity_file.starts_with('-') {
            return Err(StoreError::Validation(
                "export.scpIdentityFile must not start with '-'".to_string(),
            ));
        }

        if self.enabled {
            match self.destination.as_str() {
                "local" => {
                    if self.local_dir.trim().is_empty() {
                        return Err(StoreError::Validation(
                            "export.localDir is required when export.destination is local"
                                .to_string(),
                        ));
                    }
                }
                "s3" => {
                    if self.s3_endpoint.trim().is_empty() {
                        return Err(StoreError::Validation(
                            "export.s3Endpoint is required when export.destination is s3"
                                .to_string(),
                        ));
                    }
                    if self.s3_bucket.trim().is_empty() {
                        return Err(StoreError::Validation(
                            "export.s3Bucket is required when export.destination is s3".to_string(),
                        ));
                    }
                    if self.s3_region.trim().is_empty() {
                        return Err(StoreError::Validation(
                            "export.s3Region is required when export.destination is s3".to_string(),
                        ));
                    }
                }
                "azure" => {
                    if self.azure_account.trim().is_empty() {
                        return Err(StoreError::Validation(
                            "export.azureAccount is required when export.destination is azure"
                                .to_string(),
                        ));
                    }
                    if self.azure_container.trim().is_empty() {
                        return Err(StoreError::Validation(
                            "export.azureContainer is required when export.destination is azure"
                                .to_string(),
                        ));
                    }
                }
                "scp" => {
                    let target = self.scp_target.trim();
                    if target.is_empty() || !target.contains(':') {
                        return Err(StoreError::Validation(
                            "export.scpTarget must be in user@host:/remote/path format when export.destination is scp"
                                .to_string(),
                        ));
                    }
                }
                _ => {}
            }
        }

        Ok(())
    }
}

fn validate_http_url_without_credentials(field: &str, url: &str) -> Result<(), StoreError> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .ok_or_else(|| {
            StoreError::Validation(format!("{field} must start with http:// or https://"))
        })?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty()
        || authority.contains('@')
        || url.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(StoreError::Validation(format!(
            "{field} must be a valid http(s) URL without embedded credentials"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::DashboardSettings;
    use serde_json::json;

    #[test]
    fn default_export_settings_are_disabled_and_valid() {
        let settings = DashboardSettings::default();
        assert_eq!(settings.mode, "full");
        assert!(!settings.export.enabled);
        assert_eq!(settings.export.format, "jsonl");
        assert_eq!(settings.export.compression, "gzip");
        assert_eq!(settings.export.destination, "local");
        assert!(settings.validate().is_ok());
    }

    #[test]
    fn enabled_s3_requires_endpoint_and_bucket_without_credentials() {
        let mut settings = DashboardSettings::default();
        settings.export.enabled = true;
        settings.export.destination = "s3".to_string();
        assert!(settings.validate().is_err());

        settings.export.s3_endpoint = "https://user:pass@s3.example.com".to_string();
        settings.export.s3_bucket = "metrics".to_string();
        assert!(settings.validate().is_err());

        settings.export.s3_endpoint = "https://s3.example.com".to_string();
        assert!(settings.validate().is_ok());
    }

    #[test]
    fn credential_variables_must_carry_the_tinytop_prefix() {
        for field in ["s3AccessKeyEnv", "s3SigningKeyEnv", "azureSasEnv"] {
            let mut document = serde_json::to_value(DashboardSettings::default()).unwrap();
            document["export"][field] = json!("OTHER_APP_TOKEN");
            let error = DashboardSettings::from_document(document, None)
                .unwrap()
                .validate()
                .expect_err("a variable of another program must be refused");
            assert_eq!(
                error.to_string(),
                format!("export.{field} must match ^TINYTOP_[A-Z0-9_]+$")
            );
        }
    }

    #[test]
    fn scp_rejects_leading_dash_option_injection() {
        let mut settings = DashboardSettings::default();
        settings.export.enabled = true;
        settings.export.destination = "scp".to_string();
        settings.export.scp_target = "-oProxyCommand=evil:path".to_string();
        assert!(settings.validate().is_err());

        settings.export.scp_target = "ops@10.0.0.5:/var/backups/tinytop".to_string();
        assert!(settings.validate().is_ok());
    }

    #[test]
    fn absent_mode_and_export_preserve_persisted_values() {
        let mut persisted = DashboardSettings {
            mode: "headless".to_string(),
            ..Default::default()
        };
        persisted.export.enabled = true;
        persisted.export.local_dir = "/var/lib/tinytop-exports".to_string();

        let mut doc = serde_json::to_value(DashboardSettings::default()).unwrap();
        doc.as_object_mut().unwrap().remove("mode");
        doc.as_object_mut().unwrap().remove("export");
        let decoded = DashboardSettings::from_document(doc, Some(&persisted)).unwrap();
        assert_eq!(decoded.mode, "headless");
        assert_eq!(decoded.export, persisted.export);
    }

    #[test]
    fn non_object_export_is_rejected() {
        let mut doc = serde_json::to_value(DashboardSettings::default()).unwrap();
        doc["export"] = json!("bad");
        assert!(DashboardSettings::from_document(doc, None).is_err());
    }
}
