-- Chats between friends. `pair` is both ids, the lower first, so two people have one chat.
-- `changed` counts what happens in it, and is never used for the order.
CREATE TABLE chats (
    id INTEGER PRIMARY KEY,
    pair TEXT NOT NULL UNIQUE,
    changed INTEGER NOT NULL DEFAULT 0
) STRICT;

-- `read` is the `at` of the last message they read. `shown` is what the others are told
-- of that: it stays behind while someone is hidden.
CREATE TABLE in_chat (
    person TEXT NOT NULL REFERENCES people,
    chat INTEGER NOT NULL REFERENCES chats,
    read INTEGER NOT NULL DEFAULT 0,
    shown INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (person, chat)
) STRICT, WITHOUT ROWID;

-- `at` is when Astral took it, in thousandths of a second, one higher when that one is
-- taken, and never changes. `mark` is what the writer's `cup` calls it, so that sending
-- twice gives one. What it says is only in `sealed` and `reactions`, which are encrypted.
-- A deleted one has neither.
CREATE TABLE messages (
    chat INTEGER NOT NULL REFERENCES chats,
    at INTEGER NOT NULL,
    writer TEXT NOT NULL REFERENCES people,
    mark TEXT NOT NULL,
    changed INTEGER NOT NULL,
    sealed BLOB,
    reactions BLOB,
    reply INTEGER,
    edited INTEGER NOT NULL DEFAULT 0,
    pinned INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (chat, at)
) STRICT, WITHOUT ROWID;

CREATE UNIQUE INDEX sent_once ON messages (writer, chat, mark);
CREATE INDEX pins ON messages (chat, at) WHERE pinned;

-- A picture or a file in a message. One that waits for its message has no `chat` and no
-- `at`, and is in `leaving` for as long. Only a file has `until`, and its name is with the
-- words. What lies in the bucket is encrypted.
CREATE TABLE message_files (
    version TEXT PRIMARY KEY,
    file TEXT NOT NULL UNIQUE,
    person TEXT NOT NULL REFERENCES people,
    chat INTEGER,
    at INTEGER,
    size INTEGER NOT NULL,
    wide INTEGER,
    high INTEGER,
    until INTEGER,
    FOREIGN KEY (chat, at) REFERENCES messages
) STRICT, WITHOUT ROWID;

CREATE UNIQUE INDEX file_of ON message_files (chat, at);

CREATE TRIGGER message_file_gone AFTER DELETE ON message_files
BEGIN
    INSERT OR REPLACE INTO leaving (file, after) VALUES (OLD.file, 0);
END;

-- Says whether the key is the one that everything here was encrypted with.
CREATE TABLE key_check (
    one INTEGER PRIMARY KEY CHECK (one = 1),
    sealed BLOB NOT NULL
) STRICT;

-- Every time messages were handed over, written down before they were.
CREATE TABLE handed_over (
    at INTEGER NOT NULL,
    person TEXT NOT NULL,
    with_person TEXT,
    since TEXT,
    until TEXT,
    why TEXT,
    messages INTEGER NOT NULL
) STRICT;

DROP VIEW takes;
CREATE VIEW takes AS
    SELECT person, what, size FROM files
    WHERE NOT EXISTS (
        SELECT 1 FROM leaving WHERE leaving.file = files.file AND after <= unixepoch()
    )
    UNION ALL
    SELECT host, 'saved matches', octet_length(block) FROM matches
    JOIN lobbies ON lobbies.id = matches.lobby
    UNION ALL
    SELECT writer, 'messages', octet_length(sealed) FROM messages WHERE sealed IS NOT NULL;
