//! One copy of the app a signed-in session, by an event that Windows names
//! apart for each session and frees when its process ends.

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, GetLastError, HANDLE,
};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
use windows_core::PCWSTR;

/// The first copy's hold on the name, which later copies signal.
#[derive(Debug)]
pub struct Signal(HANDLE);

// SAFETY: an event's handle may be used from any thread.
unsafe impl Send for Signal {}
// SAFETY: as above, and every call here takes it by value.
unsafe impl Sync for Signal {}

impl Signal {
    /// Waits for the next signal. One that came before the call counts.
    pub fn wait(&self) {
        // SAFETY: the handle is open until this is dropped.
        let _woke = unsafe { WaitForSingleObject(self.0, INFINITE) };
    }

    /// Wakes whoever is in [`Signal::wait`].
    pub fn set(&self) {
        // SAFETY: as above.
        let _set = unsafe { SetEvent(self.0) };
    }
}

impl Drop for Signal {
    fn drop(&mut self) {
        // SAFETY: made by `claim`, and closed once, here.
        let _closed = unsafe { CloseHandle(self.0) };
    }
}

/// Whose a name is.
#[derive(Debug)]
pub enum Claim {
    /// This process has it now.
    Ours(Signal),
    /// Another process has it, and was signalled.
    Taken,
    /// A process that runs as administrator has it, which this one may not
    /// signal.
    OutOfReach,
}

/// Takes `name` for this process, or signals the one that has it.
///
/// # Errors
///
/// Windows' own reason when the event can't be made.
pub fn claim(name: &str) -> Result<Claim, String> {
    let wide: Vec<u16> = format!("Local\\{name}")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    // SAFETY: the name is null terminated and outlives the call, and the last
    // error is read before anything else can set it.
    let (made, taken) = unsafe {
        let made = CreateEventW(None, false, false, PCWSTR(wide.as_ptr()));
        (made, GetLastError() == ERROR_ALREADY_EXISTS)
    };
    let signal = match made {
        Ok(made) => Signal(made),
        Err(why) if why.code() == ERROR_ACCESS_DENIED.to_hresult() => {
            return Ok(Claim::OutOfReach);
        }
        Err(why) => return Err(why.message()),
    };
    if taken {
        // The other copy may only come forward if the program that was just
        // started lets it.
        // SAFETY: always safe to call.
        let _allowed = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        signal.set();
        return Ok(Claim::Taken);
    }
    Ok(Claim::Ours(signal))
}
