//! The password of the sandbox account: decrypted by Windows data protection, held only in memory (R-077, R-133).

use std::io;
use std::ptr::{null, null_mut, write_volatile};
use std::sync::atomic::{Ordering, compiler_fence};

use windows_sys::Win32::Foundation::ERROR_INVALID_DATA;
use windows_sys::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData};

use crate::sid::Local;

/// A password as NUL-terminated UTF-16, overwritten on drop. It has no `Debug` and no `Display`, and only this crate
/// reads it.
pub struct Password(Vec<u16>);

impl Password {
    /// A password of a test, made without data protection.
    #[cfg(test)]
    pub(crate) fn of_test(text: &str) -> Password {
        Password(text.encode_utf16().chain([0]).collect())
    }

    /// The units of the password and their terminating NUL.
    pub(crate) fn wide(&self) -> &[u16] {
        &self.0
    }
}

impl Drop for Password {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

/// The plain text that Windows allocated: overwritten here, then freed by `Local`.
struct Plain {
    data: Local,
    len: usize,
}

impl Plain {
    fn bytes(&mut self) -> &mut [u8] {
        if self.data.0.is_null() {
            return &mut [];
        }
        // SAFETY: `data` holds the `len` bytes that Windows wrote, and `self` is borrowed as long as the slice lives.
        unsafe { std::slice::from_raw_parts_mut(self.data.0.cast(), self.len) }
    }
}

impl Drop for Plain {
    fn drop(&mut self) {
        wipe(self.bytes());
    }
}

/// Overwrites a secret with zeros in a way that the compiler does not remove.
fn wipe<T: Copy + Default>(secret: &mut [T]) {
    for unit in secret {
        // SAFETY: `unit` is a valid, aligned and exclusive reference.
        unsafe { write_volatile(unit, T::default()) };
    }
    compiler_fence(Ordering::SeqCst);
}

/// The input form of `bytes` for data protection, which only reads it.
fn input(bytes: &[u8]) -> io::Result<CRYPT_INTEGER_BLOB> {
    Ok(CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(bytes.len()).map_err(|_| invalid_data())?,
        pbData: bytes.as_ptr().cast_mut(),
    })
}

fn invalid_data() -> io::Error {
    io::Error::from_raw_os_error(ERROR_INVALID_DATA as i32)
}

/// Decrypts a data protection blob of the current account, made with `entropy` from a password in UTF-16LE without a
/// NUL. Windows shows no user interface. An error carries only a system error code.
pub fn unprotect(blob: &[u8], entropy: &[u8]) -> io::Result<Password> {
    let (blob, entropy) = (input(blob)?, input(entropy)?);
    let mut out = CRYPT_INTEGER_BLOB::default();
    let flags = CRYPTPROTECT_UI_FORBIDDEN;
    // SAFETY: both inputs point to slices that are alive during the call and are only read; no description, reserved
    // value or prompt is passed; `out` is a valid place for the result.
    if unsafe { CryptUnprotectData(&blob, null_mut(), &entropy, null(), null(), flags, &mut out) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut plain = Plain {
        data: Local(out.pbData.cast()),
        len: out.cbData as usize,
    };
    let (pairs, rest) = plain.bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return Err(invalid_data());
    }
    // The full capacity from the start: a growing vector would leave copies that nothing overwrites.
    let mut password = Password(Vec::with_capacity(pairs.len() + 1));
    password.0.extend(pairs.iter().map(|pair| u16::from_le_bytes(*pair)));
    if password.0.contains(&0) {
        return Err(invalid_data());
    }
    password.0.push(0);
    Ok(password)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Security::Cryptography::CryptProtectData;

    const ENTROPY: &[u8] = b"entropy of the test";

    fn protect(plain: &[u8], entropy: &[u8]) -> io::Result<Vec<u8>> {
        let (plain, entropy) = (input(plain)?, input(entropy)?);
        let mut out = CRYPT_INTEGER_BLOB::default();
        let flags = CRYPTPROTECT_UI_FORBIDDEN;
        // SAFETY: both inputs are alive during the call and only read; `out` is a valid place for the result.
        if unsafe { CryptProtectData(&plain, null(), &entropy, null(), null(), flags, &mut out) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut made = Plain {
            data: Local(out.pbData.cast()),
            len: out.cbData as usize,
        };
        Ok(made.bytes().to_vec())
    }

    #[test]
    fn a_blob_of_this_account_decrypts_only_with_its_entropy() {
        let refused = |blob: &[u8], entropy: &[u8]| unprotect(blob, entropy).err().and_then(|e| e.raw_os_error());
        assert!(refused(b"no data protection blob", ENTROPY).is_some());
        let units: Vec<u16> = "test p\u{e4}ss \u{1f511}".encode_utf16().collect();
        let plain: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
        let blob = match protect(&plain, ENTROPY) {
            Ok(blob) => blob,
            // A session without data protection: nothing more can be checked.
            Err(error) => return assert!(error.raw_os_error().is_some()),
        };
        let password = unprotect(&blob, ENTROPY).unwrap();
        assert!(password.wide().strip_suffix(&[0]) == Some(&units[..]));
        assert!(refused(&blob, b"another entropy").is_some());
        for bad in [&plain[..3], &[b'a', 0, 0, 0]] {
            let blob = protect(bad, ENTROPY).unwrap();
            assert_eq!(refused(&blob, ENTROPY), Some(ERROR_INVALID_DATA as i32));
        }
    }
}
