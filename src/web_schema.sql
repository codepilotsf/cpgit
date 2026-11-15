CREATE TABLE web_accounts(user_id TEXT PRIMARY KEY REFERENCES users(id), email TEXT NOT NULL UNIQUE);
CREATE TABLE web_challenges(id_hash TEXT PRIMARY KEY, user_id TEXT NOT NULL REFERENCES users(id), user_version INTEGER NOT NULL, code_hash TEXT NOT NULL, expires_at INTEGER NOT NULL, attempts INTEGER NOT NULL DEFAULT 0, delivered INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL);
CREATE INDEX web_challenge_user ON web_challenges(user_id,created_at);
CREATE TABLE web_sessions(id_hash TEXT PRIMARY KEY, user_id TEXT NOT NULL REFERENCES users(id), user_version INTEGER NOT NULL, expires_at INTEGER NOT NULL, revoked_at INTEGER, created_at INTEGER NOT NULL);
CREATE TABLE web_login_limits(bucket TEXT PRIMARY KEY, window INTEGER NOT NULL, attempts INTEGER NOT NULL);
CREATE TABLE web_uploads(id TEXT PRIMARY KEY, user_id TEXT NOT NULL REFERENCES users(id), manifest TEXT NOT NULL, expected_bytes INTEGER NOT NULL CHECK(expected_bytes>=0), received_bytes INTEGER NOT NULL DEFAULT 0 CHECK(received_bytes>=0 AND received_bytes<=expected_bytes), finished INTEGER NOT NULL DEFAULT 0 CHECK(finished IN(0,1)), created_at INTEGER NOT NULL, last_activity INTEGER NOT NULL);
