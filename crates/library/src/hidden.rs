use anyhow::Result;

/// Asks for something that mustn't stay on the screen.
#[cfg(windows)]
pub fn hidden(question: &str) -> Result<String> {
    use anyhow::bail;
    use windows_sys::Win32::System::Console::{
        ENABLE_ECHO_INPUT, GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE, SetConsoleMode,
    };

    #[allow(unsafe_code, reason = "Rust can't turn the echo off")]
    let echo = |on: Option<u32>| unsafe {
        let console = GetStdHandle(STD_INPUT_HANDLE);
        let mut mode = on.unwrap_or_default();
        if on.is_none() && GetConsoleMode(console, &mut mode) == 0 {
            return None;
        }
        let next = on.unwrap_or(mode & !ENABLE_ECHO_INPUT);
        (SetConsoleMode(console, next) != 0).then_some(mode)
    };
    let Some(before) = echo(None) else {
        bail!("Type this one yourself, in a terminal: what you paste has to stay unseen.");
    };
    let typed = crate::ask(question);
    echo(Some(before));
    println!();
    typed
}

#[cfg(not(windows))]
pub fn hidden(_: &str) -> Result<String> {
    anyhow::bail!("Things are put in the library from the user's Windows PC only.")
}
