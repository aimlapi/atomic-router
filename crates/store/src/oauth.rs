//! Host-managed OAuth storage (D271): `oauth_grants`, `oauth_flows` and the remembered
//! descriptor `oauth` block (`oauth_configs`).

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::{Db, Result};

/// One row of `oauth_grants` (migration 0009).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OauthGrantRow {
    pub plugin_key: String,
    pub name: String,
    pub issuer: Option<String>,
    pub token_endpoint: String,
    pub revocation_endpoint: Option<String>,
    pub registration_endpoint: Option<String>,
    pub client_id: String,
    pub client_secret: Option<String>,
    pub redirect_uri: String,
    pub resource: Option<String>,
    pub scope: Option<String>,
    pub token_type: String,
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub expires_at: Option<i64>,
    pub status: String,
    pub connected_at: i64,
    pub updated_at: i64,
    pub last_error: Option<String>,
}

impl OauthGrantRow {
    const COLUMNS: &'static str = "plugin_key, name, issuer, token_endpoint, revocation_endpoint, registration_endpoint, client_id, client_secret, redirect_uri, resource, scope, token_type, access_token, refresh_token, expires_at, status, connected_at, updated_at, last_error";

    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            plugin_key: row.get(0)?,
            name: row.get(1)?,
            issuer: row.get(2)?,
            token_endpoint: row.get(3)?,
            revocation_endpoint: row.get(4)?,
            registration_endpoint: row.get(5)?,
            client_id: row.get(6)?,
            client_secret: row.get(7)?,
            redirect_uri: row.get(8)?,
            resource: row.get(9)?,
            scope: row.get(10)?,
            token_type: row.get(11)?,
            access_token: row.get(12)?,
            refresh_token: row.get(13)?,
            expires_at: row.get(14)?,
            status: row.get(15)?,
            connected_at: row.get(16)?,
            updated_at: row.get(17)?,
            last_error: row.get(18)?,
        })
    }
}

/// One row of `oauth_flows` (migration 0009).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OauthFlowRow {
    pub flow_id: String,
    pub plugin_key: String,
    pub name: String,
    pub flow: String,
    pub state: Option<String>,
    pub code_verifier: Option<String>,
    pub redirect_uri: Option<String>,
    pub authorization_url: Option<String>,
    pub issuer: Option<String>,
    pub token_endpoint: String,
    pub revocation_endpoint: Option<String>,
    pub client_id: String,
    pub client_secret: Option<String>,
    pub resource: Option<String>,
    pub scope: Option<String>,
    pub device_code: Option<String>,
    pub user_code: Option<String>,
    pub verification_uri: Option<String>,
    pub interval_s: Option<i64>,
    pub created_at: i64,
    pub expires_at: i64,
    pub status: String,
    pub next_poll_at: Option<i64>,
    pub error: Option<String>,
}

impl OauthFlowRow {
    const COLUMNS: &'static str = "flow_id, plugin_key, name, flow, state, code_verifier, redirect_uri, authorization_url, issuer, token_endpoint, revocation_endpoint, client_id, client_secret, resource, scope, device_code, user_code, verification_uri, interval_s, created_at, expires_at, status, next_poll_at, error";

    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            flow_id: row.get(0)?,
            plugin_key: row.get(1)?,
            name: row.get(2)?,
            flow: row.get(3)?,
            state: row.get(4)?,
            code_verifier: row.get(5)?,
            redirect_uri: row.get(6)?,
            authorization_url: row.get(7)?,
            issuer: row.get(8)?,
            token_endpoint: row.get(9)?,
            revocation_endpoint: row.get(10)?,
            client_id: row.get(11)?,
            client_secret: row.get(12)?,
            resource: row.get(13)?,
            scope: row.get(14)?,
            device_code: row.get(15)?,
            user_code: row.get(16)?,
            verification_uri: row.get(17)?,
            interval_s: row.get(18)?,
            created_at: row.get(19)?,
            expires_at: row.get(20)?,
            status: row.get(21)?,
            next_poll_at: row.get(22)?,
            error: row.get(23)?,
        })
    }
}

impl Db {
    pub fn get_oauth_grant(&self, plugin_key: &str, name: &str) -> Result<Option<OauthGrantRow>> {
        let conn = self.lock();
        let sql = format!(
            "SELECT {} FROM oauth_grants WHERE plugin_key = ?1 AND name = ?2",
            OauthGrantRow::COLUMNS
        );
        Ok(conn
            .query_row(&sql, params![plugin_key, name], OauthGrantRow::from_row)
            .optional()?)
    }

