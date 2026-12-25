-- People may sign in with an email and a password beside a passkey, and what applications hold
-- (sessions, codes and tokens) is kept in tables of its own. The table oidc, where the first
-- version kept those, stays as it was: only that version reads it.

ALTER TABLE people ADD COLUMN password_hash TEXT;
ALTER TABLE people ADD COLUMN password_at INTEGER;
CREATE UNIQUE INDEX people_email ON people (lower(email)) WHERE email IS NOT NULL;

-- When whoever uses the device last showed who they are, and from which address.
ALTER TABLE devices ADD COLUMN proven_at INTEGER;
ALTER TABLE devices ADD COLUMN ip TEXT;

-- Whether a passkey can be synced at all. Unknown for the ones made before this step.
ALTER TABLE passkeys ADD COLUMN backup_eligible INTEGER;

-- Only a hash of each client secret from now on.
ALTER TABLE apps ADD COLUMN secret_hash BLOB;

CREATE TABLE settings (
  name TEXT PRIMARY KEY,
  value TEXT NOT NULL
);

-- One device signed in to one application. Whatever the application holds hangs on this row, and
-- this row on the device and the person: deleting any of them ends it all.
CREATE TABLE app_sessions (
  sid TEXT PRIMARY KEY,
  device_id TEXT NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
  person_id TEXT NOT NULL REFERENCES people (id) ON DELETE CASCADE,
  app_id TEXT NOT NULL REFERENCES apps (id) ON DELETE CASCADE,
  created_at INTEGER NOT NULL,
  UNIQUE (device_id, app_id)
);
CREATE INDEX app_sessions_person ON app_sessions (person_id);
CREATE INDEX app_sessions_app ON app_sessions (app_id);

-- An authorization code, for a minute and one use. A used one stays until it expires, to notice
-- a second use.
CREATE TABLE codes (
  hash BLOB PRIMARY KEY,
  sid TEXT NOT NULL REFERENCES app_sessions (sid) ON DELETE CASCADE,
  redirect_uri TEXT NOT NULL,
  challenge TEXT NOT NULL,
  scope TEXT NOT NULL,
  nonce TEXT,
  expires_at INTEGER NOT NULL,
  used_at INTEGER
);
CREATE INDEX codes_sid ON codes (sid);

-- Access and refresh tokens. A refresh token that was replaced stays until it expires, to notice
-- if someone uses it again.
CREATE TABLE tokens (
  hash BLOB PRIMARY KEY,
  kind TEXT NOT NULL,
  sid TEXT NOT NULL REFERENCES app_sessions (sid) ON DELETE CASCADE,
  scope TEXT NOT NULL,
  issued_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL,
  used_at INTEGER
);
CREATE INDEX tokens_sid ON tokens (sid);
CREATE INDEX events_at ON events (at);
