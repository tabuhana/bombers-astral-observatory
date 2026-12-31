use std::path::Path;

use anyhow::{Result, bail};

/// The spare is for when this PC is gone, so it can't lie on one of its own disks.
pub fn leaves_this_pc(copy: &Path) -> Result<()> {
    if !can_be_taken_out(copy)? {
        bail!(
            "{} is on a disk that stays with this PC. The spare goes on a USB stick. No key was \
             made.",
            copy.display()
        );
    }
    Ok(())
}

#[cfg(windows)]
fn can_be_taken_out(copy: &Path) -> Result<bool> {
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::{Component, Prefix};
    use std::ptr::null_mut;

    use anyhow::Context;
    use windows_sys::Win32::Storage::FileSystem::{BusTypeUsb, FILE_SHARE_READ, FILE_SHARE_WRITE};
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::{
        IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_DEVICE_DESCRIPTOR,
        STORAGE_PROPERTY_QUERY, StorageDeviceProperty,
    };

    // The folder's real place: a link or another letter can lead back to a built-in disk.
    let folder = std::path::absolute(copy)?;
    let folder = folder.parent().context("That's a disk, not a file.")?;
    let folder = folder.canonicalize().with_context(|| {
        format!(
            "{} isn't there. Is the stick in? No key was made.",
            folder.display()
        )
    })?;
    let Some(Component::Prefix(start)) = folder.components().next() else {
        return Ok(false);
    };
    let Prefix::VerbatimDisk(letter) = start.kind() else {
        return Ok(false);
    };
    let disk = OpenOptions::new()
        .access_mode(0)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(format!(r"\\.\{}:", char::from(letter)))
        .context("Windows doesn't say what that disk is. No key was made.")?;

    let asked = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let mut told = STORAGE_DEVICE_DESCRIPTOR::default();
    let mut length = 0;
    #[allow(unsafe_code, reason = "Rust can't ask what a disk is")]
    let answered = unsafe {
        DeviceIoControl(
            disk.as_raw_handle(),
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&raw const asked).cast(),
            size_of_val(&asked) as u32,
            (&raw mut told).cast(),
            size_of_val(&told) as u32,
            &mut length,
            null_mut(),
        )
    };
    if answered == 0 {
        return Err(std::io::Error::last_os_error())
            .context("Windows doesn't say what that disk is. No key was made.");
    }
    Ok(told.BusType == BusTypeUsb || told.RemovableMedia)
}

#[cfg(not(windows))]
fn can_be_taken_out(_: &Path) -> Result<bool> {
    bail!("The spare is made on the user's Windows PC only.")
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn the_spare_stays_off_a_built_in_disk() {
        let windows = std::env::var("SystemRoot").unwrap();
        let there = Path::new(&windows).join("bombers-spare-key.txt");
        let refused = leaves_this_pc(&there).unwrap_err().to_string();
        assert!(refused.contains("stays with this PC"), "{refused}");
        let nowhere = Path::new(&windows).join("no such folder").join("key.txt");
        assert!(leaves_this_pc(&nowhere).is_err());
    }

    #[test]
    #[ignore = "asks about a stick that has to be in; writes nothing"]
    fn a_stick_will_do() {
        let stick = std::env::var("STICK").unwrap();
        leaves_this_pc(&Path::new(&stick).join("bombers-spare-key.txt")).unwrap();
    }
}
