-- `role` is 'owner', 'admin' or nothing. `space` is how many bytes someone may keep here,
-- when that isn't what everyone gets.
ALTER TABLE people ADD COLUMN role TEXT;
ALTER TABLE people ADD COLUMN space INTEGER;
CREATE UNIQUE INDEX one_owner ON people (role) WHERE role = 'owner';

CREATE TABLE settings (
    what TEXT PRIMARY KEY,
    number INTEGER NOT NULL
) STRICT, WITHOUT ROWID;

INSERT INTO settings VALUES ('space', 1073741824);

-- Every file someone has in the bucket. A picture from before this has no size yet.
CREATE TABLE files (
    file TEXT PRIMARY KEY,
    person TEXT NOT NULL REFERENCES people,
    what TEXT NOT NULL,
    size INTEGER
) STRICT, WITHOUT ROWID;

CREATE INDEX files_of ON files (person);

INSERT INTO files (file, person, what)
    SELECT person || '/' || text, person, what FROM profile WHERE what IN ('picture', 'banner');

-- All that counts as someone's space. A file that only waits to be deleted doesn't, so
-- making room works at once.
CREATE VIEW takes AS
    SELECT person, what, size FROM files
    WHERE NOT EXISTS (
        SELECT 1 FROM leaving WHERE leaving.file = files.file AND after <= unixepoch()
    )
    UNION ALL
    SELECT host, 'saved matches', octet_length(block) FROM matches
    JOIN lobbies ON lobbies.id = matches.lobby;
