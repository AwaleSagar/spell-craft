//! The Windows clipboard: Copy, and lending it to a single Paste.
use std::{thread::sleep, time::Duration};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{GlobalFree, HWND},
        System::{DataExchange::*, Memory::*},
    },
};

const CF_BITMAP: u32 = 2;
const CF_METAFILEPICT: u32 = 3;
const CF_DIB: u32 = 8;
const CF_PALETTE: u32 = 9;
const CF_UNICODETEXT: u32 = 13;
const CF_ENHMETAFILE: u32 = 14;
const CF_DIBV5: u32 = 17;
const MAX_SAVED: usize = 16 * 1024 * 1024;

/// An open clipboard. Closes when dropped.
struct Open;
impl Open {
    fn new(owner: HWND) -> Option<Self> {
        // Another app, such as a clipboard manager, may hold it for a moment.
        (0..10)
            .any(|i| {
                if i > 0 {
                    sleep(Duration::from_millis(20));
                }
                unsafe { OpenClipboard(owner) != 0 }
            })
            .then_some(Self)
    }
    fn put(&self, format: u32, bytes: &[u8]) -> bool {
        unsafe {
            let mem = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
            if mem.is_null() {
                return false;
            }
            let dst = GlobalLock(mem);
            if !dst.is_null() {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst.cast(), bytes.len());
                GlobalUnlock(mem);
                // Only a successful SetClipboardData transfers ownership.
                if !SetClipboardData(format, mem).is_null() {
                    return true;
                }
            }
            GlobalFree(mem);
            false
        }
    }
    fn put_text(&self, text: &str) -> bool {
        let bytes: Vec<u8> = text
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        self.put(CF_UNICODETEXT, &bytes)
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}

pub fn copy(owner: HWND, text: &str) -> bool {
    if text.contains('\0') {
        return false;
    }
    let Some(open) = Open::new(owner) else {
        return false;
    };
    unsafe { EmptyClipboard() != 0 && open.put_text(text) }
}

/// Every format that can be copied and given back. None when something on the
/// clipboard would be lost, or when its owner asked for it not to be kept.
fn save(_open: &Open) -> Option<Vec<(u32, Vec<u8>)>> {
    unsafe {
        let private = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
        let bitmap = [CF_DIB, CF_DIBV5]
            .iter()
            .any(|f| IsClipboardFormatAvailable(*f) != 0);
        let mut saved = Vec::new();
        let mut left = MAX_SAVED;
        let mut format = 0;
        loop {
            format = EnumClipboardFormats(format);
            if format == 0 {
                return Some(saved);
            }
            if format == private {
                return None;
            }
            match format {
                // Windows derives these again from the bitmap data kept below.
                CF_BITMAP | CF_PALETTE if bitmap => continue,
                // Handles, not memory: these cannot be copied byte for byte.
                CF_BITMAP
                | CF_PALETTE
                | CF_METAFILEPICT
                | CF_ENHMETAFILE
                | 0x80..=0x8e
                | 0x200..=0x3ff => return None,
                _ => (),
            }
            let mem = GetClipboardData(format);
            // Formats an app only offers as an object have no memory to keep.
            if mem.is_null() {
                continue;
            }
            let size = GlobalSize(mem);
            let src = GlobalLock(mem);
            if src.is_null() {
                continue;
            }
            let fits = size <= left;
            if fits {
                left -= size;
                saved.push((
                    format,
                    std::slice::from_raw_parts(src.cast::<u8>(), size).to_vec(),
                ));
            }
            GlobalUnlock(mem);
            if !fits {
                return None;
            }
        }
    }
}

/// What was on the clipboard. Given back when dropped.
pub struct Saved {
    owner: HWND,
    formats: Vec<(u32, Vec<u8>)>,
}
impl Saved {
    fn from(owner: HWND, open: &Open) -> Result<Self, &'static str> {
        let formats = save(open).ok_or("the clipboard cannot be preserved")?;
        Ok(Self { owner, formats })
    }
    #[cfg(test)]
    pub fn new(owner: HWND) -> Result<Self, &'static str> {
        Self::from(owner, &Open::new(owner).ok_or("the clipboard is busy")?)
    }
}
impl Drop for Saved {
    fn drop(&mut self) {
        let restored = Open::new(self.owner).is_some_and(|open| {
            (unsafe { EmptyClipboard() }) != 0
                && self.formats.iter().all(|(f, bytes)| open.put(*f, bytes))
        });
        if !restored {
            log::warn!("Could not restore the clipboard after Paste");
        }
    }
}

/// Holds text for one Paste, then gives the previous contents back unless the
/// user copied something else meanwhile.
pub struct Borrowed {
    saved: Option<Saved>,
    sequence: u32,
}

impl Borrowed {
    pub fn new(owner: HWND, text: &str) -> Result<Self, &'static str> {
        let open = Open::new(owner).ok_or("the clipboard is busy")?;
        let saved = Saved::from(owner, &open);
        // `open` must close before `saved` can write anything back.
        let saved = match saved {
            Ok(saved) if unsafe { EmptyClipboard() } != 0 => saved,
            Ok(saved) => {
                std::mem::forget(saved);
                return Err("the clipboard is busy");
            }
            Err(why) => return Err(why),
        };
        let ok = open.put_text(text);
        // Keep the rewrite out of clipboard history, cloud sync and managers.
        for name in [
            w!("ExcludeClipboardContentFromMonitorProcessing"),
            w!("CanIncludeInClipboardHistory"),
            w!("CanUploadToCloudClipboard"),
        ] {
            open.put(unsafe { RegisterClipboardFormatW(name) }, &[0; 4]);
        }
        drop(open);
        let borrowed = Self {
            saved: Some(saved),
            sequence: unsafe { GetClipboardSequenceNumber() },
        };
        ok.then_some(borrowed).ok_or("the clipboard is busy")
    }
    pub fn ours(&self) -> bool {
        unsafe { GetClipboardSequenceNumber() == self.sequence }
    }
}

impl Drop for Borrowed {
    fn drop(&mut self) {
        // A newer copy is the user's. Leave it, and drop the old contents.
        if !self.ours() {
            std::mem::forget(self.saved.take());
        }
    }
}
