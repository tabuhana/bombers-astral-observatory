//! Fetches quick notes, which someone put up from their phone.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use reqwest::StatusCode;
use shared::{GOT, QUICK, QuickFile, QuickNote, good_note_id};
use tokio::fs;

use crate::astral::{Astral, WAIT_FOR_FILE, under};

impl Astral {
    /// The next one, with its files in this folder. None when nothing waits.
    pub async fn next_note(&self, folder: &Path) -> Result<Option<QuickNote<PathBuf>>> {
        ensure!(
            folder.is_absolute() && folder.is_dir(),
            "There's no folder at {}.",
            folder.display()
        );
        let next = self.http.post(self.at(QUICK)?);
        let next: Option<Option<QuickNote>> =
            self.unless(StatusCode::SERVICE_UNAVAILABLE, next).await?;
        let Some(note) = next.flatten() else {
            return Ok(None);
        };
        let mut files = Vec::with_capacity(note.files.len());
        for one in note.files {
            files.push(self.file_of_note(&note.id, one, folder).await?);
        }
        Ok(Some(QuickNote {
            id: note.id,
            made: note.made,
            came: note.came,
            from: note.from,
            words: note.words,
            files,
        }))
    }

    async fn file_of_note(
        &self,
        id: &str,
        one: QuickFile,
        folder: &Path,
    ) -> Result<QuickFile<PathBuf>> {
        // They become the name of a file here.
        let ends = one.ends().filter(|_| one.makes_sense());
        let ends = ends.context("Astral said something odd")?;
        let from = under(self.at(QUICK)?, &[id, &one.part]);
        let answer = self
            .reach(self.http.get(from).timeout(WAIT_FOR_FILE))
            .await?;
        let file = match answer.status() {
            // Without it the note would wait forever, and all others behind it.
            StatusCode::GONE => None,
            _ => {
                let answer = answer.error_for_status().context("Astral said no")?;
                let bytes = answer.bytes().await.context("Astral can't be reached")?;
                if bytes.len() as u64 != one.size {
                    bail!("a file of the note didn't come whole");
                }
                let file = folder.join(format!("{}.{ends}", one.part));
                fs::write(&file, bytes).await?;
                Some(file)
            }
        };
        Ok(QuickFile {
            part: one.part,
            kind: one.kind,
            size: one.size,
            file,
        })
    }

    /// It's saved here, so Astral deletes it. False when it isn't there for this computer.
    pub async fn got_note(&self, id: &str) -> Result<bool> {
        ensure!(good_note_id(id), "That is no note.");
        let got = under(self.at(QUICK)?, &[id, GOT]);
        self.send(self.http.post(got)).await
    }
}
