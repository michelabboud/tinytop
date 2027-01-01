//! Operator-local consent and cache. Neither key belongs to the portable
//! dashboard document, so a settings import cannot schedule requests.

use crate::{SqliteHistoryStore, StoreError, now_ms};
use serde::{Deserialize, Serialize};

#[derive(Default, Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCache {
    pub latest: Option<String>,
    pub last_success_ms: Option<i64>,
    pub last_attempt_ms: i64,
    pub failures: u8,
    pub platform: String,
}

impl SqliteHistoryStore {
    pub async fn daily_updates_enabled(&self) -> Result<bool, StoreError> {
        let value: Option<String> = sqlx::query_scalar(
            "SELECT value_json FROM app_settings WHERE setting_key = 'dailyUpdateCheck'",
        )
        .fetch_optional(&self.read_pool)
        .await?;
        Ok(value.as_deref() == Some("true"))
    }

    pub async fn set_daily_updates_enabled(&self, enabled: bool) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO app_settings (setting_key, value_json, updated_at_ms)
             VALUES ('dailyUpdateCheck', ?, ?)
             ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json,
             updated_at_ms = excluded.updated_at_ms",
        )
        .bind(enabled.to_string())
        .bind(now_ms())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn update_cache(&self) -> Result<UpdateCache, StoreError> {
        Ok(self
            .history_state_get("releaseCheck")
            .await?
            .unwrap_or_default())
    }

    pub async fn save_update_cache(&self, cache: &UpdateCache) -> Result<(), StoreError> {
        self.history_state_set("releaseCheck", cache, now_ms())
            .await
    }
}
