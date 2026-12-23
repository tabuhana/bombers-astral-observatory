-- What people say about themselves, one row for each thing.
CREATE TABLE profile (
    person TEXT NOT NULL REFERENCES people,
    what TEXT NOT NULL,
    text TEXT NOT NULL,
    place TEXT,
    everyone INTEGER NOT NULL,
    PRIMARY KEY (person, what)
) STRICT, WITHOUT ROWID;

CREATE TABLE friend_groups (
    id TEXT PRIMARY KEY,
    person TEXT NOT NULL REFERENCES people,
    name TEXT NOT NULL COLLATE NOCASE,
    UNIQUE (person, name)
) STRICT, WITHOUT ROWID;

CREATE TABLE members (
    in_group TEXT NOT NULL REFERENCES friend_groups ON DELETE CASCADE,
    friend TEXT NOT NULL REFERENCES people,
    PRIMARY KEY (in_group, friend)
) STRICT, WITHOUT ROWID;

-- Which groups see what, on top of `everyone`.
CREATE TABLE shown (
    person TEXT NOT NULL,
    what TEXT NOT NULL,
    in_group TEXT NOT NULL REFERENCES friend_groups ON DELETE CASCADE,
    PRIMARY KEY (person, what, in_group),
    FOREIGN KEY (person, what) REFERENCES profile ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
