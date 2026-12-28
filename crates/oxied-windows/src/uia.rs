//! What screen readers get, through UI Automation: the visible rows of a view
//! as text, its caret and selection. Never more than is visible, so nothing
//! they ask for can start reading a whole file.
//!
//! In the hex view a byte takes the place of a character. It reads as its
//! digits and, if ASCII has one, its character: `41 A`. The first of a row
//! has the offset before it.

use std::cell::RefCell;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use oxied_core::editor::{Command, Frame, Rows, View};
use oxied_core::hex;
use oxied_core::rows;
use windows::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::System::Variant::{VARIANT, VT_R8, VT_UNKNOWN};
use windows::Win32::UI::Accessibility::{
    IRawElementProviderSimple, IRawElementProviderSimple_Impl, ITextProvider, ITextProvider_Impl,
    ITextRangeProvider, ITextRangeProvider_Impl, ProviderOptions,
    ProviderOptions_ServerSideProvider, ProviderOptions_UseComThreading, SupportedTextSelection,
    SupportedTextSelection_Single, TextPatternRangeEndpoint, TextPatternRangeEndpoint_Start,
    TextUnit, TextUnit_Character, TextUnit_Line, TextUnit_Paragraph, TextUnit_Word,
    UIA_ControlTypePropertyId, UIA_DocumentControlTypeId, UIA_E_ELEMENTNOTAVAILABLE,
    UIA_HasKeyboardFocusPropertyId, UIA_IsContentElementPropertyId, UIA_IsControlElementPropertyId,
    UIA_IsKeyboardFocusablePropertyId, UIA_IsReadOnlyAttributeId, UIA_NamePropertyId,
    UIA_PATTERN_ID, UIA_PROPERTY_ID, UIA_TEXTATTRIBUTE_ID, UIA_Text_TextChangedEventId,
    UIA_Text_TextSelectionChangedEventId, UIA_TextPatternId, UiaClientsAreListening,
    UiaGetReservedNotSupportedValue, UiaHostProviderFromHwnd, UiaPoint, UiaRaiseAutomationEvent,
    UiaReturnRawElementProvider, UiaRootObjectId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, SendMessageW};
use windows::core::{BOOL, BSTR, IUnknown, Interface, Ref, Result, implement};

use windows_core::{AsImpl, IUnknownImpl};

use crate::viewport::{self, State};

/// Answers WM_GETOBJECT when UI Automation asks.
pub fn provide(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    if lparam.0 as i32 != UiaRootObjectId {
        return None;
    }
    let element: IRawElementProviderSimple = Element::new(hwnd).into();
    // SAFETY: answers the message being handled with an object of ours.
    Some(unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &element) })
}

/// Lets go of what screen readers hold of a window that goes away.
pub fn forget(hwnd: HWND) {
    // SAFETY: this call with zeros is documented for WM_DESTROY.
    unsafe {
        let none = None::<&IRawElementProviderSimple>;
        UiaReturnRawElementProvider(hwnd, WPARAM(0), LPARAM(0), none);
    }
}

/// What screen readers were told last.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Announced {
    caret: u64,
    selection: Range<u64>,
    top: u64,
    revision: u64,
}

/// Tells screen readers what changed. Call it when that is on screen.
pub fn announce(hwnd: HWND, state: &State, last: &RefCell<Announced>) {
    // SAFETY: asks whether anyone listens, and who has the keyboard.
    if !unsafe { UiaClientsAreListening() }.as_bool() {
        return;
    }
    let Some(editor) = state.editor() else { return };
    let now = {
        let editor = editor.borrow();
        Announced {
            caret: editor.caret(),
            selection: editor.selection(),
            top: editor.top(state.view()),
            revision: editor.revision(),
        }
    };
    let old = last.replace(now.clone());
    let element: IRawElementProviderSimple = Element::new(hwnd).into();
    // SAFETY: tells of an element of this live window; no borrow is held.
    unsafe {
        if (old.top, old.revision) != (now.top, now.revision) {
            let _ = UiaRaiseAutomationEvent(&element, UIA_Text_TextChangedEventId);
        }
        if (old.caret, &old.selection) != (now.caret, &now.selection) && GetFocus() == hwnd {
            let _ = UiaRaiseAutomationEvent(&element, UIA_Text_TextSelectionChangedEventId);
        }
    }
}

