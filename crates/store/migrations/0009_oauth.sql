CREATE TABLE oauth_grants (
  plugin_key             TEXT NOT NULL REFERENCES plugins(plugin_key) ON DELETE CASCADE,
  name                   TEXT NOT NULL,
  issuer                 TEXT,
  token_endpoint         TEXT NOT NULL,
  revocation_endpoint    TEXT,
  registration_endpoint  TEXT,
  client_id              TEXT NOT NULL,
  client_secret          TEXT,
  redirect_uri           TEXT NOT NULL,
  resource               TEXT,
  scope                  TEXT,
  token_type             TEXT NOT NULL DEFAULT 'Bearer',
  access_token           TEXT,
  refresh_token          TEXT,
  expires_at             INTEGER,
  status                 TEXT NOT NULL,
  connected_at           INTEGER NOT NULL,
  updated_at             INTEGER NOT NULL,
  last_error             TEXT,
  PRIMARY KEY (plugin_key, name)
);
CREATE TABLE oauth_flows (
  flow_id             TEXT PRIMARY KEY,
  plugin_key          TEXT NOT NULL REFERENCES plugins(plugin_key) ON DELETE CASCADE,
  name                TEXT NOT NULL,
  flow                TEXT NOT NULL,
  state               TEXT,
  code_verifier       TEXT,
  redirect_uri        TEXT,
  authorization_url   TEXT,
  issuer              TEXT,
  token_endpoint      TEXT NOT NULL,
  revocation_endpoint TEXT,
  client_id           TEXT NOT NULL,
  client_secret       TEXT,
  resource            TEXT,
  scope               TEXT,
  device_code         TEXT,
  user_code           TEXT,
  verification_uri    TEXT,
  interval_s          INTEGER,
  created_at          INTEGER NOT NULL,
  expires_at          INTEGER NOT NULL,
  status              TEXT NOT NULL,
  next_poll_at        INTEGER,
  error               TEXT
);
CREATE UNIQUE INDEX oauth_flows_state ON oauth_flows(state) WHERE state IS NOT NULL;
-- D271: the plugin's descriptor `oauth` block, remembered from describe() so the host
-- manager can start flows without re-describing the wasm on every call.
CREATE TABLE oauth_configs (
  plugin_key TEXT PRIMARY KEY REFERENCES plugins(plugin_key) ON DELETE CASCADE,
  oauth_json TEXT NOT NULL,
  updated_at INTEGER NOT NULL
);
