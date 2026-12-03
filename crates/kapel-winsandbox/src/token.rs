//! The write-restricted token of a step: made from the token of this process, with its own default DACL (R-077, R-133).

use std::io;
use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{ERROR_SUCCESS, GENERIC_ALL};
use windows_sys::Win32::Security::Authorization::{
    EXPLICIT_ACCESS_W, GRANT_ACCESS, SetEntriesInAclW, TRUSTEE_IS_SID, TRUSTEE_W,
};
use windows_sys::Win32::Security::{
    ACL, CreateRestrictedToken, DISABLE_MAX_PRIVILEGE, LUA_TOKEN, SID_AND_ATTRIBUTES, SetTokenInformation,
    TOKEN_ADJUST_DEFAULT, TOKEN_ASSIGN_PRIMARY, TOKEN_DEFAULT_DACL, TOKEN_DUPLICATE, TOKEN_QUERY, TokenDefaultDacl,
    WRITE_RESTRICTED,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use crate::sid::{Local, Sid};

/// An owned restricted token; the handle is closed on drop.
pub struct Token(OwnedHandle);

impl Token {
    /// A write-restricted token made from the token of this process: a write must pass the check of the `restricting`
    /// SIDs too, and the default DACL gives full access to the `full_access` SIDs only. Neither list may be empty.
    pub fn write_restricted(restricting: &[&Sid], full_access: &[&Sid]) -> io::Result<Token> {
        // An empty list would silently give a token with no restriction, or no default DACL at all.
        if restricting.is_empty() || full_access.is_empty() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "a list of SIDs is empty"));
        }
        // The new token gets the access rights of the handle it is made from.
        let access = TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT;
        let mut raw = null_mut();
        // SAFETY: the pseudo handle of this process is always valid; `raw` is a valid place for the token handle.
        if unsafe { OpenProcessToken(GetCurrentProcess(), access, &mut raw) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the call succeeded, so `raw` is an open handle that nothing else owns; drop closes it.
        let own = unsafe { OwnedHandle::from_raw_handle(raw) };
        let sids: Vec<SID_AND_ATTRIBUTES> = restricting
            .iter()
            .map(|sid| SID_AND_ATTRIBUTES {
                Sid: sid.as_psid(),
                Attributes: 0,
            })
            .collect();
        let flags = DISABLE_MAX_PRIVILEGE | LUA_TOKEN | WRITE_RESTRICTED;
        let count = u32::try_from(sids.len()).map_err(io::Error::other)?;
        let mut raw = null_mut();
        // SAFETY: `own` is open; `sids` holds `count` entries whose SIDs the caller's borrow keeps alive; the other
        // lists are empty (zero and null); `raw` is a valid place for the new handle.
        let made = unsafe {
            CreateRestrictedToken(
                own.as_raw_handle(),
                flags,
                0,
                null(),
                0,
                null(),
                count,
                sids.as_ptr(),
                &mut raw,
            )
        };
        if made == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the call succeeded, so `raw` is an open handle that nothing else owns; drop closes it.
        let token = Token(unsafe { OwnedHandle::from_raw_handle(raw) });
        token.set_default_dacl(full_access)?;
        Ok(token)
    }

    fn set_default_dacl(&self, full_access: &[&Sid]) -> io::Result<()> {
        let entries: Vec<EXPLICIT_ACCESS_W> = full_access
            .iter()
            .map(|sid| EXPLICIT_ACCESS_W {
                grfAccessPermissions: GENERIC_ALL,
                grfAccessMode: GRANT_ACCESS,
                Trustee: TRUSTEE_W {
                    TrusteeForm: TRUSTEE_IS_SID,
                    ptstrName: sid.as_psid().cast(),
                    ..Default::default()
                },
                ..Default::default()
            })
            .collect();
        let count = u32::try_from(entries.len()).map_err(io::Error::other)?;
        let mut acl: *mut ACL = null_mut();
        // SAFETY: `entries` holds `count` entries whose SIDs the caller's borrow keeps alive; there is no old ACL;
        // `acl` is a valid place for the result.
        let code = unsafe { SetEntriesInAclW(count, entries.as_ptr(), null(), &mut acl) };
        if code != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(code.cast_signed()));
        }
        let _owner = Local(acl.cast());
        let info = TOKEN_DEFAULT_DACL { DefaultDacl: acl };
        let size = size_of::<TOKEN_DEFAULT_DACL>() as u32;
        // SAFETY: the token is open; `info` has `size` bytes, and its ACL lives until `_owner` is dropped.
        if unsafe { SetTokenInformation(self.0.as_raw_handle(), TokenDefaultDacl, (&raw const info).cast(), size) } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl AsHandle for Token {
    fn as_handle(&self) -> BorrowedHandle<'_> {
        self.0.as_handle()
    }
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::Security::IsTokenRestricted;

    use super::*;

    #[test]
    fn a_token_made_from_the_own_token_is_restricted() {
        let made_up = Sid::from_text("S-1-5-21-1111-2222-3333-4444").unwrap();
        let logon = Sid::current_logon().unwrap();
        let everyone = Sid::from_text("S-1-1-0").unwrap();
        let token = Token::write_restricted(&[&made_up, &logon, &everyone], &[&logon, &made_up]).unwrap();
        // SAFETY: `token` owns an open token handle.
        assert_ne!(unsafe { IsTokenRestricted(token.as_handle().as_raw_handle()) }, 0);
    }

    #[test]
    fn an_empty_list_of_sids_is_refused() {
        let everyone = Sid::from_text("S-1-1-0").unwrap();
        assert!(Token::write_restricted(&[], &[&everyone]).is_err());
        assert!(Token::write_restricted(&[&everyone], &[]).is_err());
    }
}