    pub fn upsert_oauth_grant(&self, grant: &OauthGrantRow) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO oauth_grants (plugin_key, name, issuer, token_endpoint, revocation_endpoint, registration_endpoint, client_id, client_secret, redirect_uri, resource, scope, token_type, access_token, refresh_token, expires_at, status, connected_at, updated_at, last_error)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)
             ON CONFLICT(plugin_key, name) DO UPDATE SET
               issuer = excluded.issuer,
               token_endpoint = excluded.token_endpoint,
               revocation_endpoint = excluded.revocation_endpoint,
               registration_endpoint = excluded.registration_endpoint,
               client_id = excluded.client_id,
               client_secret = excluded.client_secret,
               redirect_uri = excluded.redirect_uri,
               resource = excluded.resource,
               scope = excluded.scope,
               token_type = excluded.token_type,
               access_token = excluded.access_token,
               refresh_token = excluded.refresh_token,
               expires_at = excluded.expires_at,
               status = excluded.status,
               connected_at = excluded.connected_at,
               updated_at = excluded.updated_at,
               last_error = excluded.last_error",
            params![
                grant.plugin_key,
                grant.name,
                grant.issuer,
                grant.token_endpoint,
                grant.revocation_endpoint,
                grant.registration_endpoint,
                grant.client_id,
                grant.client_secret,
                grant.redirect_uri,
                grant.resource,
                grant.scope,
                grant.token_type,
                grant.access_token,
                grant.refresh_token,
                grant.expires_at,
                grant.status,
                grant.connected_at,
                grant.updated_at,
                grant.last_error,
            ],
        )?;
        Ok(())
    }

    /// Deletes the plugin's grant; returns whether a row was removed.
    pub fn delete_oauth_grant(&self, plugin_key: &str) -> Result<bool> {
        let conn = self.lock();
        let removed = conn.execute(
            "DELETE FROM oauth_grants WHERE plugin_key = ?1",
            params![plugin_key],
        )?;
        Ok(removed > 0)
    }

    /// Deletes one named grant (`(plugin_key, name)`); returns whether a row was removed.
    pub fn delete_oauth_grant_named(&self, plugin_key: &str, name: &str) -> Result<bool> {
        let conn = self.lock();
        let removed = conn.execute(
            "DELETE FROM oauth_grants WHERE plugin_key = ?1 AND name = ?2",
            params![plugin_key, name],
        )?;
        Ok(removed > 0)
    }

    pub fn insert_oauth_flow(&self, flow: &OauthFlowRow) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO oauth_flows (flow_id, plugin_key, name, flow, state, code_verifier, redirect_uri, authorization_url, issuer, token_endpoint, revocation_endpoint, client_id, client_secret, resource, scope, device_code, user_code, verification_uri, interval_s, created_at, expires_at, status, next_poll_at, error)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24)",
            params![
                flow.flow_id,
                flow.plugin_key,
                flow.name,
                flow.flow,
                flow.state,
                flow.code_verifier,
                flow.redirect_uri,
                flow.authorization_url,
                flow.issuer,
                flow.token_endpoint,
                flow.revocation_endpoint,
                flow.client_id,
                flow.client_secret,
                flow.resource,
                flow.scope,
                flow.device_code,
                flow.user_code,
                flow.verification_uri,
                flow.interval_s,
                flow.created_at,
                flow.expires_at,
                flow.status,
                flow.next_poll_at,
                flow.error,
            ],
        )?;
        Ok(())
    }

    pub fn update_oauth_flow(&self, flow: &OauthFlowRow) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE oauth_flows SET
               state = ?2, code_verifier = ?3, redirect_uri = ?4, authorization_url = ?5,
               issuer = ?6, token_endpoint = ?7, revocation_endpoint = ?8, client_id = ?9,
               client_secret = ?10, resource = ?11, scope = ?12, device_code = ?13,
               user_code = ?14, verification_uri = ?15, interval_s = ?16, expires_at = ?17,
               status = ?18, next_poll_at = ?19, error = ?20
             WHERE flow_id = ?1",
            params![
                flow.flow_id,
                flow.state,
                flow.code_verifier,
                flow.redirect_uri,
                flow.authorization_url,
                flow.issuer,
                flow.token_endpoint,
                flow.revocation_endpoint,
                flow.client_id,
                flow.client_secret,
                flow.resource,
                flow.scope,
                flow.device_code,
                flow.user_code,
                flow.verification_uri,
                flow.interval_s,
                flow.expires_at,
                flow.status,
                flow.next_poll_at,
                flow.error,
            ],
        )?;
        Ok(())
    }

    pub fn get_oauth_flow(&self, flow_id: &str) -> Result<Option<OauthFlowRow>> {
        let conn = self.lock();
        let sql = format!(
            "SELECT {} FROM oauth_flows WHERE flow_id = ?1",
            OauthFlowRow::COLUMNS
        );
        Ok(conn
            .query_row(&sql, params![flow_id], OauthFlowRow::from_row)
            .optional()?)
    }

    pub fn get_oauth_flow_by_state(&self, state: &str) -> Result<Option<OauthFlowRow>> {
        let conn = self.lock();
        let sql = format!(
            "SELECT {} FROM oauth_flows WHERE state = ?1",
            OauthFlowRow::COLUMNS
        );
        Ok(conn
            .query_row(&sql, params![state], OauthFlowRow::from_row)
            .optional()?)
    }

    /// The most recent flow for one `(plugin_key, name)`, newest first.
    pub fn latest_oauth_flow(&self, plugin_key: &str, name: &str) -> Result<Option<OauthFlowRow>> {
        let conn = self.lock();
        let sql = format!(
            "SELECT {} FROM oauth_flows WHERE plugin_key = ?1 AND name = ?2 ORDER BY created_at DESC, flow_id DESC LIMIT 1",
            OauthFlowRow::COLUMNS
        );
        Ok(conn
            .query_row(&sql, params![plugin_key, name], OauthFlowRow::from_row)
            .optional()?)
    }

    /// Deletes every pending flow for `(plugin_key, name)`: a new start supersedes them.
    pub fn delete_pending_oauth_flows(&self, plugin_key: &str, name: &str) -> Result<usize> {
        let conn = self.lock();
        Ok(conn.execute(
            "DELETE FROM oauth_flows WHERE plugin_key = ?1 AND name = ?2 AND status = 'pending'",
            params![plugin_key, name],
        )?)
    }

    /// Deletes every flow row for a plugin (disconnect).
    pub fn delete_oauth_flows(&self, plugin_key: &str) -> Result<usize> {
        let conn = self.lock();
        Ok(conn.execute(
            "DELETE FROM oauth_flows WHERE plugin_key = ?1",
            params![plugin_key],
        )?)
    }

    /// Deletes every flow row for `(plugin_key, name)` except the newest one, kept as a
    /// durable cache of the registered `client_id` across disconnect/reconnect.
    pub fn delete_oauth_flows_except_latest(&self, plugin_key: &str, name: &str) -> Result<usize> {
        let conn = self.lock();
        Ok(conn.execute(
            "DELETE FROM oauth_flows WHERE plugin_key = ?1 AND name = ?2 AND flow_id NOT IN (SELECT flow_id FROM oauth_flows WHERE plugin_key = ?1 AND name = ?2 ORDER BY created_at DESC, flow_id DESC LIMIT 1)",
            params![plugin_key, name],
        )?)
    }

    /// Prunes flow rows created before `cutoff_ms` (1 h retention, D271), keeping the newest
    /// row per `(plugin_key, name)` as the registered-client cache.
    pub fn prune_oauth_flows(&self, cutoff_ms: i64) -> Result<usize> {
        let conn = self.lock();
        Ok(conn.execute(
            "DELETE FROM oauth_flows WHERE created_at < ?1 AND EXISTS (SELECT 1 FROM oauth_flows newer WHERE newer.plugin_key = oauth_flows.plugin_key AND newer.name = oauth_flows.name AND (newer.created_at > oauth_flows.created_at OR (newer.created_at = oauth_flows.created_at AND newer.flow_id > oauth_flows.flow_id)))",
            params![cutoff_ms],
        )?)
    }

    /// The names of the plugin's settings declared with kind `oauth`.
    pub fn oauth_setting_names(&self, plugin_key: &str) -> Result<Vec<String>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT name FROM settings WHERE plugin_key = ?1 AND kind = 'oauth' ORDER BY name ASC",
        )?;
        let rows = stmt.query_map(params![plugin_key], |row| row.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Remembers the plugin's descriptor `oauth` JSON (from `describe()`).
    pub fn remember_oauth_config(
        &self,
        plugin_key: &str,
        oauth_json: &str,
        now_ms: i64,
    ) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO oauth_configs (plugin_key, oauth_json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(plugin_key) DO UPDATE SET oauth_json = excluded.oauth_json, updated_at = excluded.updated_at",
            params![plugin_key, oauth_json, now_ms],
        )?;
        Ok(())
    }

    /// The remembered descriptor `oauth` JSON, if any.
    pub fn oauth_config(&self, plugin_key: &str) -> Result<Option<String>> {
        let conn = self.lock();
        Ok(conn
            .query_row(
                "SELECT oauth_json FROM oauth_configs WHERE plugin_key = ?1",
                params![plugin_key],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Clears the remembered descriptor `oauth` block (install/update without oauth).
    pub fn clear_oauth_config(&self, plugin_key: &str) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "DELETE FROM oauth_configs WHERE plugin_key = ?1",
            params![plugin_key],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rows::PluginRow;
    use atomic_router_shared::surface::{PluginSource, PluginStatus};

    fn db_with_plugin() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("router.sqlite3")).unwrap();
        db.insert_plugin(&PluginRow {
            id: "local:a".to_string(),
            plugin_key: "local:a".to_string(),
            slug: "local_a".to_string(),
            source: PluginSource::Local,
            source_ref: "/tmp/a.wasm".to_string(),
            version: None,
            sha256: "00".to_string(),
            status: PluginStatus::Active,
            status_error: None,
            contract: "atomic-router:provider@0.4.0".to_string(),
            hosts: vec![],
            installed_at: 1,
            updated_at: 1,
            described_at: 1,
            dependencies: vec![],
            catalog_ttl_s: 0,
            synced_at: 0,
            sync_error: None,
            descriptor_hash: String::new(),
            descriptor_json: None,
        })
        .unwrap();
        (dir, db)
    }

    fn grant(name: &str) -> OauthGrantRow {
        OauthGrantRow {
            plugin_key: "local:a".to_string(),
            name: name.to_string(),
            issuer: None,
            token_endpoint: "https://auth.test/token".to_string(),
            revocation_endpoint: None,
            registration_endpoint: None,
            client_id: "c".to_string(),
            client_secret: None,
            redirect_uri: "http://127.0.0.1/cb".to_string(),
            resource: None,
            scope: None,
            token_type: "Bearer".to_string(),
            access_token: Some("a".to_string()),
            refresh_token: None,
            expires_at: None,
            status: "connected".to_string(),
            connected_at: 1,
            updated_at: 1,
            last_error: None,
        }
    }

    fn flow(id: &str, name: &str, created_at: i64) -> OauthFlowRow {
        OauthFlowRow {
            flow_id: id.to_string(),
            plugin_key: "local:a".to_string(),
            name: name.to_string(),
            flow: "authorization_code".to_string(),
            state: None,
            code_verifier: None,
            redirect_uri: None,
            authorization_url: None,
            issuer: None,
            token_endpoint: "https://auth.test/token".to_string(),
            revocation_endpoint: None,
            client_id: "c".to_string(),
            client_secret: None,
            resource: None,
            scope: None,
            device_code: None,
            user_code: None,
            verification_uri: None,
            interval_s: None,
            created_at,
            expires_at: created_at + 1,
            status: "connected".to_string(),
            next_poll_at: None,
            error: None,
        }
    }

    #[test]
    fn delete_named_keeps_other_grant_and_prune_keeps_newest_flow() {
        let (_dir, db) = db_with_plugin();
        db.upsert_oauth_grant(&grant("one")).unwrap();
        db.upsert_oauth_grant(&grant("two")).unwrap();
        assert!(db.delete_oauth_grant_named("local:a", "one").unwrap());
        assert!(db.get_oauth_grant("local:a", "one").unwrap().is_none());
        assert!(db.get_oauth_grant("local:a", "two").unwrap().is_some());

        db.insert_oauth_flow(&flow("f1", "two", 1)).unwrap();
        db.insert_oauth_flow(&flow("f2", "two", 2)).unwrap();
        db.prune_oauth_flows(100).unwrap();
        assert!(db.get_oauth_flow("f1").unwrap().is_none());
        assert!(db.get_oauth_flow("f2").unwrap().is_some());
        db.delete_oauth_flows_except_latest("local:a", "two")
            .unwrap();
        assert!(db.get_oauth_flow("f2").unwrap().is_some());
    }
}
