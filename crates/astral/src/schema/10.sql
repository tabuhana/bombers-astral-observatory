-- Calls that are going on, so they are still there after Astral starts again. `since` is
-- when a second one came in. `seen` is when Astral last looked, every few seconds.
CREATE TABLE calls (
    id TEXT PRIMARY KEY,
    video INTEGER NOT NULL,
    since INTEGER,
    seen INTEGER NOT NULL
) STRICT, WITHOUT ROWID;

-- `chair` says which of their programs has the place. `came` is in thousandths of a
-- second. `away` is since when their line is gone.
CREATE TABLE in_call (
    person TEXT PRIMARY KEY REFERENCES people,
    call TEXT NOT NULL REFERENCES calls ON DELETE CASCADE,
    chair TEXT NOT NULL,
    came INTEGER NOT NULL,
    away INTEGER
) STRICT, WITHOUT ROWID;

-- `answer` is `waits`, `refused`, or `picked-up` with `since`. One that was picked up
-- stays until the two aren't in the call together any more.
CREATE TABLE rings (
    call TEXT NOT NULL REFERENCES calls ON DELETE CASCADE,
    asked TEXT NOT NULL REFERENCES people,
    asker TEXT NOT NULL REFERENCES people,
    until INTEGER NOT NULL,
    answer TEXT NOT NULL,
    since INTEGER,
    PRIMARY KEY (call, asked)
) STRICT, WITHOUT ROWID;

-- What's left of a call is a message without words, by whoever called: `call` is `voice`
-- or `video`, `lasted` is in seconds, or missing when nobody picked up. `known` says that
-- the friend doesn't have to be told, as they picked up or said no.
ALTER TABLE messages ADD COLUMN call TEXT;
ALTER TABLE messages ADD COLUMN lasted INTEGER;
ALTER TABLE messages ADD COLUMN known INTEGER NOT NULL DEFAULT 0;
