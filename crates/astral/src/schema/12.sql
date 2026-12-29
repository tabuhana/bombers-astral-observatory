-- An account that came from the old server doesn't need a Discord one. It `waits` until
-- somebody signs in to it, and only so long does it follow the old one.
ALTER TABLE people ALTER COLUMN discord DROP NOT NULL;
ALTER TABLE people ADD COLUMN waits INTEGER NOT NULL DEFAULT 0;

CREATE TRIGGER waits_no_more AFTER INSERT ON sessions
BEGIN
    UPDATE people SET waits = 0 WHERE id = NEW.person;
END;

-- What the old server said last, so that only what changed there since then counts. `id`
-- is always its own. `picture` and `banner` say which one of theirs was brought.
CREATE TABLE old_people (
    id TEXT PRIMARY KEY,
    person TEXT NOT NULL UNIQUE REFERENCES people,
    picture TEXT,
    banner TEXT
) STRICT, WITHOUT ROWID;

-- `made` says that a block came with it, and wasn't here before. What two people became
-- here after `seen` isn't what the old server knew of, so it isn't undone with it.
CREATE TABLE old_pairs (
    one TEXT NOT NULL,
    other TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('pending', 'accepted', 'blocked')),
    by TEXT NOT NULL,
    made INTEGER NOT NULL,
    seen INTEGER NOT NULL,
    PRIMARY KEY (one, other)
) STRICT, WITHOUT ROWID;

-- `sealed` is what the old server said last of its reactions, its pin and its edits.
-- `answers` is what it answers, while that isn't here.
CREATE TABLE old_messages (
    id TEXT PRIMARY KEY,
    chat INTEGER NOT NULL,
    at INTEGER NOT NULL,
    sealed BLOB,
    answers TEXT,
    UNIQUE (chat, at),
    FOREIGN KEY (chat, at) REFERENCES messages
) STRICT, WITHOUT ROWID;

CREATE INDEX old_answers ON old_messages (answers) WHERE answers IS NOT NULL;

CREATE TRIGGER old_message_deleted AFTER UPDATE OF sealed ON messages
WHEN NEW.sealed IS NULL
BEGIN
    UPDATE old_messages SET sealed = NULL WHERE chat = NEW.chat AND at = NEW.at;
END;

-- How far the copy got. `whole` is 1 once everything was brought.
CREATE TABLE old_server (
    one INTEGER PRIMARY KEY CHECK (one = 1),
    upto INTEGER NOT NULL,
    whole INTEGER NOT NULL
) STRICT;

INSERT INTO old_server VALUES (1, 0, 0);