/// A character, or a byte of the hex view, in the text of a [`Snapshot`].
#[derive(Debug, Clone, Copy, PartialEq)]
struct Unit {
    /// Where it starts in the text, in UTF-16 units.
    at: usize,
    offset: u64,
    /// The row and the columns it takes on screen.
    row: usize,
    column: usize,
    width: usize,
    space: bool,
}

/// The visible rows, as they were when a screen reader asked.
#[derive(Debug, Default, PartialEq)]
struct Snapshot {
    text: Vec<u16>,
    units: Vec<Unit>,
    /// Where rows start in the text.
    lines: Vec<usize>,
    left: usize,
    caret: u64,
    selection: Range<u64>,
}

impl Snapshot {
    fn new(frame: &Frame, format: hex::Format) -> Self {
        let mut snap = Self {
            left: frame.left,
            caret: frame.caret,
            selection: frame.selection.clone(),
            ..Default::default()
        };
        match &frame.rows {
            Rows::Hex(rows) => {
                let digits = hex::offset_digits(frame.len);
                for (index, row) in rows.iter().enumerate() {
                    snap.lines.push(snap.text.len());
                    let bytes = row.bytes.as_deref().unwrap_or_default();
                    for (i, &byte) in bytes.iter().enumerate() {
                        let mut text = String::new();
                        if i == 0 {
                            text = format!("{:0digits$X}: ", row.offset);
                        }
                        text += &format!("{byte:02X}");
                        if let Some(c) = hex::character(byte) {
                            text.extend([' ', c]);
                        }
                        text += if i + 1 == bytes.len() { "\n" } else { ", " };
                        let column = viewport::hex_place(frame.len, format, i);
                        snap.push(&text, row.offset + i as u64, index, column, 2);
                    }
                }
            }
            Rows::Text(rows) => {
                for (index, row) in rows.iter().enumerate() {
                    snap.lines.push(snap.text.len());
                    let mut column = 0;
                    let mut last = None;
                    for (i, c) in row.text.chars().enumerate() {
                        let offset = row.cells.get(i).copied().unwrap_or(row.start);
                        let width = rows::width(c);
                        // The spaces of a tab have one offset.
                        if last == Some(offset) && !row.cells.is_empty() {
                            if let Some(unit) = snap.units.last_mut() {
                                unit.width += width;
                            }
                        } else {
                            snap.push(c.encode_utf8(&mut [0; 4]), offset, index, column, width);
                        }
                        last = Some(offset);
                        column += width;
                    }
                    if row.broke {
                        snap.push("\n", row.end, index, column, 1);
                    }
                }
            }
        }
        snap
    }

    fn push(&mut self, text: &str, offset: u64, row: usize, column: usize, width: usize) {
        self.units.push(Unit {
            at: self.text.len(),
            offset,
            row,
            column,
            width,
            space: text.trim().is_empty(),
        });
        self.text.extend(text.encode_utf16());
    }

    /// Where the unit at this offset of the file starts in the text.
    fn index(&self, offset: u64) -> usize {
        let after = self.units.partition_point(|unit| unit.offset < offset);
        self.units
            .get(after)
            .map_or(self.text.len(), |unit| unit.at)
    }

    fn offset(&self, index: usize) -> Option<u64> {
        let after = self.units.partition_point(|unit| unit.at < index);
        match self.units.get(after) {
            Some(unit) => Some(unit.offset),
            None => self.units.last().map(|unit| unit.offset + 1),
        }
    }

    /// Where units of this kind start, and the end of the text.
    #[allow(non_upper_case_globals)]
    fn limits(&self, kind: TextUnit, hex: bool) -> Vec<usize> {
        let mut limits: Vec<usize> = match kind {
            TextUnit_Character => self.units.iter().map(|unit| unit.at).collect(),
            TextUnit_Word if hex => self.units.iter().map(|unit| unit.at).collect(),
            TextUnit_Word => {
                let mut space = true;
                let starts = self.units.iter().filter(|unit| {
                    let start = space && !unit.space;
                    space = unit.space;
                    start
                });
                [0].into_iter().chain(starts.map(|unit| unit.at)).collect()
            }
            TextUnit_Line | TextUnit_Paragraph => self.lines.clone(),
            // Formats, pages and the document are all there is.
            _ => vec![0],
        };
        limits.push(self.text.len());
        limits.dedup();
        limits
    }
}

