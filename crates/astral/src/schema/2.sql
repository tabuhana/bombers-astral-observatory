-- How people find each other: there is no other way.
ALTER TABLE people ADD COLUMN code TEXT NOT NULL DEFAULT '';
UPDATE people SET code = printf('%04d-%04d-%04d-%04d',
    abs(random() % 10000), abs(random() % 10000),
    abs(random() % 10000), abs(random() % 10000));
CREATE UNIQUE INDEX people_code ON people (code);

CREATE TABLE requests (
    asker TEXT NOT NULL REFERENCES people,
    asked TEXT NOT NULL REFERENCES people,
    since INTEGER NOT NULL,
    PRIMARY KEY (asker, asked)
) STRICT, WITHOUT ROWID;
CREATE INDEX requests_asked ON requests (asked);

-- Two rows for every friendship, one from each side.
CREATE TABLE friends (
    person TEXT NOT NULL REFERENCES people,
    friend TEXT NOT NULL REFERENCES people,
    since INTEGER NOT NULL,
    PRIMARY KEY (person, friend)
) STRICT, WITHOUT ROWID;

CREATE TABLE blocks (
    person TEXT NOT NULL REFERENCES people,
    blocked TEXT NOT NULL REFERENCES people,
    since INTEGER NOT NULL,
    PRIMARY KEY (person, blocked)
) STRICT, WITHOUT ROWID;
