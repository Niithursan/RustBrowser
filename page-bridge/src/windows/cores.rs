//! Which of the computer's processors a page process uses. Many cores show as two processors
//! that share its work, and Windows often puts the two threads that make a page (decision
//! record 0007) on the same one, where they take up to half as long again. So a page process
//! prefers one processor of each core. That is no protection of anything, only about speed.

use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::{mem, ptr};
use windows_sys::Win32::System::SystemInformation::{
    CpuSetInformation, GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION,
};
use windows_sys::Win32::System::Threading::SetProcessDefaultCpuSets;

/// One processor, as Windows numbers it, and the core that it is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Processor {
    id: u32,
    core: (u16, u8),
}

/// The first processor of each core, or none if there is nothing to choose: every core has
/// one, or there is only one core, whose two processors are still better than one.
fn one_of_each_core(processors: &[Processor]) -> Vec<u32> {
    let mut cores = Vec::new();
    let mut ids = Vec::new();
    for processor in processors {
        if !cores.contains(&processor.core) {
            cores.push(processor.core);
            ids.push(processor.id);
        }
    }
    if ids.len() < 2 || ids.len() == processors.len() {
        return Vec::new();
    }
    ids
}

/// All processors of the computer, or none if Windows does not say.
fn processors() -> Vec<Processor> {
    const SIZE: usize = mem::size_of::<SYSTEM_CPU_SET_INFORMATION>();
    let mut bytes = 0;
    // SAFETY: without room for an answer it only says how much there has to be.
    unsafe { GetSystemCpuSetInformation(ptr::null_mut(), 0, &raw mut bytes, ptr::null_mut(), 0) };
    let mut buffer = vec![0u8; bytes as usize];
    // SAFETY: `buffer` has `bytes` bytes to write to. Bytes need no alignment, and nothing is
    // read through the pointer.
    let said = unsafe {
        GetSystemCpuSetInformation(
            buffer.as_mut_ptr().cast(),
            bytes,
            &raw mut bytes,
            ptr::null_mut(),
            0,
        )
    };
    if said == 0 {
        return Vec::new();
    }
    buffer.truncate(bytes as usize);
    let mut left = buffer.as_slice();
    let mut found = Vec::new();
    while left.len() >= SIZE {
        // SAFETY: there are at least as many bytes as the plain data has, which may be any,
        // and the read does not need them aligned.
        let entry =
            unsafe { ptr::read_unaligned(left.as_ptr().cast::<SYSTEM_CPU_SET_INFORMATION>()) };
        if entry.Type == CpuSetInformation {
            // SAFETY: the type says that this is the part of the union that was filled in.
            let set = unsafe { entry.Anonymous.CpuSet };
            found.push(Processor {
                id: set.Id,
                core: (set.Group, set.CoreIndex),
            });
        }
        // Each entry says how long it is.
        left = left
            .get((entry.Size as usize).max(SIZE)..)
            .unwrap_or_default();
    }
    found
}

/// Has the threads of this process prefer one processor of each core. A page process runs
/// without that too, only slower.
pub fn prefer_whole_cores(process: &OwnedHandle) {
    let ids = one_of_each_core(&processors());
    if !ids.is_empty() {
        // SAFETY: the handle is open, and `ids` holds as many numbers as are said.
        unsafe {
            SetProcessDefaultCpuSets(process.as_raw_handle(), ids.as_ptr(), ids.len() as u32)
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn computer(cores: &[(u16, u8)]) -> Vec<Processor> {
        let numbered = (256..).zip(cores);
        numbered.map(|(id, &core)| Processor { id, core }).collect()
    }

    #[test]
    fn one_processor_of_each_core_is_chosen_where_there_is_a_choice() {
        let two_each = computer(&[(0, 0), (0, 0), (0, 2), (0, 2), (1, 0), (1, 0)]);
        assert_eq!(one_of_each_core(&two_each), [256, 258, 260]);
        // Cores of two kinds, of which only the large ones have two.
        let mixed = computer(&[(0, 0), (0, 0), (0, 2), (0, 3)]);
        assert_eq!(one_of_each_core(&mixed), [256, 258, 259]);
        for nothing in [&[(0, 0), (0, 0)][..], &[(0, 0), (0, 1), (0, 2)], &[]] {
            assert!(one_of_each_core(&computer(nothing)).is_empty());
        }
    }

    #[test]
    fn windows_says_which_processors_there_are() {
        let count = std::thread::available_parallelism().unwrap().get();
        assert!(processors().len() >= count);
    }
}
