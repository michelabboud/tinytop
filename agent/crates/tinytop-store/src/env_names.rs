//! Which environment variables a settings document may name.
//!
//! The settings name the variable a credential is read from and the server it
//! is sent to. Limiting the name to TinyTop's own prefix keeps a settings write
//! from reaching a variable that belongs to another program (ADR 0044).

use crate::{DashboardSettings, StoreError};

pub const ENV_VAR_PREFIX: &str = "TINYTOP_";

pub(crate) fn is_tinytop_env_var_name(name: &str) -> bool {
    name.strip_prefix(ENV_VAR_PREFIX).is_some_and(|suffix| {
        !suffix.is_empty()
            && suffix
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
    })
}

pub(crate) fn validate_env_var_name(field: &str, name: &str) -> Result<(), StoreError> {
    if is_tinytop_env_var_name(name) {
        return Ok(());
    }
    Err(StoreError::Validation(format!(
        "{field} must match ^TINYTOP_[A-Z0-9_]+$"
    )))
}

/// A stored variable name that is no longer accepted, and the default that
/// takes its place when the settings are read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplacedEnvVarName {
    pub field: &'static str,
    pub stored: String,
    pub used: String,
}

impl DashboardSettings {
    /// Puts the default back wherever a stored document names a variable outside
    /// the `TINYTOP_` prefix.
    ///
    /// Releases up to 0.32.2 accepted any name. Refusing such a document on read
    /// would stop the daemon from starting, so the name is replaced instead and
    /// the caller reports it.
    pub(crate) fn replace_foreign_env_var_names(&mut self) -> Vec<ReplacedEnvVarName> {
        let defaults = Self::default();
        let mut replaced = Vec::new();
        for (field, name, default) in [
            (
                "alerts.headersEnvVar",
                &mut self.alerts.headers_env_var,
                defaults.alerts.headers_env_var,
            ),
            (
                "otel.headersEnvVar",
                &mut self.otel.headers_env_var,
                defaults.otel.headers_env_var,
            ),
            (
                "export.s3AccessKeyEnv",
                &mut self.export.s3_access_key_env,
                defaults.export.s3_access_key_env,
            ),
            (
                "export.s3SigningKeyEnv",
                &mut self.export.s3_signing_key_env,
                defaults.export.s3_signing_key_env,
            ),
            (
                "export.azureSasEnv",
                &mut self.export.azure_sas_env,
                defaults.export.azure_sas_env,
            ),
        ] {
            if is_tinytop_env_var_name(name) {
                continue;
            }
            let stored = std::mem::replace(name, default.clone());
            replaced.push(ReplacedEnvVarName {
                field,
                stored,
                used: default,
            });
        }
        replaced
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_names_under_the_tinytop_prefix_are_accepted() {
        for name in ["TINYTOP_OTEL_HEADERS", "TINYTOP_S3_KEY_2", "TINYTOP_X"] {
            assert!(validate_env_var_name("field", name).is_ok(), "{name}");
        }
        for name in [
            "",
            "TINYTOP_",
            "TINYTOP",
            "OTHER_APP_KEY",
            "MY_TINYTOP_KEY",
            "TINYTOP_lower",
            "TINYTOP_WITH-DASH",
            "tinytop_key",
        ] {
            let error = validate_env_var_name("export.azureSasEnv", name)
                .expect_err("name outside the prefix must be refused");
            assert_eq!(
                error.to_string(),
                "export.azureSasEnv must match ^TINYTOP_[A-Z0-9_]+$",
                "{name}"
            );
        }
    }

    #[test]
    fn every_setting_that_names_a_variable_is_replaced_when_foreign() {
        // Break caught: a new credential setting is validated on write but its
        // old stored value is still honoured on read.
        let mut settings = DashboardSettings::default();
        settings.alerts.headers_env_var = "FOREIGN_A".to_string();
        settings.otel.headers_env_var = "FOREIGN_B".to_string();
        settings.export.s3_access_key_env = "FOREIGN_C".to_string();
        settings.export.s3_signing_key_env = "FOREIGN_D".to_string();
        settings.export.azure_sas_env = "FOREIGN_E".to_string();
        assert!(settings.validate().is_err());

        let replaced = settings.replace_foreign_env_var_names();

        assert_eq!(settings, DashboardSettings::default());
        assert!(settings.validate().is_ok());
        assert_eq!(
            replaced
                .iter()
                .map(|entry| (entry.field, entry.stored.as_str()))
                .collect::<Vec<_>>(),
            [
                ("alerts.headersEnvVar", "FOREIGN_A"),
                ("otel.headersEnvVar", "FOREIGN_B"),
                ("export.s3AccessKeyEnv", "FOREIGN_C"),
                ("export.s3SigningKeyEnv", "FOREIGN_D"),
                ("export.azureSasEnv", "FOREIGN_E"),
            ]
        );
        assert_eq!(replaced[0].used, "TINYTOP_ALERT_WEBHOOK_HEADERS");
    }

    #[test]
    fn a_custom_name_under_the_prefix_is_kept() {
        let mut settings = DashboardSettings::default();
        settings.export.azure_sas_env = "TINYTOP_BACKUP_SAS".to_string();
        assert!(settings.replace_foreign_env_var_names().is_empty());
        assert_eq!(settings.export.azure_sas_env, "TINYTOP_BACKUP_SAS");
    }
}
