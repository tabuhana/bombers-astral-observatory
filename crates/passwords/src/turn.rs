//! While several change something in Windows' password store, it loses some of it or brings
//! back what was there before, and says that all went well. So whoever touches it waits for
//! their turn, over every program of Bombers.

#[cfg(windows)]
pub use windows::Turn;

#[cfg(not(windows))]
pub struct Turn;

#[cfg(not(windows))]
impl Turn {
    pub fn wait() -> Self {
        Self
    }
}

#[cfg(windows)]
mod windows {
    use std::marker::PhantomData;
    use std::ptr::null;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Threading::{
        CreateMutexW, INFINITE, ReleaseMutex, WaitForSingleObject,
    };
    use windows_sys::core::PCWSTR;
    use windows_sys::w;

    /// Bombers itself takes the one by this name too (`turn.rs` in its `brain`).
    const NAME: PCWSTR = w!("Local\\Bombers password store");

    /// The same thread can have several, and only that thread can give one back.
    pub struct Turn {
        /// None when Windows gave none, and then it goes on without.
        held: Option<HANDLE>,
        stays: PhantomData<*const ()>,
    }

    impl Turn {
        /// Whoever broke off halfway has given theirs back.
        pub fn wait() -> Self {
            Self::named(NAME)
        }

        #[allow(unsafe_code, reason = "Rust has no lock over several programs")]
        fn named(name: PCWSTR) -> Self {
            let made = unsafe { CreateMutexW(null(), 0, name) };
            let held = (!made.is_null()).then_some(made);
            if let Some(held) = held {
                unsafe { WaitForSingleObject(held, INFINITE) };
            }
            Self {
                held,
                stays: PhantomData,
            }
        }
    }

    impl Drop for Turn {
        #[allow(unsafe_code, reason = "it was made by Windows")]
        fn drop(&mut self) {
            if let Some(held) = self.held {
                unsafe {
                    ReleaseMutex(held);
                    CloseHandle(held);
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        use std::thread;
        use std::time::Duration;

        use super::*;

        #[test]
        fn one_at_a_time_and_the_same_thread_twice() {
            let inside = AtomicUsize::new(0);
            thread::scope(|all| {
                for _ in 0..4 {
                    all.spawn(|| {
                        for _ in 0..20 {
                            let name = w!("Local\\Bombers password store, a try");
                            let _turn = Turn::named(name);
                            drop(Turn::named(name));
                            assert_eq!(inside.fetch_add(1, SeqCst), 0);
                            thread::sleep(Duration::from_millis(1));
                            inside.fetch_sub(1, SeqCst);
                        }
                    });
                }
            });
        }
    }
}
