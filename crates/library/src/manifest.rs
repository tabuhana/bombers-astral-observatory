use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use shared::Need;

const MANIFEST: &str = "manifest.json";

/// What's about to go up.
pub struct New {
    pub thing: String,
    pub version: String,
    /// The oldest Bombers it works with.
    pub bombers: u32,
    pub needs: Vec<Need>,
    /// Where its source is, when its licence asks for that.
    pub source: Option<String>,
    pub folder: PathBuf,
    /// The files and folders in it that go out. All of it when there's no manifest.
    pub ships: Option<Vec<String>>,
}

/// What has to be typed for a folder without a manifest.
pub struct Typed {
    pub thing: String,
    pub version: String,
    pub bombers: u32,
}

/// Only the words that matter here. Today's store and the games know more.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    id: String,
    version: String,
    /// For what is neither a game nor an engine, like the desk.
    thing: Option<String>,
    engine: Option<String>,
    requires_engine: Option<Engine>,
    #[serde(default)]
    requires_bombers: u32,
    ships: Option<Vec<String>>,
    icon: Option<String>,
    cover: Option<String>,
}

#[derive(Deserialize)]
struct Engine {
    id: String,
    version: String,
}

impl New {
    pub fn read(folder: PathBuf, typed: Option<Typed>, source: Option<String>) -> Result<Self> {
        let file = folder.join(MANIFEST);
        if !file.exists() {
            let typed = typed.with_context(|| {
                let folder = folder.display();
                format!("{folder} has no {MANIFEST}, so it needs --thing and --version.")
            })?;
            return Ok(Self {
                thing: typed.thing,
                version: typed.version,
                bombers: typed.bombers,
                needs: Vec::new(),
                source,
                folder,
                ships: None,
            });
        }
        if typed.is_some() {
            bail!("Its {MANIFEST} says what it is and which version. Leave those out.");
        }
        let manifest: Manifest = serde_json::from_slice(&fs::read(file)?)
            .with_context(|| format!("Its {MANIFEST} can't be read."))?;
        let ships = manifest.ships.with_context(|| {
            format!(r#"Its {MANIFEST} has to say what goes out, like "ships": ["assets"]."#)
        })?;
        if ships.is_empty() {
            bail!("Its {MANIFEST} says that nothing goes out.");
        }
        // Both are said from inside there.
        let art = [manifest.icon, manifest.cover];
        let art = art
            .into_iter()
            .flatten()
            .map(|name| format!("assets/{name}"));
        let mut all = licences(&folder)?;
        all.extend(ships);
        all.push(MANIFEST.to_string());
        all.extend(art);
        let kind = match manifest.engine {
            Some(_) => "engine",
            None => "game",
        };
        let thing = manifest.thing;
        let engine = manifest.requires_engine.map(|engine| Need {
            thing: format!("engine/{}", engine.id),
            version: engine.version,
        });
        Ok(Self {
            thing: thing.unwrap_or_else(|| format!("{kind}/{}", manifest.id)),
            version: manifest.version,
            bombers: manifest.requires_bombers,
            needs: engine.into_iter().collect(),
            source,
            folder,
            ships: Some(all),
        })
    }
}

fn licences(folder: &Path) -> Result<Vec<String>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let licence = ["LICENSE", "LICENCE"].iter().any(|start| {
            let start_of = name.get(..start.len());
            start_of.is_some_and(|found| found.eq_ignore_ascii_case(start))
        });
        if licence {
            found.push(name);
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::pack;

    const CHESS: &str = r#"{
        "id": "chess", "version": "4.3.2", "requiresApp": "0.4.5",
        "requiresEngine": { "id": "engine-3d", "version": "0.4.3" },
        "requiresBombers": 21, "icon": "icon.svg", "ships": ["assets"]
    }"#;

    fn game(manifest: &str) -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        fs::create_dir_all(at("assets/art")).unwrap();
        for name in [
            "assets/game.html",
            "assets/art/board.webp",
            "assets/icon.svg",
            "LICENSE.txt",
            "smoke.ts",
            ".env",
        ] {
            fs::write(at(name), name).unwrap();
        }
        fs::write(at(MANIFEST), manifest).unwrap();
        folder
    }

    fn read(folder: &Path) -> Result<New> {
        New::read(folder.to_path_buf(), None, None)
    }

    #[test]
    fn a_game_sends_what_its_manifest_says_and_no_more() {
        let folder = game(CHESS);
        let new = read(folder.path()).unwrap();
        assert_eq!((new.thing.as_str(), new.bombers), ("game/chess", 21));
        assert_eq!(new.version, "4.3.2");
        let fuse = Need {
            thing: "engine/engine-3d".into(),
            version: "0.4.3".into(),
        };
        assert_eq!(new.needs, [fuse]);

        let packed = pack(&new).unwrap();
        let names: Vec<_> = packed.files.iter().map(|(name, _)| name.as_str()).collect();
        let expected = [
            "LICENSE.txt",
            "assets/art/board.webp",
            "assets/game.html",
            "assets/icon.svg",
            "manifest.json",
        ];
        assert_eq!(names, expected);

        fs::write(folder.path().join("assets/.env"), "").unwrap();
        assert!(pack(&new).is_err());
    }

    #[test]
    fn it_says_no_when_something_is_missing_or_said_twice() {
        let changed = |from: &str, to: &str| {
            let folder = game(&CHESS.replace(from, to));
            read(folder.path()).and_then(|new| pack(&new)).is_ok()
        };
        assert!(changed("", ""));
        assert!(changed(
            r#"["assets"]"#,
            r#"["assets/game.html", "assets"]"#
        ));
        assert!(!changed(r#""ships": ["assets"]"#, r#""shipped": 1"#));
        assert!(!changed("icon.svg", "icon.png"));
        for bad in [
            "",
            r#""built""#,
            r#""assets/built.js""#,
            r#""..""#,
            r#""/""#,
            r#""C:/""#,
            r#""assets/../smoke.ts""#,
            r#"".env""#,
            r#""""#,
        ] {
            assert!(!changed(r#""assets""#, bad), "{bad}");
        }

        let folder = game(CHESS);
        let typed = || {
            Some(Typed {
                thing: "weather/outlines".into(),
                version: "1.0.0".into(),
                bombers: 0,
            })
        };
        assert!(New::read(folder.path().into(), typed(), None).is_err());
        let bare = tempfile::tempdir().unwrap();
        assert!(read(bare.path()).is_err());
        assert!(New::read(bare.path().into(), typed(), None).is_ok());
    }

    #[test]
    fn engines_and_the_rest_have_names_of_their_own() {
        let named = |manifest: &str| read(game(manifest).path()).unwrap().thing;
        let fuse =
            r#"{"id": "engine-3d", "version": "0.10.0", "engine": "3d", "ships": ["assets"]}"#;
        assert_eq!(named(fuse), "engine/engine-3d");
        let desk = r#"{"id": "desk", "thing": "desk", "version": "1.0.0", "ships": ["assets"]}"#;
        assert_eq!(named(desk), "desk");
    }
}
