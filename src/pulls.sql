CREATE TABLE pull_requests (
 repository_id TEXT NOT NULL REFERENCES repositories(id),
 number INTEGER NOT NULL, author_id TEXT NOT NULL REFERENCES users(id),
 source TEXT NOT NULL, target TEXT NOT NULL,
 title TEXT NOT NULL, body TEXT NOT NULL,
 state TEXT NOT NULL DEFAULT 'open' CHECK(state IN ('open','merged','closed')),
 version INTEGER NOT NULL DEFAULT 1, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
 head TEXT NOT NULL, target_oid TEXT NOT NULL, base TEXT NOT NULL,
 merged_by TEXT REFERENCES users(id), merged_at INTEGER, result TEXT,
 PRIMARY KEY(repository_id,number)
);
CREATE UNIQUE INDEX open_pair ON pull_requests(repository_id,source,target) WHERE state='open';
CREATE INDEX pull_list ON pull_requests(repository_id,state,number);
CREATE TABLE pull_events (
 id INTEGER PRIMARY KEY, repository_id TEXT NOT NULL, number INTEGER NOT NULL,
 actor TEXT NOT NULL REFERENCES users(id), action TEXT NOT NULL, body TEXT NOT NULL,
 head TEXT, target_oid TEXT, created_at INTEGER NOT NULL,
 FOREIGN KEY(repository_id,number) REFERENCES pull_requests ON DELETE CASCADE
);
CREATE INDEX conversation ON pull_events(repository_id,number,id);
CREATE INDEX decisions ON pull_events(repository_id,number,head,target_oid,actor,id)
 WHERE action IN ('approve','request_changes');
-- A NULL response is the durable admission fence for an unfinished ref update.
CREATE TABLE pull_receipts (
 repository_id TEXT NOT NULL, number INTEGER NOT NULL,
 actor TEXT NOT NULL, key TEXT NOT NULL, digest TEXT NOT NULL,
 caller TEXT NOT NULL, correlation TEXT NOT NULL, response TEXT,
 PRIMARY KEY(actor,key),
 FOREIGN KEY(repository_id,number) REFERENCES pull_requests ON DELETE CASCADE
);
CREATE UNIQUE INDEX merging ON pull_receipts(repository_id) WHERE response IS NULL;
