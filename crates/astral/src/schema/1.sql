CREATE TABLE people (
    id TEXT PRIMARY KEY,
    discord TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    joined INTEGER NOT NULL
) STRICT, WITHOUT ROWID;

-- One for each device someone is signed in on. Only the key's fingerprint is
-- kept, so this file can't be used to sign in as anyone.
CREATE TABLE sessions (
    key TEXT PRIMARY KEY,
    person TEXT NOT NULL REFERENCES people,
    device TEXT NOT NULL,
    kind TEXT NOT NULL,
    made INTEGER NOT NULL,
    used INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
