-- A nameplate, a decoration and a frame can be a name from Bombers' own set, or a picture
-- like the other two. Only a picture has a dot in it.
DROP TRIGGER picture_taken_off;
CREATE TRIGGER picture_taken_off AFTER DELETE ON profile
WHEN OLD.what IN ('picture', 'banner', 'nameplate', 'decoration', 'frame')
    AND OLD.text LIKE '%.%'
BEGIN
    INSERT OR REPLACE INTO leaving (file, after) VALUES (OLD.person || '/' || OLD.text, 0);
END;

DROP TRIGGER picture_replaced;
CREATE TRIGGER picture_replaced AFTER UPDATE OF text ON profile
WHEN OLD.what IN ('picture', 'banner', 'nameplate', 'decoration', 'frame')
    AND OLD.text LIKE '%.%' AND OLD.text <> NEW.text
BEGIN
    INSERT OR REPLACE INTO leaving (file, after) VALUES (OLD.person || '/' || OLD.text, 0);
END;
