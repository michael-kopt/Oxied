//! The clipboard: text for every program, and the bytes as they were in the
//! file for this one.

use std::sync::Arc;

use oxied_core::editor::Clip;
use oxied_core::encoding::Encoding;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::core::{Result, w};

/// A byte for the encoding, eight for the length, and the bytes. Windows
/// may hand over more than was given to it, so the length is needed.
const HEADER: usize = 9;
const NO_ENCODING: u8 = 255;

/// Closes the clipboard when it is dropped.
struct Opened;

impl Opened {
    fn new(owner: HWND) -> Result<Self> {
        let mut tries = 0;
        loop {
            // SAFETY: a live window of this thread; closed on drop.
            match unsafe { OpenClipboard(Some(owner)) } {
                Ok(()) => return Ok(Self),
                // Programs that watch the clipboard hold it for a moment.
                Err(error) if tries == 10 => return Err(error),
                Err(_) => tries += 1,
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn read(&self, format: u32) -> Option<Vec<u8>> {
        // SAFETY: the clipboard is open and owns the memory, which is locked
        // while it is copied and has the size that Windows says.
        unsafe {
            let memory = HGLOBAL(GetClipboardData(format).ok()?.0);
            let size = GlobalSize(memory);
            let data = GlobalLock(memory).cast::<u8>();
            if data.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(data, size).to_vec();
            let _ = GlobalUnlock(memory);
            Some(bytes)
        }
    }

    fn write(&self, format: u32, parts: &[&[u8]]) -> Result<()> {
        let size = parts.iter().map(|part| part.len()).sum();
        // SAFETY: the memory has room for all parts. The clipboard takes it
        // over; if it does not, it is freed here.
        unsafe {
            let memory = GlobalAlloc(GMEM_MOVEABLE, size)?;
            let mut to = GlobalLock(memory).cast::<u8>();
            if to.is_null() {
                let error = windows::core::Error::from_thread();
                let _ = GlobalFree(Some(memory));
                return Err(error);
            }
            for part in parts {
                to.copy_from_nonoverlapping(part.as_ptr(), part.len());
                to = to.add(part.len());
            }
            let _ = GlobalUnlock(memory);
            if let Err(error) = SetClipboardData(format, Some(HANDLE(memory.0))) {
                let _ = GlobalFree(Some(memory));
                return Err(error);
            }
        }
        Ok(())
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        // SAFETY: opened in `new`.
        let _ = unsafe { CloseClipboard() };
    }
}

fn own_format() -> u32 {
    // SAFETY: a static string; the same name gives the same number.
    unsafe { RegisterClipboardFormatW(w!("Oxied Bytes")) }
}

/// Replaces what is on the clipboard.
pub fn set(owner: HWND, text: &str, bytes: &[u8], encoding: Option<Encoding>) -> Result<()> {
    let clipboard = Opened::new(owner)?;
    // SAFETY: it is open and belongs to our window from here on.
    unsafe { EmptyClipboard()? };
    let wide: Vec<u8> = text
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let place = Encoding::ALL.iter().position(|&e| Some(e) == encoding);
    let tag = [place.map_or(NO_ENCODING, |place| place as u8)];
    let length = (bytes.len() as u64).to_le_bytes();
    clipboard.write(own_format(), &[&tag, &length, bytes])?;
    clipboard.write(u32::from(CF_UNICODETEXT.0), &[&wide])
}

/// Puts only text there.
pub fn set_text(owner: HWND, text: &str) -> Result<()> {
    let clipboard = Opened::new(owner)?;
    // SAFETY: it is open and belongs to our window from here on.
    unsafe { EmptyClipboard()? };
    let wide = text.encode_utf16().chain([0]);
    let wide: Vec<u8> = wide.flat_map(u16::to_le_bytes).collect();
    clipboard.write(u32::from(CF_UNICODETEXT.0), &[&wide])
}

pub fn get(owner: HWND) -> Result<Clip> {
    let clipboard = Opened::new(owner)?;
    let text = clipboard.read(u32::from(CF_UNICODETEXT.0)).map(|bytes| {
        let pairs = bytes.as_chunks::<2>().0.iter();
        let units = pairs.map(|pair| u16::from_le_bytes(*pair));
        let units: Vec<u16> = units.take_while(|&unit| unit != 0).collect();
        Arc::from(String::from_utf16_lossy(&units))
    });
    let bytes = clipboard.read(own_format()).and_then(|data| {
        let length = u64::from_le_bytes(data.get(1..HEADER)?.try_into().ok()?);
        let bytes = data.get(HEADER..)?.get(..usize::try_from(length).ok()?)?;
        let encoding = Encoding::ALL.get(usize::from(data[0])).copied();
        Some((Arc::from(bytes), encoding))
    });
    Ok(Clip { text, bytes })
}
