//! The standard handles of a new process and the attribute list that names what it inherits and its job (R-077, R-133).

use std::fs::File;
use std::io;
use std::marker::PhantomData;
use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation};
use windows_sys::Win32::System::Threading::{
    DeleteProcThreadAttributeList, InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST, UpdateProcThreadAttribute,
};

use crate::job::Job;

/// The standard handles of a new process, both inheritable; closed on drop.
pub struct StdHandles {
    input: File,
    output: File,
}

impl StdHandles {
    /// `NUL` as input and one new file at `output` for both outputs; a file that exists already is an error.
    pub fn new(output: &Path) -> io::Result<StdHandles> {
        let handles = StdHandles {
            input: File::open("NUL")?,
            output: File::create_new(output)?,
        };
        inheritable(&handles.input)?;
        inheritable(&handles.output)?;
        Ok(handles)
    }

    /// The standard input.
    pub fn input(&self) -> BorrowedHandle<'_> {
        self.input.as_handle()
    }

    /// The standard output, which is the standard error too.
    pub fn output(&self) -> BorrowedHandle<'_> {
        self.output.as_handle()
    }
}

fn inheritable(file: &File) -> io::Result<()> {
    // SAFETY: `file` owns an open handle.
    if unsafe { SetHandleInformation(file.as_raw_handle(), HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// An owned process attribute list: the new process inherits the two standard handles and no other, and starts in
/// the job. It borrows their owners, so the handles stay open as long as the list lives.
pub struct AttributeList<'a> {
    /// The memory of the list, aligned for its pointers.
    buffer: Vec<u64>,
    /// Input, output and job: the list keeps pointers into this memory, which never grows.
    values: Vec<HANDLE>,
    owners: PhantomData<(&'a StdHandles, &'a Job)>,
}

impl<'a> AttributeList<'a> {
    /// The list for a process with the standard handles `std` that starts in `job`.
    pub fn new(std: &'a StdHandles, job: &'a Job) -> io::Result<AttributeList<'a>> {
        let mut size = 0;
        // SAFETY: with a null list the call only writes the size needed for two attributes.
        unsafe { InitializeProcThreadAttributeList(null_mut(), 2, 0, &mut size) };
        if size == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut buffer = vec![0u64; size.div_ceil(size_of::<u64>())];
        // SAFETY: `buffer` has at least `size` writable bytes, aligned for the list.
        if unsafe { InitializeProcThreadAttributeList(buffer.as_mut_ptr().cast(), 2, 0, &mut size) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let handles = [std.input(), std.output(), job.as_handle()];
        // From here drop deletes the initialized list, also when an update fails.
        let mut list = AttributeList {
            buffer,
            values: handles.iter().map(AsRawHandle::as_raw_handle).collect(),
            owners: PhantomData,
        };
        let (inherited, jobs) = list.values.split_at(2);
        let attributes = [
            (PROC_THREAD_ATTRIBUTE_HANDLE_LIST, inherited),
            (PROC_THREAD_ATTRIBUTE_JOB_LIST, jobs),
        ];
        let raw = list.buffer.as_mut_ptr().cast();
        for (attribute, value) in attributes {
            // SAFETY: `raw` is the initialized list with room for both attributes; `value` is a slice of
            // `list.values`, which lives and stays in place until after the list is deleted.
            let set = unsafe {
                UpdateProcThreadAttribute(
                    raw,
                    0,
                    attribute as usize,
                    value.as_ptr().cast(),
                    size_of_val(value),
                    null_mut(),
                    null(),
                )
            };
            if set == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(list)
    }

    /// The pointer for the start of a process, valid as long as `self` lives.
    #[allow(dead_code, reason = "read by the process start, the next module of this crate")]
    pub(crate) fn as_ptr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.buffer.as_mut_ptr().cast()
    }
}

impl Drop for AttributeList<'_> {
    fn drop(&mut self) {
        // SAFETY: `buffer` holds an initialized list that only this owner deletes, once.
        unsafe { DeleteProcThreadAttributeList(self.buffer.as_mut_ptr().cast()) };
    }
}

#[cfg(test)]
mod tests {
    use kapel_model::testdir::TestDir;
    use super::*;

    #[test]
    fn handles_and_list_are_made_for_a_temp_file_and_an_empty_job() {
        let path_dir = TestDir::new("attrs").unwrap();
        let path = path_dir.join("test.out");
        let std = StdHandles::new(&path).unwrap();
        let job = Job::kill_on_close().unwrap();
        drop(AttributeList::new(&std, &job).unwrap());
        drop(std);
        std::fs::remove_file(&path).unwrap();
    }
}
