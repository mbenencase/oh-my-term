//! What the processes in a tab are doing, asked from libproc: macOS has no `/proc`.

use std::ffi::{CStr, c_int, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

/// Every process in the terminal session led by `leader` other than the leader itself:
/// foreground, background and stopped jobs alike. Returns (pid, name), lowest pid first.
pub fn session_jobs(leader: u32) -> Vec<(u32, String)> {
    let mut out: Vec<(u32, String)> = all_pids()
        .into_iter()
        .filter(|&pid| pid > 0 && pid as u32 != leader)
        .filter(|&pid| unsafe { libc::getsid(pid) } == leader as i32)
        .filter_map(|pid| Some((pid as u32, process_name(pid as u32)?)))
        .collect();
    out.sort();
    out
}

fn all_pids() -> Vec<libc::pid_t> {
    let size = size_of::<libc::pid_t>();
    let mut pids: Vec<libc::pid_t> = vec![0; 4096];
    loop {
        let bytes = (pids.len() * size) as c_int;
        let n = unsafe { libc::proc_listallpids(pids.as_mut_ptr() as *mut c_void, bytes) };
        let n = n.max(0) as usize;
        // A full buffer may have been cut short.
        if n < pids.len() {
            pids.truncate(n);
            return pids;
        }
        pids.resize(pids.len() * 2, 0);
    }
}

/// The short name of a process. The short BSD info is the one flavour that also answers for
/// other users' processes, such as a running `sudo`.
pub fn process_name(pid: u32) -> Option<String> {
    let info: libc::proc_bsdshortinfo = unsafe { pid_info(pid, libc::PROC_PIDT_SHORTBSDINFO) }?;
    let name = unsafe { CStr::from_ptr(info.pbsi_comm.as_ptr()) };
    Some(name.to_string_lossy().into_owned())
}

/// The working directory of a process.
pub fn process_cwd(pid: u32) -> Option<PathBuf> {
    let info: libc::proc_vnodepathinfo = unsafe { pid_info(pid, libc::PROC_PIDVNODEPATHINFO) }?;
    let path = unsafe { CStr::from_ptr(info.pvi_cdir.vip_path.as_ptr().cast()) };
    (!path.is_empty()).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(path.to_bytes())))
}

/// Asks for one flavour of information about a process.
///
/// # Safety
/// `T` must be the plain C struct that `flavor` answers with.
unsafe fn pid_info<T>(pid: u32, flavor: c_int) -> Option<T> {
    let mut info = std::mem::MaybeUninit::<T>::zeroed();
    let size = size_of::<T>() as c_int;
    let n = unsafe { libc::proc_pidinfo(pid as c_int, flavor, 0, info.as_mut_ptr().cast(), size) };
    (n == size).then(|| unsafe { info.assume_init() })
}
