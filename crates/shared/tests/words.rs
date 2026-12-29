//! `words.json` has an example of everything a browser says about friends and messages, and
//! hears. The website's own check reads it, so that a word that changes fails on one of the
//! two sides. After a change that is meant: `WRITE_WORDS=1 cargo test -p shared --test words`.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::Serialize;
use serde_json::{Value, json};
use shared::*;

const FRIEND: &str = "01KAFEI0000000000000000000";
const ME: &str = "01ANJU00000000000000000000";

fn id() -> String {
    FRIEND.to_string()
}

fn text(words: &str) -> String {
    words.to_string()
}

fn picture() -> Picture {
    Picture {
        version: text("01PICTURE.jpg"),
        wide: 1600,
        high: 1200,
    }
}

fn message() -> Message {
    Message {
        at: 1_798_000_000_123,
        by: id(),
        mark: text("m1"),
        changed: 7,
        words: Some(text("See you at dawn")),
        picture: None,
        file: None,
        call: None,
        edited: false,
        pinned: true,
        reply: None,
        reactions: vec![Reaction {
            emoji: text("🌙"),
            by: vec![text(ME)],
        }],
    }
}

fn messages() -> Value {
    let base = message();
    let mut answer = Message {
        words: Some(String::new()),
        picture: Some(picture()),
        ..base.clone()
    };
    answer.reply = Some(base.as_reply());
    let file = Some(Attached {
        version: text("01FILE.bin"),
        name: text("map.pdf"),
        size: 120_000,
        until: 1_800_592_000,
    });
    let call = Some(Called {
        video: false,
        refused: false,
        lasted: Some(65),
    });
    json!({
        "words": base.clone(),
        "answer-with-picture": answer,
        "file": Message { file, ..base.clone() },
        "call": Message { call, words: Some(String::new()), ..base.clone() },
        "deleted": Message { words: None, reactions: Vec::new(), pinned: false, ..base },
    })
}

fn other() -> Other {
    Other {
        id: id(),
        name: text("Kafei"),
        since: 1_798_000_000,
        status: Some(Status::Away),
        picture: Some(text("01FACE.png")),
        look: BTreeMap::from([(text("nameplate"), text("dusk"))]),
        ..Other::default()
    }
}

fn chat() -> Chat {
    Chat {
        friend: id(),
        name: None,
        new: 2,
        read: Some(1_798_000_000_000),
        seen: None,
        last: Some(message()),
        changed: 7,
    }
}

fn news() -> Value {
    let hidden = Other {
        status: None,
        picture: None,
        look: BTreeMap::new(),
        ..other()
    };
    let friends = Friends {
        code: text("1234-5678-9012-3456"),
        old: None,
        status: Status::Online,
        online: vec![other()],
        offline: vec![hidden.clone()],
        asking: vec![hidden.clone()],
        asked: vec![hidden.clone()],
        blocked: vec![hidden],
    };
    let not_anymore = Chat {
        name: Some(text("Kafei")),
        ..chat()
    };
    json!([
        FromAstral::Friends(friends),
        FromAstral::Chats {
            you: text(ME),
            chats: vec![chat(), not_anymore]
        },
        FromAstral::Message {
            friend: id(),
            message: message()
        },
        FromAstral::Chat { chat: chat() },
        FromAstral::Writing { friend: id() },
        FromAstral::Profile { of: id() },
    ])
}

fn all<T: Serialize>(them: &[T]) -> Value {
    json!(them)
}

fn does() -> Value {
    let friend = id();
    let at = 1_798_000_000_123;
    let with = Some(With {
        version: text("01FILE.bin"),
        name: text("map.pdf"),
    });
    all(&[
        Do::Write {
            friend: friend.clone(),
            mark: text("m1"),
            words: text("See you at dawn"),
            reply: Some(at),
            file: None,
            with,
        },
        Do::Edit {
            friend: friend.clone(),
            at,
            words: text("At noon"),
        },
        Do::Delete {
            friend: friend.clone(),
            at,
        },
        Do::React {
            friend: friend.clone(),
            at,
            emoji: text("🌙"),
            on: true,
        },
        Do::Pin {
            friend: friend.clone(),
            at,
            on: false,
        },
        Do::Read {
            friend: friend.clone(),
            at,
        },
        Do::Writing { friend },
    ])
}

