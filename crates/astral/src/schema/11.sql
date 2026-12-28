-- `id` is what a device is called without showing its key. One that wasn't used for `lasts`
-- seconds is signed out, and at `until` in any case. `own` is the theme that a browser
-- wears for itself.
ALTER TABLE sessions ADD COLUMN id TEXT;
ALTER TABLE sessions ADD COLUMN lasts INTEGER NOT NULL DEFAULT 2592000;
ALTER TABLE sessions ADD COLUMN until INTEGER;
ALTER TABLE sessions ADD COLUMN own TEXT NOT NULL DEFAULT '';
UPDATE sessions SET id = lower(hex(randomblob(8)));
CREATE UNIQUE INDEX device ON sessions (id);

-- Whether their wallpapers may be here.
ALTER TABLE people ADD COLUMN wallpapers INTEGER NOT NULL DEFAULT 0;

-- What a theme says is only in `sealed`, which is encrypted, and `mark` is the fingerprint
-- of it. A deleted one has neither, and its key stays. The one they wear has the key `worn`
-- and `picked`, which is in thousandths of a second. `small` and `large` are the marks of
-- its pictures.
CREATE TABLE themes (
    person TEXT NOT NULL REFERENCES people,
    key TEXT NOT NULL,
    mark TEXT,
    sealed BLOB,
    wallpaper TEXT NOT NULL DEFAULT 'not-sent'
        CHECK (wallpaper IN ('not-sent', 'none', 'there')),
    small TEXT,
    large TEXT,
    picked INTEGER,
    PRIMARY KEY (person, key)
) STRICT, WITHOUT ROWID;

-- `mark` is the fingerprint of the picture. What lies in the bucket is encrypted. One that
-- no theme has is in `leaving`.
CREATE TABLE wallpapers (
    person TEXT NOT NULL REFERENCES people,
    mark TEXT NOT NULL,
    file TEXT NOT NULL UNIQUE,
    there INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (person, mark)
) STRICT, WITHOUT ROWID;

-- What someone put up from a phone, until one of their computers has it. `id` is made by
-- the phone, and `made` is by its clock, both times in thousandths of a second. What it
-- says is only in `sealed`, which is encrypted. `holder` is the device that fetches it,
-- alone until `held`. After that only `done` is left of it, so that it isn't taken twice.
CREATE TABLE quick_notes (
    person TEXT NOT NULL REFERENCES people,
    id TEXT NOT NULL,
    device TEXT NOT NULL,
    from_name TEXT NOT NULL,
    made INTEGER NOT NULL,
    came INTEGER NOT NULL,
    sealed BLOB,
    whole INTEGER NOT NULL DEFAULT 0,
    holder TEXT,
    held INTEGER,
    done INTEGER,
    taken_back INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (person, id)
) STRICT, WITHOUT ROWID;

CREATE TABLE quick_files (
    person TEXT NOT NULL,
    note TEXT NOT NULL,
    part TEXT NOT NULL,
    kind TEXT NOT NULL,
    size INTEGER NOT NULL,
    file TEXT NOT NULL UNIQUE,
    there INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (person, note, part),
    FOREIGN KEY (person, note) REFERENCES quick_notes ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

CREATE TRIGGER quick_file_gone AFTER DELETE ON quick_files
BEGIN
    INSERT OR REPLACE INTO leaving (file, after) VALUES (OLD.file, 0);
END;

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
    SELECT writer, 'messages', octet_length(sealed) FROM messages WHERE sealed IS NOT NULL
    UNION ALL
    SELECT person, 'quick notes', octet_length(sealed) FROM quick_notes
    WHERE sealed IS NOT NULL;
