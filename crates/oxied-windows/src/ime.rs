//! Input methods, for languages with more characters than keys. What is being
//! composed is drawn by the view itself; the list of candidates is a window
//! of the input method, which is told where the caret is.

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::Input::Ime::{
    CANDIDATEFORM, CFS_EXCLUDE, CFS_POINT, COMPOSITIONFORM, CPS_COMPLETE, GCS_CURSORPOS, HIMC,
    IME_COMPOSITION_STRING, ImmAssociateContext, ImmGetCompositionStringW, ImmGetContext,
    ImmNotifyIME, ImmReleaseContext, ImmSetCandidateWindow, ImmSetCompositionWindow,
    NI_COMPOSITIONSTR,
};

/// Runs with the input context of a window, if it has one.
fn with<T>(hwnd: HWND, run: impl FnOnce(HIMC) -> T) -> Option<T> {
    // SAFETY: a live window of this thread; the context is given back.
    unsafe {
        let context = ImmGetContext(hwnd);
        if context.is_invalid() {
            return None;
        }
        let result = run(context);
        let _ = ImmReleaseContext(hwnd, context);
        Some(result)
    }
}

/// No input method for this window: its keys are digits.
pub fn switch_off(hwnd: HWND) {
    // SAFETY: a live window of this thread.
    unsafe { ImmAssociateContext(hwnd, HIMC::default()) };
}

pub fn text(hwnd: HWND, which: IME_COMPOSITION_STRING) -> String {
    let units = with(hwnd, |context| {
        // SAFETY: the first call asks for the size in bytes, for which the
        // buffer of the second has room.
        unsafe {
            let size = ImmGetCompositionStringW(context, which, None, 0);
            let mut units = vec![0_u16; usize::try_from(size).unwrap_or(0) / 2];
            let to = Some(units.as_mut_ptr().cast());
            let read = ImmGetCompositionStringW(context, which, to, units.len() as u32 * 2);
            units.truncate(usize::try_from(read).unwrap_or(0) / 2);
            units
        }
    });
    String::from_utf16_lossy(&units.unwrap_or_default())
}

/// Where the caret is in what is composed, in UTF-16 units.
pub fn caret(hwnd: HWND) -> usize {
    // SAFETY: only returns a number.
    let read = |context| unsafe { ImmGetCompositionStringW(context, GCS_CURSORPOS, None, 0) };
    let at = with(hwnd, read).unwrap_or(0);
    usize::try_from(at & 0xFFFF).unwrap_or(0)
}

/// Shows candidates below or above this row, but not over it.
pub fn place(hwnd: HWND, caret: POINT, height: i32) {
    let row = RECT {
        left: caret.x,
        top: caret.y,
        right: caret.x + 1,
        bottom: caret.y + height,
    };
    let candidates = CANDIDATEFORM {
        dwIndex: 0,
        dwStyle: CFS_EXCLUDE,
        ptCurrentPos: caret,
        rcArea: row,
    };
    let composition = COMPOSITIONFORM {
        dwStyle: CFS_POINT,
        ptCurrentPos: caret,
        rcArea: row,
    };
    // SAFETY: both structures outlive the calls.
    with(hwnd, |context| unsafe {
        let _ = ImmSetCompositionWindow(context, &composition);
        let _ = ImmSetCandidateWindow(context, &candidates);
    });
}

/// Takes what is composed as it is.
pub fn finish(hwnd: HWND) {
    // SAFETY: plain numbers.
    with(hwnd, |context| unsafe {
        let _ = ImmNotifyIME(context, NI_COMPOSITIONSTR, CPS_COMPLETE, 0);
    });
}
