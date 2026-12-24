-- Files in the bucket that nobody's profile has, to delete once `after` has passed.
CREATE TABLE leaving (
    file TEXT PRIMARY KEY,
    after INTEGER NOT NULL
) STRICT, WITHOUT ROWID;

-- However a picture leaves a profile, its file is never forgotten.
CREATE TRIGGER picture_taken_off AFTER DELETE ON profile
WHEN OLD.what IN ('picture', 'banner')
BEGIN
    INSERT OR REPLACE INTO leaving (file, after) VALUES (OLD.person || '/' || OLD.text, 0);
END;

CREATE TRIGGER picture_replaced AFTER UPDATE OF text ON profile
WHEN OLD.what IN ('picture', 'banner') AND OLD.text <> NEW.text
BEGIN
    INSERT OR REPLACE INTO leaving (file, after) VALUES (OLD.person || '/' || OLD.text, 0);
END;
