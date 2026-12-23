-- What they want friends to see while they are connected.
ALTER TABLE people ADD COLUMN status TEXT NOT NULL DEFAULT 'online'
    CHECK (status IN ('online', 'away', 'dnd', 'offline'));