/// Moves over sorted limits from any place; the new place and the steps made.
fn walk(limits: &[usize], from: usize, count: i32) -> (usize, i32) {
    let (mut at, mut made) = (from, 0);
    while made != count {
        let next = if count > 0 {
            limits.iter().copied().find(|&limit| limit > at)
        } else {
            limits.iter().copied().rev().find(|&limit| limit < at)
        };
        let Some(next) = next else { break };
        at = next;
        made += count.signum();
    }
    (at, made)
}

/// An array for UI Automation, which frees it.
fn array<T>(kind: windows::Win32::System::Variant::VARENUM, items: &[*const T]) -> *mut SAFEARRAY {
    // SAFETY: a new array with room for every item; each is copied, or, when
    // it is an object, counted.
    unsafe {
        let array = SafeArrayCreateVector(kind, 0, items.len() as u32);
        if !array.is_null() {
            for (i, &item) in items.iter().enumerate() {
                let _ = SafeArrayPutElement(array, &(i as i32), item.cast());
            }
        }
        array
    }
}

fn ranges(range: ITextRangeProvider) -> Result<*mut SAFEARRAY> {
    let unknown: IUnknown = range.cast()?;
    Ok(array(VT_UNKNOWN, &[unknown.as_raw().cast_const()]))
}

/// The state of a view. Calls come on its thread, as the options say; any
/// other is refused, because only that thread may use the state.
fn living(hwnd: HWND) -> Result<&'static State> {
    // SAFETY: asks whose window it is, which is nobody's when it is gone.
    let here = unsafe { GetWindowThreadProcessId(hwnd, None) == GetCurrentThreadId() };
    let state = if here { viewport::state(hwnd) } else { None };
    state.ok_or(windows::core::Error::from_hresult(windows::core::HRESULT(
        UIA_E_ELEMENTNOTAVAILABLE as i32,
    )))
}

#[implement(IRawElementProviderSimple, ITextProvider, Agile = false)]
struct Element(usize);

impl Element {
    fn new(hwnd: HWND) -> Self {
        Self(hwnd.0 as usize)
    }

    fn hwnd(&self) -> HWND {
        HWND(self.0 as *mut _)
    }

    fn snapshot(&self) -> Result<Arc<Snapshot>> {
        let state = living(self.hwnd())?;
        let Some(editor) = state.editor() else {
            let mut snap = Snapshot::default();
            snap.lines.push(0);
            for (i, c) in state.message().chars().enumerate() {
                snap.push(c.encode_utf8(&mut [0; 4]), i as u64, 0, i, 1);
            }
            return Ok(Arc::new(snap));
        };
        let editor = editor.borrow();
        let frame = editor.frame(state.view());
        Ok(Arc::new(Snapshot::new(&frame, editor.format())))
    }

    fn part(&self, snap: Arc<Snapshot>, range: Range<usize>) -> Result<ITextRangeProvider> {
        Ok(TextRange {
            hwnd: self.0,
            hex: living(self.hwnd())?.view() == View::Hex,
            snap,
            start: AtomicUsize::new(range.start),
            end: AtomicUsize::new(range.end),
        }
        .into())
    }
}

