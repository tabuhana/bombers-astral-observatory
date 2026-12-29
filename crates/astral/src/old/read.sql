-- Everything the copy needs of today's server, a line of JSON for each. It can't write.
\set QUIET on
SET client_encoding = 'UTF8';
SET statement_timeout = '60s';
BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY;

SELECT json_build_object(
    'is', 'person',
    'id', u.id,
    'discord', u.discord_id,
    'name', u.username,
    'code', u.friend_code,
    'joined', floor(extract(epoch FROM u.created_at))::bigint,
    'banned', u.banned_at IS NOT NULL,
    'birthday', p.birthday,
    'timezone', p.timezone,
    'hidden', coalesce(p.visibility = 'private', false),
    'picture', (
        SELECT json_build_object(
            'changed', floor(extract(epoch FROM updated_at) * 1000)::bigint,
            'x', coalesce(p.avatar_crop_x, 50),
            'y', coalesce(p.avatar_crop_y, 50),
            'scale', coalesce(p.avatar_crop_scale, 1))
        FROM user_media WHERE user_id = u.id AND kind = 'avatar'
    ),
    'banner', (
        SELECT json_build_object(
            'changed', floor(extract(epoch FROM updated_at) * 1000)::bigint,
            'x', coalesce(p.banner_crop_x, 50),
            'y', coalesce(p.banner_crop_y, 50),
            'scale', coalesce(p.banner_crop_scale, 1))
        FROM user_media WHERE user_id = u.id AND kind = 'banner'
    ))
FROM users u LEFT JOIN profiles p ON p.user_id = u.id
ORDER BY u.id;

SELECT json_build_object(
    'is', 'pair',
    'one', user_a_id,
    'other', user_b_id,
    'state', state,
    'by', requested_by,
    'since', floor(extract(epoch FROM updated_at))::bigint)
FROM friendships
ORDER BY user_a_id, user_b_id;

SELECT json_build_object(
    'is', 'read',
    'person', user_id,
    'friend', peer_id,
    'at', floor(extract(epoch FROM last_read_at) * 1000)::bigint,
    'id', last_read_id)
FROM message_reads
ORDER BY user_id, peer_id;

SELECT json_build_object(
    'is', 'message',
    'number', seq,
    'id', id,
    'from', sender_id,
    'to', recipient_id,
    'at', floor(extract(epoch FROM created_at) * 1000)::bigint,
    'words', body,
    'edited', floor(extract(epoch FROM edited_at) * 1000)::bigint,
    'deleted', deleted_at IS NOT NULL,
    'answers', reply_to_id,
    'pinned', pinned_at IS NOT NULL,
    'picture', kind = 'image',
    'reactions', coalesce((
        SELECT json_agg(json_build_array(emoji, user_id) ORDER BY created_at, user_id, emoji)
        FROM message_reactions WHERE message_id = messages.id), '[]'))
FROM messages
WHERE seq > :after AND kind <> 'invite'
ORDER BY seq;

SELECT json_build_object(
    'is', 'end',
    'people', (SELECT count(*) FROM users),
    'pairs', (SELECT count(*) FROM friendships),
    'reads', (SELECT count(*) FROM message_reads),
    'messages', (SELECT count(*) FROM messages WHERE seq > :after AND kind <> 'invite'),
    'invites', (SELECT count(*) FROM messages WHERE seq > :after AND kind = 'invite'),
    'upto', (SELECT coalesce(max(seq), 0) FROM messages),
    'counter', (SELECT last_value FROM messages_seq));

COMMIT;
