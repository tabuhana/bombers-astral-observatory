use std::fs::{self, File};
use std::io::{Error, ErrorKind, Read, Result, copy};
use std::path::Path;
use std::thread::sleep;
use std::time::Duration;

use zip::ZipArchive;

/// Unpacks into `fresh`, which then becomes `target` in one step.
pub fn unpack(zip: &Path, fresh: &Path, target: &Path, room: u64) -> Result<()> {
    match fs::remove_dir_all(fresh) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
        _ => fs::create_dir_all(fresh)?,
    }
    let mut zip = ZipArchive::new(File::open(zip)?).map_err(Error::other)?;
    let mut left = room;
    for number in 0..zip.len() {
        let mut packed = zip.by_index(number).map_err(Error::other)?;
        let name = packed.enclosed_name();
        let name = name.ok_or_else(|| Error::other("a file in it has a bad name"))?;
        let file = fresh.join(name);
        if packed.is_dir() {
            fs::create_dir_all(file)?;
            continue;
        }
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        let mut out = File::create(file)?;
        let size = copy(&mut (&mut packed).take(left + 1), &mut out)?;
        left = left
            .checked_sub(size)
            .ok_or_else(|| Error::other("there's more in it than there should be"))?;
        // The folder says that all of it is there, also after the power went out.
        out.sync_all()?;
    }
    if let Some(folder) = target.parent() {
        fs::create_dir_all(folder)?;
    }
    // A virus scanner can hold new files for a moment.
    for _ in 0..30 {
        match fs::rename(fresh, target) {
            Err(error) if error.kind() == ErrorKind::PermissionDenied => {
                sleep(Duration::from_millis(100));
            }
            went => return went,
        }
    }
    fs::rename(fresh, target)
}