#[allow(non_upper_case_globals)]
impl IRawElementProviderSimple_Impl for Element_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
    }

    fn GetPatternProvider(&self, id: UIA_PATTERN_ID) -> Result<IUnknown> {
        if id == UIA_TextPatternId {
            self.to_interface::<ITextProvider>().cast()
        } else {
            // No error: the pattern is not there.
            Err(windows::core::Error::empty())
        }
    }

    fn GetPropertyValue(&self, id: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let state = living(self.hwnd())?;
        Ok(match id {
            UIA_ControlTypePropertyId => VARIANT::from(UIA_DocumentControlTypeId.0),
            UIA_NamePropertyId => VARIANT::from(match state.view() {
                View::Hex => "Hex view",
                View::Text => "Text view",
            }),
            UIA_IsKeyboardFocusablePropertyId
            | UIA_IsControlElementPropertyId
            | UIA_IsContentElementPropertyId => VARIANT::from(true),
            // SAFETY: asks who has the keyboard.
            UIA_HasKeyboardFocusPropertyId => VARIANT::from(unsafe { GetFocus() } == self.hwnd()),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: the window is checked by the call.
        unsafe { UiaHostProviderFromHwnd(self.hwnd()) }
    }
}

impl ITextProvider_Impl for Element_Impl {
    fn GetSelection(&self) -> Result<*mut SAFEARRAY> {
        let snap = self.snapshot()?;
        let range = if snap.selection.is_empty() {
            let caret = snap.index(snap.caret);
            caret..caret
        } else {
            snap.index(snap.selection.start)..snap.index(snap.selection.end)
        };
        ranges(self.part(snap, range)?)
    }

    fn GetVisibleRanges(&self) -> Result<*mut SAFEARRAY> {
        ranges(self.DocumentRange()?)
    }

    fn RangeFromChild(&self, _child: Ref<IRawElementProviderSimple>) -> Result<ITextRangeProvider> {
        Err(E_INVALIDARG.into())
    }

    fn RangeFromPoint(&self, point: &UiaPoint) -> Result<ITextRangeProvider> {
        let snap = self.snapshot()?;
        let state = living(self.hwnd())?;
        let place = Place::new(self.hwnd(), state);
        let distance = |unit: &Unit| {
            let [left, top, width, height] = place.area(unit, unit, snap.left);
            let x = (point.x - left - width / 2.0).abs();
            let y = ((point.y - top - height / 2.0) / height).round().abs();
            y * 1.0e6 + x
        };
        let nearest = snap.units.iter();
        let nearest = nearest.min_by(|a, b| distance(a).total_cmp(&distance(b)));
        let at = nearest.map_or(0, |unit| unit.at);
        self.part(snap, at..at)
    }

    fn DocumentRange(&self) -> Result<ITextRangeProvider> {
        let snap = self.snapshot()?;
        let all = 0..snap.text.len();
        self.part(snap, all)
    }

    fn SupportedTextSelection(&self) -> Result<SupportedTextSelection> {
        Ok(SupportedTextSelection_Single)
    }
}

/// Turns rows and columns into places on the screen.
struct Place {
    origin: POINT,
    scale: f32,
    width: f32,
    height: f32,
}

impl Place {
    fn new(hwnd: HWND, state: &State) -> Self {
        let mut origin = POINT::default();
        // SAFETY: an out-parameter, for a live window.
        let _ = unsafe { ClientToScreen(hwnd, &mut origin) };
        Self {
            origin,
            scale: viewport::scale(hwnd),
            width: state.fonts().width,
            height: state.fonts().height.get(),
        }
    }

    /// Left, top, width and height from one unit to another of its row.
    fn area(&self, first: &Unit, last: &Unit, left: usize) -> [f64; 4] {
        let x = |column: usize| {
            let columns = column.max(left) - left;
            (viewport::margin() + columns as f32 * self.width) / self.scale
        };
        let y = (viewport::margin() + first.row as f32 * self.height) / self.scale;
        let (from, to) = (x(first.column), x(last.column + last.width));
        [
            f64::from(self.origin.x) + f64::from(from),
            f64::from(self.origin.y) + f64::from(y),
            f64::from(to - from),
            f64::from(self.height / self.scale),
        ]
    }
}

#[implement(ITextRangeProvider, Agile = false)]
struct TextRange {
    hwnd: usize,
    hex: bool,
    snap: Arc<Snapshot>,
    start: AtomicUsize,
    end: AtomicUsize,
}

impl TextRange {
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    fn start(&self) -> usize {
        self.start.load(Ordering::Relaxed)
    }

    fn end(&self) -> usize {
        self.end.load(Ordering::Relaxed)
    }

    fn copy(&self, start: usize, end: usize) -> ITextRangeProvider {
        TextRange {
            hwnd: self.hwnd,
            hex: self.hex,
            snap: self.snap.clone(),
            start: AtomicUsize::new(start),
            end: AtomicUsize::new(end),
        }
        .into()
    }

    fn end_point(&self, which: TextPatternRangeEndpoint) -> usize {
        if which == TextPatternRangeEndpoint_Start {
            self.start()
        } else {
            self.end()
        }
    }

    /// Moves one end; the other one goes along when they would cross.
    fn set(&self, which: TextPatternRangeEndpoint, at: usize) {
        if which == TextPatternRangeEndpoint_Start {
            self.start.store(at, Ordering::Relaxed);
            self.end.store(self.end().max(at), Ordering::Relaxed);
        } else {
            self.end.store(at, Ordering::Relaxed);
            self.start.store(self.start().min(at), Ordering::Relaxed);
        }
    }

    fn select(&self, start: usize, end: usize) -> Result<()> {
        let state = living(self.hwnd())?;
        let (Some(editor), Some(from), Some(to)) = (
            state.editor(),
            self.snap.offset(start),
            self.snap.offset(end),
        ) else {
            return Ok(());
        };
        {
            let mut editor = editor.borrow_mut();
            editor.command(state.view(), Command::Place(from, false));
            editor.command(state.view(), Command::Place(to, true));
        }
        // SAFETY: tells the parent of this live window, with plain values.
        unsafe {
            if let Ok(parent) = windows::Win32::UI::WindowsAndMessaging::GetParent(self.hwnd()) {
                SendMessageW(parent, viewport::WM_APP_CHANGED, None, None);
            }
        }
        Ok(())
    }
}

/// The range behind an interface that this program made.
fn ours<'a>(range: &'a Ref<ITextRangeProvider>) -> Result<&'a TextRange> {
    // SAFETY: UI Automation only passes back ranges of the same provider, all
    // of which are made here.
    unsafe { Ok(range.ok()?.as_impl()) }
}