fn looks() -> Value {
    let page = |near| LookUp::Page {
        friend: id(),
        near,
        many: PAGE,
    };
    let at = 1_798_000_000_123;
    all(&[
        page(Near::Newest),
        page(Near::Before(at)),
        page(Near::After(at)),
        page(Near::Around(at)),
        LookUp::Pins { friend: id() },
        LookUp::Search {
            words: text("dawn"),
            friend: Some(id()),
            before: Some(at),
        },
    ])
}

fn told() -> Value {
    let why = text("That isn't there.");
    let page = Page {
        messages: vec![message()],
        older: true,
        newer: false,
    };
    let matches = vec![Match {
        friend: id(),
        message: message(),
    }];
    all(&[
        Told::Done,
        Told::No { why: why.clone() },
        Told::Trouble { why },
        Told::Page(page),
        Told::Matches { matches },
    ])
}

fn friends() -> (Value, Value) {
    let (id, name) = (id(), text("Kafei"));
    let changes = all(&[
        Change::Add {
            code: text("1234-5678-9012-3456"),
        },
        Change::Accept { id: id.clone() },
        Change::Decline { id: id.clone() },
        Change::Remove { id: id.clone() },
        Change::Block { id: id.clone() },
        Change::Unblock { id },
    ]);
    let changed = all(&[
        Changed::Done,
        Changed::Gone,
        Changed::Asked { name: name.clone() },
        Changed::Friends { name: name.clone() },
        Changed::Already { name: name.clone() },
        Changed::Blocked { name },
        Changed::NoSuchCode,
        Changed::YourOwn,
    ]);
    (changes, changed)
}

fn profile() -> Value {
    let said = |what: &str, words: &str| Said {
        what: text(what),
        text: text(words),
        place: None,
    };
    let shown = Shown {
        everyone: false,
        groups: vec![text("close")],
    };
    let things = vec![said(ABOUT, "Runs the inn"), said(PICTURE, "01FACE.png")];
    let filled = things.iter().cloned();
    let filled = filled.map(|said| Filled {
        said,
        shown: shown.clone(),
    });
    let group = Group {
        name: text("close"),
        friends: vec![other()],
    };
    let (what, close) = (text(ABOUT), text("close"));
    let friends = vec![id()];
    json!({
        "mine": Mine { name: text("Anju"), things: filled.collect(), groups: vec![group] },
        "theirs": Theirs { name: text("Kafei"), things },
        "edit": [
            Edit::Fill { what: what.clone(), text: text("Runs the inn") },
            Edit::Clear { what: what.clone() },
            Edit::Dress { things: BTreeMap::from([(text("nameplate"), None)]) },
            Edit::Show { what, to: shown },
            Edit::Join { group: close.clone(), friends: friends.clone() },
            Edit::Leave { group: close.clone(), friends },
            Edit::Rename { group: close.clone(), to: text("closest") },
            Edit::Drop { group: close.clone() },
        ],
        "edited": [
            Edited::Done,
            Edited::Gone,
            Edited::NoGroup { group: close },
            Edited::NotFriends,
            Edited::TooMany,
            Edited::Wrong { why: text("Too long.") },
        ],
    })
}

#[test]
fn the_examples_for_the_website_are_right() {
    let (changes, changed) = friends();
    let space = Space {
        used: 2_300_000,
        limit: Some(1 << 30),
        things: vec![Takes {
            what: text("messages"),
            size: 2_300_000,
        }],
    };
    let words = json!({
        "news": news(),
        "message": messages(),
        "change": changes,
        "changed": changed,
        "status": Status::ALL,
        "do": does(),
        "look": looks(),
        "told": told(),
        "uploaded": [
            Uploaded::Done { version: text("01FILE.bin") },
            Uploaded::Wrong { why: text("There's nothing in that file.") },
        ],
        "profile": profile(),
        "space": space,
    });
    let words = serde_json::to_string_pretty(&words).unwrap() + "\n";
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("words.json");
    if std::env::var_os("WRITE_WORDS").is_some() {
        fs::write(&file, &words).unwrap();
    }
    let kept = fs::read_to_string(&file).unwrap_or_default();
    let same = kept.replace("\r\n", "\n") == words;
    assert!(same, "words.json isn't what is said any more");
}
