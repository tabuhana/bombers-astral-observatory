CREATE TABLE list (made INTEGER NOT NULL) STRICT;

CREATE TABLE towns (
    number INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    region TEXT NOT NULL,
    region_code TEXT NOT NULL,
    -- Tokyo is in Tokyo, which nobody needs to hear twice.
    region_same INTEGER NOT NULL,
    country TEXT NOT NULL,
    country_code TEXT NOT NULL,
    timezone TEXT NOT NULL,
    latitude REAL NOT NULL,
    longitude REAL NOT NULL,
    people INTEGER NOT NULL,
    part_of_one INTEGER NOT NULL
) STRICT;
CREATE INDEX towns_latitude ON towns (latitude);

-- Every name a town has, in every language, in small letters.
CREATE TABLE names (
    name TEXT NOT NULL,
    town INTEGER NOT NULL,
    PRIMARY KEY (name, town)
) STRICT, WITHOUT ROWID;
