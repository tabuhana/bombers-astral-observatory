-- Who is in which lobby, so it's still there after Astral starts again. What is said in
-- one is never here.
CREATE TABLE lobbies (
    id TEXT PRIMARY KEY,
    game TEXT NOT NULL,
    version TEXT NOT NULL,
    seats INTEGER NOT NULL,
    waits INTEGER NOT NULL,
    moves INTEGER NOT NULL,
    running INTEGER NOT NULL,
    host TEXT NOT NULL REFERENCES people,
    number INTEGER NOT NULL
) STRICT, WITHOUT ROWID;

-- `came` is their place in the line for hosting. `away` is since when. `chair` says which
-- of their programs has the place.
CREATE TABLE in_lobby (
    lobby TEXT NOT NULL REFERENCES lobbies ON DELETE CASCADE,
    person TEXT NOT NULL REFERENCES people,
    came INTEGER NOT NULL,
    chair TEXT NOT NULL,
    seat INTEGER,
    away INTEGER,
    PRIMARY KEY (lobby, person)
) STRICT, WITHOUT ROWID;

CREATE TABLE invites (
    lobby TEXT NOT NULL REFERENCES lobbies ON DELETE CASCADE,
    person TEXT NOT NULL REFERENCES people,
    asker TEXT NOT NULL REFERENCES people,
    since INTEGER NOT NULL,
    declined INTEGER NOT NULL,
    PRIMARY KEY (lobby, person)
) STRICT, WITHOUT ROWID;

-- The host's own copy of a match, for whoever hosts next.
CREATE TABLE matches (
    lobby TEXT PRIMARY KEY REFERENCES lobbies ON DELETE CASCADE,
    number INTEGER NOT NULL,
    version INTEGER NOT NULL,
    block TEXT NOT NULL
) STRICT, WITHOUT ROWID;
