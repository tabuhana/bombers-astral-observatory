//! Puts up the Bombers that people with the old one go over to. The old one's own updater
//! checks it, so what counts there is the signature the user made with its update key.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use minisign_verify::{PublicKey, Signature};
use sha2::{Digest, Sha256};
use shared::{OFFER, Offer, number_in};

use crate::{Did, Library, bytes, turn};

/// The public half of the old Bombers' update key, as in its `tauri.conf.json`.
pub const UPDATE_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDNCMjg3OUVBMDA2NDE1RApSV1JkUVFhZ25vZXlBL2pNSkltaE1IeEEvckFOVTBlZUlqakJCejZvZW5uQ3d6U2I4RTc3TzFPTAo=";
/// What the log calls it.
const NAME: &str = "for-the-old-bombers";
/// In every Bombers that was packed to be tried on this PC (`brain/`'s `pack.rs`).
const ONLY_HERE: &[u8] = b"bombers: only for the pc that made it";

/// A program that the old Bombers would take.
pub struct Signed {
    pub offer: Offer,
    program: Vec<u8>,
}

impl Signed {
    /// `key` is what the old Bombers checks it with.
    pub fn read(program: &Path, key: &str) -> Result<Self> {
        let name = program.file_name().unwrap_or_default().to_string_lossy();
        let number = number_in(&name).with_context(|| {
            format!(
                "{name} has the wrong name. The old Bombers only takes one like Bombers-27.exe."
            )
        })?;
        let beside = program.with_file_name(format!("{name}.sig"));
        let signature = fs::read_to_string(&beside).with_context(|| {
            format!("There's no {name}.sig beside it. The user has to sign it first.")
        })?;
        let program = fs::read(program).with_context(|| format!("{name} can't be read."))?;

        let key = decoded(key).and_then(|key| PublicKey::decode(&key).ok());
        let key = key.context("The old Bombers' update key can't be read.")?;
        let signature = signature.trim().to_string();
        let signed = decoded(&signature).and_then(|text| Signature::decode(&text).ok());
        let signed = signed.with_context(|| format!("{name}.sig isn't a signature."))?;
        let same = key.verify(&program, &signed, true).is_ok();
        ensure!(
            same,
            "{name} isn't what was signed, or it was signed with another key."
        );
        let comment = signed.trusted_comment().split('\t');
        let names: Vec<_> = comment
            .filter_map(|part| part.strip_prefix("file:"))
            .collect();
        ensure!(
            names == [&*name],
            "It was signed as {}, and the old Bombers wants it signed as {name}.",
            names.join(", ")
        );
        let mut parts = program.windows(ONLY_HERE.len());
        ensure!(
            !parts.any(|part| part == ONLY_HERE),
            "{name} was packed only for trying on this PC."
        );

        let file = Sha256::digest(&program);
        let file = file.iter().map(|byte| format!("{byte:02x}")).collect();
        let offer = Offer {
            number,
            file,
            size: program.len() as u64,
            signature,
        };
        Ok(Self { offer, program })
    }

    pub fn said(&self) -> String {
        let (name, size) = (self.offer.name(), bytes(self.offer.size));
        format!("{name}, {size}, signed by the user, for whoever has the old Bombers.")
    }
}

fn decoded(text: &str) -> Option<String> {
    let text = BASE64_STANDARD.decode(text.trim()).ok()?;
    String::from_utf8(text).ok()
}

impl Library {
    pub async fn offer(&self, signed: Signed, by: &str) -> Result<String> {
        let _turn = turn()?;
        let Signed { offer, program } = signed;
        let (name, number) = (offer.name(), offer.number);
        if let Some(there) = self.read::<Offer>(OFFER).await? {
            if there.file == offer.file {
                return Ok(format!("{name} is up already."));
            }
            if there.number >= number {
                bail!("{} is up already. This one has to be newer.", there.name());
            }
        }
        self.bucket.put(&offer.place(), program).await?;
        let what = [(NAME.to_string(), number.to_string())];
        self.note(by, Did::PutUp, &what).await?;
        self.bucket.put(OFFER, serde_json::to_vec(&offer)?).await?;
        Ok(format!(
            "{name} is up. Whoever types the word in the old Bombers gets it, a minute from now."
        ))
    }

    /// Nobody can go over any more. Whoever did keeps what they have.
    pub async fn no_offer(&self, by: &str) -> Result<String> {
        let _turn = turn()?;
        let Some(there) = self.read::<Offer>(OFFER).await? else {
            return Ok("There was nothing up for the old Bombers.".to_string());
        };
        let what = [(NAME.to_string(), there.number.to_string())];
        self.note(by, Did::TookBack, &what).await?;
        self.bucket.delete(OFFER).await?;
        let name = there.name();
        Ok(format!("Nobody gets {name} any more, a minute from now."))
    }
}
