# CLAUDE.md: Astral and Communion

Two programs that let Bombers people meet. **Astral** (`astral`) is the server, on
the VPS. **Communion** (`cup`) runs on each person's computer and is the only thing
that talks to Astral. Termina (`../termina`) never touches the network; later,
Communion passes what is shared between the two. Bombers Notebook, later, wraps all
of it. The user's calls and the order of the work:
`../docs/features/astral-and-communion.md`. What today's server taught us, to check
each piece against: `../docs/features/astral-lessons.md`.

## The folder

```
scripts/check.sh          fmt, clippy (warnings fail), tests: the one check run
vps/                      how Astral runs there: the service, the nightly copy and sending it away,
                          `astral-update`, `astral-away`, `astral-restore`, `astral-owner`,
                          and `astral-pictures` and `astral-library`, which take a bucket's key
.github/workflows/        checks every push; what is on main is what `astral-update` gets
crates/shared/src/        what the two say to each other, written once
crates/bucket/            where files are kept, signed the way S3 wants
crates/passwords/         the computer's own password store, one at a time over every program of Bombers
crates/astral/src/        a library, and `astral` over it
  settings.rs             read from the environment, everything wrong said at once
  app.rs                  the routes, and what every request is held to
  limit.rs                how often one place can call
  person.rs               the one place that says who is asking
  sign_in.rs              the browser's way through Discord, and handing `cup` its key
  discord.rs              asking Discord who someone is
  one_use.rs              codes that work once
  connect.rs, online.rs   the open lines, and who is here
  friends.rs              asking, friends, blocks and status
  news.rs                 tells whoever watches their friends what changed, by itself
  profile.rs              what people say about themselves, groups, and who sees what
  pictures.rs             putting up a picture, who gets it, and deleting it for good
  remake.rs               makes every picture again, without what else was in the file
  space.rs                how much someone keeps here, and whether there's room for more
  admin.rs                who is an admin, and what only they see and decide
  library.rs              the list, and links to the files, for anyone who asks
  places.rs, town_list.rs the towns of the world, fetched from GeoNames once a month
  lobby.rs                the rules of one lobby: seats, hosts, invites. No lines, no disk
  room.rs                 the lines of the people in one, and what was said lately
  lobbies.rs              all of them, and what programs ask
  lobby_file.rs           lobbies on disk
  store.rs, schema/       the one file everything is kept in, and each step to its format
crates/astral/tests/      fake/ is a whole Astral with a pretend Discord and a pretend bucket
crates/cup/src/           a library, and `cup` over it
  on.rs, off.rs           the commands
  lines.rs                `cup on --lines`: the same for a screen, in lines of JSON
  sign_in.rs, browser.rs  signing in, and the browser coming back
  friends.rs              the friends commands
  status.rs               what friends see
  profile.rs, groups.rs   your profile, a friend's, and who sees what
  pictures.rs             putting one up, and opening a friend's
  places.rs, here.rs      picking a real place, or asking this computer, blurred
  space.rs, admin.rs      how much you keep on Astral, and what admins can do
  name.rs                 asking someone new what they want to be called
  device.rs               what this computer is called, and what kind it is
  stay.rs                 the part that stays on. Only it connects
  line.rs                 the open line to Astral
  programs.rs             whatever here hears from Astral by itself: the next two
  talks.rs                programs that play, and what brings them back after a drop
  screens.rs              programs that show someone their friends
  astral.rs               what the part that stays on asks Astral for
  local.rs                how the commands talk to the part that stays on
  get.rs, unpack.rs       fetching from the library. Needs no `cup` that is on
  keys.rs                 your sign-in, in the computer's own password store
  home.rs                 its folder, Astral's address, and one `cup` at a time
crates/cup/tests/         the real `cup` with a real Astral. `table.rs` is for trying a game
                          against both: it's started by hand
crates/library/           `library`, which puts things up from the user's PC, and tests
                          of the whole way from one folder to another
```

## How it works

- Anyone can sign up. There is no list and no invite.
- `cup on` starts `cup stay` behind it, which holds one WebSocket open until `cup off`
  or shutdown. No other command connects: when `cup` is off they say so.
- Signing in: `cup` gives Astral its port and the fingerprint of a secret; the browser
  goes through Discord and comes back to `cup` with a one-use code; `cup` trades the
  code and the secret for its key. The key is never in an address or a browser.
- A key belongs to one computer and never changes, so a lost reply can't sign anyone
  out. Astral keeps only its fingerprint, and forgets it after 30 days unused. Being on
  counts as using it, once a day.
- Someone new picks their own name; Discord's is only suggested. Until they do there is
  no account. Two people can have the same name: friends are added by code.