impl ITextRangeProvider_Impl for TextRange_Impl {
    fn Clone(&self) -> Result<ITextRangeProvider> {
        Ok(self.copy(self.start(), self.end()))
    }

    fn Compare(&self, range: Ref<ITextRangeProvider>) -> Result<BOOL> {
        let other = ours(&range)?;
        let ends = |range: &TextRange| {
            let (start, end) = (range.start(), range.end());
            (range.snap.offset(start), range.snap.offset(end))
        };
        Ok((self.hwnd == other.hwnd && ends(self) == ends(other)).into())
    }

    fn CompareEndpoints(
        &self,
        which: TextPatternRangeEndpoint,
        range: Ref<ITextRangeProvider>,
        other_which: TextPatternRangeEndpoint,
    ) -> Result<i32> {
        let other = ours(&range)?;
        let (a, b) = (self.end_point(which), other.end_point(other_which));
        let order = if Arc::ptr_eq(&self.snap, &other.snap) || self.snap == other.snap {
            a.cmp(&b)
        } else {
            // The view was scrolled between them.
            self.snap.offset(a).cmp(&other.snap.offset(b))
        };
        Ok(order as i32)
    }

    fn ExpandToEnclosingUnit(&self, unit: TextUnit) -> Result<()> {
        let end = self.snap.text.len();
        let line = unit == TextUnit_Line || unit == TextUnit_Paragraph;
        if line && self.start() == end && self.snap.lines.last() == Some(&end) {
            // The last line is empty; the one before it would be wrong.
            self.end.store(end, Ordering::Relaxed);
            return Ok(());
        }
        let limits = self.snap.limits(unit, self.hex);
        let after = limits.partition_point(|&limit| limit <= self.start());
        let first = after.min(limits.len().saturating_sub(1)).saturating_sub(1);
        self.start.store(limits[first], Ordering::Relaxed);
        let end = limits.get(first + 1).copied().unwrap_or(limits[first]);
        self.end.store(end, Ordering::Relaxed);
        Ok(())
    }

    fn FindAttribute(
        &self,
        _id: UIA_TEXTATTRIBUTE_ID,
        _value: &VARIANT,
        _backward: BOOL,
    ) -> Result<ITextRangeProvider> {
        Err(windows::core::Error::empty())
    }

    fn FindText(
        &self,
        text: &BSTR,
        backward: BOOL,
        ignore_case: BOOL,
    ) -> Result<ITextRangeProvider> {
        let lower = |unit: u16| match u8::try_from(unit) {
            Ok(byte) if ignore_case.as_bool() => u16::from(byte.to_ascii_lowercase()),
            _ => unit,
        };
        let wanted: Vec<u16> = text.iter().map(|&unit| lower(unit)).collect();
        let start = self.start();
        let part = &self.snap.text[start..self.end()];
        let part: Vec<u16> = part.iter().map(|&unit| lower(unit)).collect();
        if wanted.is_empty() {
            return Err(E_INVALIDARG.into());
        }
        let mut found = part.windows(wanted.len());
        let at = if backward.as_bool() {
            found.rposition(|part| part == wanted)
        } else {
            found.position(|part| part == wanted)
        };
        let at = start + at.ok_or(windows::core::Error::empty())?;
        Ok(self.copy(at, at + wanted.len()))
    }

