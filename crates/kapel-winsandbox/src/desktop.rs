//! The private desktop of a step: a new desktop with its own access list, closed on drop (R-077, R-133).

use std::hash::{BuildHasher, RandomState};
use std::io;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::GENERIC_ALL;
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows_sys::Win32::Storage::FileSystem::READ_CONTROL;
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, CreateDesktopW, DESKTOP_CREATEMENU, DESKTOP_CREATEWINDOW, DESKTOP_ENUMERATE, DESKTOP_READOBJECTS,
    DESKTOP_WRITEOBJECTS, HDESK,
};

use crate::sid::{Local, Sid};

/// What a user of the desktop may do: work with its windows and menus and read its access list. It may not delete
/// the desktop, change its access list or owner, switch to it, or hook or journal its input.
const USE: u32 = READ_CONTROL
    | DESKTOP_READOBJECTS
    | DESKTOP_CREATEWINDOW
    | DESKTOP_CREATEMENU
    | DESKTOP_ENUMERATE
    | DESKTOP_WRITEOBJECTS;

/// An owned desktop with a unique name; its handle is closed on drop.
pub struct Desktop {
    handle: HDESK,
    name: String,
}

impl Desktop {
    /// A new desktop in the window station of this process. Its access list gives full access to the `owner` SID,
    /// use to the `users` SIDs and nothing to anyone else. A text that is no SID is an error.
    pub fn create(owner: &str, users: &[&str]) -> io::Result<Desktop> {
        let sddl = wide(&sddl(owner, users)?);
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: `sddl` is NUL-terminated and alive during the call; `descriptor` is a valid place for the result;
        // the size is not asked for.
        let converted = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        };
        if converted == 0 {
            return Err(io::Error::last_os_error());
        }
        let _owner = Local(descriptor);
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        // A name that exists would open that desktop and ignore the access list, so the name has a random part.
        let name = format!("kapel-{}-{:016x}", std::process::id(), RandomState::new().hash_one(0u8));
        let short = wide(&name);
        // SAFETY: `short` is NUL-terminated; device and mode must be null; `attributes` and the descriptor it points
        // to are alive during the call.
        let handle = unsafe { CreateDesktopW(short.as_ptr(), null(), null(), 0, GENERIC_ALL, &attributes) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Desktop {
            handle,
            name: format!(r"WinSta0\{name}"),
        })
    }

    /// The `WinSta0\name` form, for the start of a process on this desktop.
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        // SAFETY: `handle` is an open desktop handle that only this owner closes, once.
        unsafe { CloseDesktop(self.handle) };
    }
}

/// The access list as SDDL, protected against inheritance. Every SID is read and written back, so that no text can
/// add an entry of its own.
fn sddl(owner: &str, users: &[&str]) -> io::Result<String> {
    let canonical = |text: &str| Sid::from_text(text)?.to_text();
    let mut list = format!("D:P(A;;GA;;;{})", canonical(owner)?);
    for user in users {
        list.push_str(&format!("(A;;{USE:#x};;;{})", canonical(user)?));
    }
    Ok(list)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::System::StationsAndDesktops::OpenDesktopW;

    use super::*;

    /// Whether a desktop of this window station can be opened; nothing is switched to.
    fn opens(name: &str) -> bool {
        let short = wide(name.trim_start_matches(r"WinSta0\"));
        // SAFETY: `short` is NUL-terminated and alive during the call.
        let handle = unsafe { OpenDesktopW(short.as_ptr(), 0, 0, DESKTOP_READOBJECTS) };
        if handle.is_null() {
            return false;
        }
        // SAFETY: the handle was just opened and is closed once.
        unsafe { CloseDesktop(handle) };
        true
    }

    #[test]
    fn a_desktop_is_created_for_the_own_user_and_closed() {
        let user = Sid::current_user().unwrap().to_text().unwrap();
        let logon = Sid::current_logon().unwrap().to_text().unwrap();
        let desktop = Desktop::create(&user, &[&logon]).unwrap();
        let name = desktop.name().to_owned();
        assert!(name.starts_with(r"WinSta0\kapel-"), "{name}");
        assert!(opens(&name));
        drop(desktop);
        assert!(!opens(&name));
    }

    #[test]
    fn a_bad_sid_is_an_error() {
        let user = Sid::current_user().unwrap().to_text().unwrap();
        for bad in ["", "no sid", "S-1-1-0)(A;;GA;;;WD"] {
            assert!(Desktop::create(bad, &[]).is_err(), "{bad:?}");
            assert!(Desktop::create(&user, &[bad]).is_err(), "{bad:?}");
        }
    }
}
