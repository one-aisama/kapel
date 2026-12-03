//! Windows security identifiers: owned, made from text or read from the process token, and written back as text.

use std::ffi::c_void;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSidToSidW};
use windows_sys::Win32::Security::{
    GetTokenInformation, PSID, TOKEN_GROUPS, TOKEN_INFORMATION_CLASS, TOKEN_QUERY, TOKEN_USER, TokenLogonSid, TokenUser,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// Memory that Win32 allocated with `LocalAlloc`, freed on drop.
pub(crate) struct Local(pub(crate) *mut c_void);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: the pointer is null or came from a `LocalAlloc` of Win32, and only this owner frees it.
        unsafe { LocalFree(self.0) };
    }
}

/// An owned security identifier.
pub struct Sid(Local);

impl Sid {
    /// The SID written as `text`, for example `S-1-1-0`.
    pub fn from_text(text: &str) -> io::Result<Sid> {
        if text.contains('\0') {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "a SID has no NUL"));
        }
        let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let mut sid: PSID = null_mut();
        // SAFETY: `wide` is NUL-terminated and alive during the call; `sid` is a valid place for the result.
        if unsafe { ConvertStringSidToSidW(wide.as_ptr(), &mut sid) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Sid(Local(sid)))
    }

    /// The pointer for a Win32 call, valid as long as `self` lives.
    pub(crate) fn as_psid(&self) -> PSID {
        self.0.0
    }

    /// The string form of the SID.
    pub fn to_text(&self) -> io::Result<String> {
        // SAFETY: `self` owns a valid SID until it is dropped.
        unsafe { text_of(self.0.0) }
    }

    /// The user SID of the token of this process.
    pub fn current_user() -> io::Result<Sid> {
        let info = token_info(TokenUser)?;
        // SAFETY: the aligned buffer holds the `TOKEN_USER` that Windows wrote for this class.
        let user = unsafe { &*info.as_ptr().cast::<TOKEN_USER>() };
        // SAFETY: the SID of `user` points into `info`, which is alive here.
        Sid::from_text(&unsafe { text_of(user.User.Sid) }?)
    }

    /// The logon SID of the token of this process: it names the current logon session.
    pub fn current_logon() -> io::Result<Sid> {
        let info = token_info(TokenLogonSid)?;
        // SAFETY: the aligned buffer holds the `TOKEN_GROUPS` that Windows wrote for this class.
        let groups = unsafe { &*info.as_ptr().cast::<TOKEN_GROUPS>() };
        if groups.GroupCount == 0 {
            return Err(io::Error::other("the process token has no logon SID"));
        }
        // SAFETY: there is at least one group, and its SID points into `info`, which is alive here.
        Sid::from_text(&unsafe { text_of(groups.Groups[0].Sid) }?)
    }
}

/// The string form of a SID.
///
/// # Safety
/// `sid` must point to a valid SID that stays alive during the call.
unsafe fn text_of(sid: PSID) -> io::Result<String> {
    let mut text: *mut u16 = null_mut();
    // SAFETY: the caller gives a valid SID; `text` is a valid place for the result.
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _owner = Local(text.cast());
    let mut len = 0;
    // SAFETY: Windows returned a NUL-terminated string, and the loop stops at its NUL.
    while unsafe { *text.add(len) } != 0 {
        len += 1;
    }
    // SAFETY: the `len` units before the NUL are initialized and live as long as `_owner`.
    let units = unsafe { std::slice::from_raw_parts(text, len) };
    String::from_utf16(units).map_err(io::Error::other)
}

/// One class of information about the token of this process, in a buffer aligned for the Win32 structures.
fn token_info(class: TOKEN_INFORMATION_CLASS) -> io::Result<Vec<u64>> {
    let mut raw = null_mut();
    // SAFETY: the pseudo handle of this process is always valid; `raw` is a valid place for the token handle.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call succeeded, so `raw` is an open handle that nothing else owns; drop closes it.
    let token = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut size = 0;
    // SAFETY: with no buffer and length zero the call only writes the needed size.
    unsafe { GetTokenInformation(token.as_raw_handle(), class, null_mut(), 0, &mut size) };
    if size == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut info = vec![0u64; (size as usize).div_ceil(size_of::<u64>())];
    let buffer = info.as_mut_ptr().cast();
    // SAFETY: `buffer` has at least `size` writable bytes, and the token is open.
    if unsafe { GetTokenInformation(token.as_raw_handle(), class, buffer, size, &mut size) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_well_known_sid_round_trips() {
        let everyone = Sid::from_text("S-1-1-0").unwrap();
        assert_eq!(everyone.to_text().unwrap(), "S-1-1-0");
    }

    #[test]
    fn text_that_is_no_sid_is_an_error() {
        for bad in ["", "no sid", "S-1-", "S-1-1-0\0tail"] {
            assert!(Sid::from_text(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_own_user_and_logon_sids_are_read() {
        let user = Sid::current_user().unwrap().to_text().unwrap();
        let logon = Sid::current_logon().unwrap().to_text().unwrap();
        assert!(user.starts_with("S-1-"), "{user}");
        assert!(logon.starts_with("S-1-5-5-"), "{logon}");
        assert_ne!(user, logon);
    }
}