- Every sign-in keeps the device's name and kind, for the list of devices that comes later.
- Being connected is being online. It is only in memory, and never logged.
- A friend code is the only way to find someone. Asking someone who blocked you looks
  like asking anyone, and being blocked looks like being removed.
- Someone who picked offline has to look exactly like someone who isn't here.
- Profile rows start hidden, except `about`, the picture and the banner. A profile that
  can't be seen answers like one that isn't there. Nobody is ever told of a group.
- Astral does the work and holds the data; `cup` stays small and does nothing offline.
- A picture is a profile row like any other, holding its version; the file is in the
  bucket as `<person>/<version>`. Every change is a new version. Astral asks the sharing
  rule each time someone gets one, so nobody is ever sent to the bucket itself.
- A file is in `leaving` before it's in the bucket and whenever it's off a profile, so
  none stays behind. The triggers in `5.sql` see to the second.
- Everyone but admins can keep only so much on Astral, all kinds together: one number for
  everyone in `settings`, or someone's own. The view `takes` in `7.sql` is all that counts,
  so a new kind of thing kept here goes in it (a new step makes the view again). Space is
  booked before a file is taken. Over the limit new things are refused, saying why, and
  nothing is deleted. A profile's words don't count: each is short, and there are few.
- `astral-owner` on the VPS picks the owner, who picks the admins with `cup admin`. The
  role is read again on every request, so taking it away works at once.
- Without `PICTURES_PLACE`, `PICTURES_ID` and `PICTURES_SECRET` there are no pictures, and
  everything else works. The pictures bucket isn't the one the copies go to.
- `places.db` isn't in the copies: it can always be fetched again.
- The friends commands ask the `cup` that is on, and that one asks Astral.
- A program that plays with others opens the same pipe and writes `"play"`. After that every
  line in is a `Play` and every line out a `Heard`, until one side closes. The words are
  in `shared/src/lobbies.rs`. That pipe can also change friends and the profile, so
  whatever stands between it and a game's page passes on `Play` and nothing else.
- A screen writes `"watch"` and gets a `News` on every line: whether Astral is there, and
  the whole list of friends at first and whenever it's different. Astral compares each
  list with the last one it sent and never sends the same again: that would say that
  something happened which this person can't see. Whatever changes what a list shows calls
  `news.tell` or `news.about`, after it's on disk.
- `cup on --lines` is `cup on` for a screen. What it says is agreed with Bombers, as is
  `News`: `../docs/features/friends-screen.md`. Closing what it reads from cancels it.
- Astral holds who is in a lobby, who sits where and who hosts; the host's PC holds the
  game. Astral never looks inside what is said. No lobby is shown to anyone who isn't in
  it or asked to it.
- What is said is sure, once and in order: `cup` counts it and says it again until Astral
  has it, and asks for what came while the line was gone. Astral keeps the last few in
  memory. When that isn't enough, or Astral started again, they hear `behind`.
- A place is replaced by a newer one wherever it waits.
- Every new host has a higher number, and what an old one says as the host is dropped.
- A change to a lobby is on disk before anyone hears of it.
- While a match runs, whoever waits for the next one hears nothing of it.
- The library is the same for everybody, so fetching from it needs no account, and says
  nothing about who asks. Its list is sealed on the user's PC, `cup` has the half of the
  key that checks it, and each file is named after its own hash. So Astral, which can only
  read the bucket, could not slip anything in, nor hand out an older list.
- What people upload themselves never goes in the library: its seal says that the user
  put it there.
- A game's `manifest.json` says what goes out (`ships`), and the oldest engine and Bombers
  it works with. It gets the newest engine there is.
- A version in the library never changes. `library back` takes back the newest, and
  the one before it is the newest again.
- `library delete` is only for when the user asked for that one version, in their own words.
- **Nothing goes into the library until the user says it may be filled.** It's open and
  empty since 2026-12-26, and this PC could. After that word, putting up and taking back
  need no other.
- What `cup get` says is agreed with Bombers: `../docs/features/what-lives-where.md`.
- The data's format changes by adding a file to `schema/`, never by editing one.
- Anything unclear is a no. Details of what went wrong go to Astral's log, not out.
- Its address is `https://astral.hanascript.com`, apart from today's server.
- On the VPS everything is done as root: `astral-update`, and `journalctl -u astral` for
  what it says. No user to make, no setup, no screens. The plan and how it got there:
  `../docs/features/astral-vps.md`.
- A new `FromAstral` message has to be one an older `cup` can ignore.

## Rules

- `CUP_HOME` and `CUP_ASTRAL` point a try of `cup` somewhere else. Set both.
- Tests bring their own Astral up on this computer for a moment. Never leave one
  running here: Astral runs on the VPS only.
- Astral listens on 127.0.0.1 and trusts what Caddy says about who is calling.
- No comments except a short why. Small files, plain names, nothing nobody asked for.
- Must build on Windows and Linux.
