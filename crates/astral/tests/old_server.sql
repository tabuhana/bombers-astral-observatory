-- The part of today's server's data that the copy reads, as its own steps make it, with made-up people.
SET timezone = 'UTC';
CREATE TABLE users (
    id TEXT PRIMARY KEY,
    username TEXT NOT NULL,
    username_canonical TEXT NOT NULL UNIQUE,
    password_hash TEXT,
    friend_code TEXT NOT NULL UNIQUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    banned_at TIMESTAMPTZ,
    ban_reason TEXT NOT NULL DEFAULT '',
    discord_id TEXT UNIQUE
);
CREATE TABLE friendships (
    user_a_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    user_b_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    state TEXT NOT NULL,
    requested_by TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (user_a_id, user_b_id)
);
CREATE TABLE profiles (
    user_id TEXT PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    display_name TEXT NOT NULL DEFAULT '',
    birthday TEXT,
    country TEXT NOT NULL DEFAULT '',
    timezone TEXT NOT NULL DEFAULT '',
    visibility TEXT NOT NULL DEFAULT 'friends',
    avatar_crop_x REAL NOT NULL DEFAULT 50,
    avatar_crop_y REAL NOT NULL DEFAULT 50,
    avatar_crop_scale REAL NOT NULL DEFAULT 1,
    banner_crop_x REAL NOT NULL DEFAULT 50,
    banner_crop_y REAL NOT NULL DEFAULT 50,
    banner_crop_scale REAL NOT NULL DEFAULT 1
);
CREATE TABLE user_media (
    user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    content_type TEXT NOT NULL,
    size_bytes BIGINT NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (user_id, kind)
);
CREATE SEQUENCE messages_seq;
CREATE TABLE messages (
    id TEXT PRIMARY KEY,
    sender_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    recipient_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    body TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    seq BIGINT NOT NULL DEFAULT nextval('messages_seq'),
    edited_at TIMESTAMPTZ,
    deleted_at TIMESTAMPTZ,
    nonce TEXT,
    reply_to_id TEXT REFERENCES messages (id) ON DELETE SET NULL,
    pinned_at TIMESTAMPTZ,
    pinned_by TEXT REFERENCES users (id) ON DELETE SET NULL,
    kind TEXT NOT NULL DEFAULT 'text',
    payload JSONB
);
CREATE TABLE message_reactions (
    message_id TEXT NOT NULL REFERENCES messages (id) ON DELETE CASCADE,
    user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    emoji TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (message_id, user_id, emoji)
);
CREATE TABLE message_reads (
    user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    peer_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    last_read_at TIMESTAMPTZ NOT NULL,
    last_read_id TEXT,
    PRIMARY KEY (user_id, peer_id)
);

INSERT INTO users (id, username, username_canonical, friend_code, created_at, banned_at, discord_id)
VALUES
    ('1A', 'Anju', 'anju', '0000-0000-0000-0001', to_timestamp(1790000000.9), NULL, '7'),
    ('2B', 'Kafei', 'kafei', '0000-0000-0000-0002', to_timestamp(1790000000), NULL, '8'),
    ('3C', 'Cremia', 'cremia', '0000-0000-0000-0003', to_timestamp(1790000000), NOW(), NULL);
INSERT INTO friendships (user_a_id, user_b_id, state, requested_by) VALUES
    ('1A', '2B', 'accepted', '1A'), ('1A', '3C', 'blocked', '3C');
INSERT INTO profiles (user_id, birthday, timezone, visibility, avatar_crop_x, avatar_crop_scale)
VALUES ('1A', '03-14', 'Asia/Tokyo', 'private', 20, 1.5);
INSERT INTO user_media (user_id, kind, content_type, size_bytes, updated_at) VALUES
    ('1A', 'avatar', 'image/png', 5, to_timestamp(1790000000.5)),
    ('3C', 'avatar', 'image/png', 5, NOW());
INSERT INTO messages (id, sender_id, recipient_id, body, created_at) VALUES
    ('m1', '1A', '2B', 'one', to_timestamp(1790000001));
INSERT INTO messages (id, sender_id, recipient_id, body, reply_to_id, pinned_at) VALUES
    ('m2', '2B', '1A', E'two\nlines "and" a \\ 🎂', 'm1', NOW());
INSERT INTO messages (id, sender_id, recipient_id, body, kind) VALUES
    ('m3', '1A', '2B', 'Come and play', 'invite');
INSERT INTO messages (id, sender_id, recipient_id, body, kind, deleted_at) VALUES
    ('m4', '1A', '2B', '', 'image', NOW());
UPDATE messages SET edited_at = to_timestamp(1790000003), seq = nextval('messages_seq')
WHERE id = 'm1';
INSERT INTO message_reactions (message_id, user_id, emoji, created_at) VALUES
    ('m2', '1A', '👍', to_timestamp(1790000005)), ('m2', '2B', '👍', to_timestamp(1790000004));
INSERT INTO message_reads VALUES
    ('1A', '2B', NOW(), 'm2'), ('2B', '1A', to_timestamp(1790000001), NULL);
