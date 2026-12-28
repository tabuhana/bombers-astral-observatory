//! A program that `cup` stays on beside, and no longer than it.

#[cfg(windows)]
use std::os::windows::io::OwnedHandle as Program;

#[cfg(unix)]
use std::os::fd::OwnedFd as Program;

use anyhow::{Context, Result, bail};
use tokio::sync::oneshot;

/// While it's held, no other program can get its number.
pub struct Beside {
    program: Program,
    pub number: u32,
}

impl Beside {
    /// Not one that has ended.
    pub fn open(number: u32) -> Result<Self> {
        let program =
            open(number).with_context(|| format!("cup couldn't stay beside program {number}"))?;
        if has_ended(&program, false) {
            bail!("Program {number} has ended.");
        }
        Ok(Self { program, number })
    }

    pub async fn ended(self) {
        let (tell, told) = oneshot::channel();
        // Not one of tokio's own: `cup off` would wait for it.
        std::thread::spawn(move || {
            has_ended(&self.program, true);
            let _ = tell.send(());
        });
        let _ = told.await;
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn open(number: u32) -> std::io::Result<Program> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};

    // SAFETY: it takes numbers, and gives back null or a handle that is only ours.
    unsafe {
        let program = OpenProcess(PROCESS_SYNCHRONIZE, 0, number);
        if program.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Program::from_raw_handle(program))
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn has_ended(program: &Program, waits: bool) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
    use windows_sys::Win32::System::Threading::{INFINITE, WaitForSingleObject};

    let longest = if waits { INFINITE } else { 0 };
    // SAFETY: the handle is open for as long as `program` is borrowed.
    unsafe { WaitForSingleObject(program.as_raw_handle(), longest) == WAIT_OBJECT_0 }
}

#[cfg(unix)]
fn open(number: u32) -> std::io::Result<Program> {
    use rustix::process::{Pid, PidfdFlags, pidfd_open};

    let number = i32::try_from(number).ok().and_then(Pid::from_raw);
    let number = number.ok_or(std::io::ErrorKind::NotFound)?;
    Ok(pidfd_open(number, PidfdFlags::empty())?)
}

#[cfg(unix)]
fn has_ended(program: &Program, waits: bool) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use rustix::io::Errno;

    let now = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let longest = if waits { None } else { Some(&now) };
    loop {
        match poll(&mut [PollFd::new(program, PollFlags::IN)], longest) {
            Err(Errno::INTR) => {}
            ended => return ended.is_ok_and(|ended| ended > 0),
        }
    }
}