    #[allow(non_upper_case_globals)]
    fn GetAttributeValue(&self, id: UIA_TEXTATTRIBUTE_ID) -> Result<VARIANT> {
        if id == UIA_IsReadOnlyAttributeId {
            return Ok(VARIANT::from(true));
        }
        // SAFETY: returns an object that stands for this answer.
        unsafe { UiaGetReservedNotSupportedValue() }.map(VARIANT::from)
    }

    fn GetBoundingRectangles(&self) -> Result<*mut SAFEARRAY> {
        let place = Place::new(self.hwnd(), living(self.hwnd())?);
        let inside = self.start()..self.end();
        let units = self.snap.units.iter();
        let units: Vec<&Unit> = units.filter(|unit| inside.contains(&unit.at)).collect();
        let rows = units.chunk_by(|a, b| a.row == b.row);
        let sides: Vec<f64> = rows
            .flat_map(|row| place.area(row[0], row[row.len() - 1], self.snap.left))
            .collect();
        let sides: Vec<*const f64> = sides.iter().map(|side| &raw const *side).collect();
        Ok(array(VT_R8, &sides))
    }

    fn GetEnclosingElement(&self) -> Result<IRawElementProviderSimple> {
        Ok(Element::new(self.hwnd()).into())
    }

    fn GetText(&self, most: i32) -> Result<BSTR> {
        let text = &self.snap.text[self.start()..self.end()];
        let most = usize::try_from(most).unwrap_or(text.len());
        Ok(BSTR::from_wide(&text[..text.len().min(most)]))
    }

    fn Move(&self, unit: TextUnit, count: i32) -> Result<i32> {
        let limits = self.snap.limits(unit, self.hex);
        if self.start() == self.end() {
            let (at, made) = walk(&limits, self.start(), count);
            self.start.store(at, Ordering::Relaxed);
            self.end.store(at, Ordering::Relaxed);
            return Ok(made);
        }
        self.ExpandToEnclosingUnit(unit)?;
        // The end of the text starts no unit.
        let starts = &limits[..limits.len().saturating_sub(1).max(1)];
        let (at, made) = walk(starts, self.start(), count);
        self.start.store(at, Ordering::Relaxed);
        self.end.store(walk(&limits, at, 1).0, Ordering::Relaxed);
        Ok(made)
    }

    fn MoveEndpointByUnit(
        &self,
        which: TextPatternRangeEndpoint,
        unit: TextUnit,
        count: i32,
    ) -> Result<i32> {
        let limits = self.snap.limits(unit, self.hex);
        let (at, made) = walk(&limits, self.end_point(which), count);
        self.set(which, at);
        Ok(made)
    }

    fn MoveEndpointByRange(
        &self,
        which: TextPatternRangeEndpoint,
        range: Ref<ITextRangeProvider>,
        other_which: TextPatternRangeEndpoint,
    ) -> Result<()> {
        let other = ours(&range)?;
        let at = other.end_point(other_which);
        let at = match other.snap.offset(at) {
            Some(offset) if self.snap != other.snap => self.snap.index(offset),
            _ => at.min(self.snap.text.len()),
        };
        self.set(which, at);
        Ok(())
    }

    fn Select(&self) -> Result<()> {
        self.select(self.start(), self.end())
    }

    fn AddToSelection(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn ScrollIntoView(&self, _top: BOOL) -> Result<()> {
        // Everything that has a range was visible.
        Ok(())
    }

    fn GetChildren(&self) -> Result<*mut SAFEARRAY> {
        Ok(array::<u8>(VT_UNKNOWN, &[]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walking_stops_at_the_ends() {
        let limits = [0, 3, 7, 9];
        assert_eq!(walk(&limits, 0, 2), (7, 2));
        assert_eq!(walk(&limits, 4, 1), (7, 1));
        assert_eq!(walk(&limits, 4, -1), (3, -1));
        assert_eq!(walk(&limits, 7, 5), (9, 1));
        assert_eq!(walk(&limits, 3, -5), (0, -1));
    }
}
