//! The encodings of the text view: which there are, how to guess one, and
//! decoding and encoding one character at a time. No character ever takes the
//! place of another: what an encoding lacks is refused.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::codepages::{self as pages, Upper};

/// Bytes sampled to guess the encoding.
pub const SAMPLE: usize = 64 * 1024;

/// The first four have their numbers in clipboards of older versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
    Windows1252,
    Iso8859_6,
    Oem720,
    Windows1256,
    Iso8859_4,
    Iso8859_13,
    Oem775,
    Windows1257,
    Iso8859_14,
    Iso8859_5,
    Koi8R,
    Koi8U,
    MacCyrillic,
    Oem855,
    Oem866,
    Windows1251,
    Oem852,
    Windows1250,
    Big5,
    Gbk,
    Gb18030,
    Iso8859_2,
    Iso8859_7,
    Oem737,
    Oem869,
    Windows1253,
    Iso8859_8,
    Oem862,
    Windows1255,
    ShiftJis,
    EucJp,
    EucKr,
    Windows949,
    Oem861,
    Oem865,
    Windows874,
    Iso8859_3,
    Iso8859_9,
    Oem857,
    Windows1254,
    Iso8859_1,
    Iso8859_15,
    Oem437,
    Oem850,
    Oem858,
    Oem860,
    Oem863,
    Windows1258,
}

enum Codec {
    Unicode,
    /// The upper half; the lower one is ASCII.
    Single(&'static Upper),
    /// ASCII and characters of two bytes, some have even more.
    Double(&'static LazyLock<Double>),
}

struct Info {
    label: &'static str,
    /// The number that Windows has for it.
    page: u32,
    aliases: &'static [&'static str],
    codec: Codec,
}

const fn info(
    label: &'static str,
    page: u32,
    aliases: &'static [&'static str],
    codec: Codec,
) -> Info {
    Info {
        label,
        page,
        aliases,
        codec,
    }
}

/// In the order of [`Encoding`].
static INFO: [Info; Encoding::ALL.len()] = [
    info("UTF-8", 65001, &["utf8", "cp65001"], Codec::Unicode),
    info("UTF-16 LE", 1200, &["utf-16le", "ucs-2le"], Codec::Unicode),
    info("UTF-16 BE", 1201, &["utf-16be", "ucs-2be"], Codec::Unicode),
    info(
        "Windows-1252",
        1252,
        &["cp1252"],
        Codec::Single(&pages::WINDOWS_1252),
    ),
    info(
        "ISO 8859-6",
        28596,
        &["arabic"],
        Codec::Single(&pages::ISO_8859_6),
    ),
    info("OEM 720", 720, &["cp720"], Codec::Single(&pages::OEM_720)),
    info(
        "Windows-1256",
        1256,
        &["cp1256"],
        Codec::Single(&pages::WINDOWS_1256),
    ),
    info(
        "ISO 8859-4",
        28594,
        &["latin4"],
        Codec::Single(&pages::ISO_8859_4),
    ),
    info(
        "ISO 8859-13",
        28603,
        &["latin7"],
        Codec::Single(&pages::ISO_8859_13),
    ),
    info("OEM 775", 775, &["cp775"], Codec::Single(&pages::OEM_775)),
    info(
        "Windows-1257",
        1257,
        &["cp1257"],
        Codec::Single(&pages::WINDOWS_1257),
    ),
    info(
        "ISO 8859-14",
        28604,
        &["latin8"],
        Codec::Single(&pages::ISO_8859_14),
    ),
    info(
        "ISO 8859-5",
        28595,
        &["cyrillic"],
        Codec::Single(&pages::ISO_8859_5),
    ),
    info("KOI8-R", 20866, &[], Codec::Single(&pages::KOI8_R)),
    info("KOI8-U", 21866, &[], Codec::Single(&pages::KOI8_U)),
    info(
        "Macintosh Cyrillic",
        10007,
        &["x-mac-cyrillic", "mac cyrillic"],
        Codec::Single(&pages::MAC_CYRILLIC),
    ),
    info("OEM 855", 855, &["cp855"], Codec::Single(&pages::OEM_855)),
    info("OEM 866", 866, &["cp866"], Codec::Single(&pages::OEM_866)),
    info(
        "Windows-1251",
        1251,
        &["cp1251"],
        Codec::Single(&pages::WINDOWS_1251),
    ),
    info("OEM 852", 852, &["cp852"], Codec::Single(&pages::OEM_852)),
    info(
        "Windows-1250",
        1250,
        &["cp1250"],
        Codec::Single(&pages::WINDOWS_1250),
    ),
    info("Big5", 950, &["cp950"], Codec::Double(&BIG5)),
    info(
        "GB2312/GBK",
        936,
        &["gb2312", "gbk", "cp936"],
        Codec::Double(&GBK),
    ),
    info("GB18030", 54936, &[], Codec::Double(&GB18030)),
    info(
        "ISO 8859-2",
        28592,
        &["latin2"],
        Codec::Single(&pages::ISO_8859_2),
    ),
    info(
        "ISO 8859-7",
        28597,
        &["greek"],
        Codec::Single(&pages::ISO_8859_7),
    ),
    info("OEM 737", 737, &["cp737"], Codec::Single(&pages::OEM_737)),
    info("OEM 869", 869, &["cp869"], Codec::Single(&pages::OEM_869)),
    info(
        "Windows-1253",
        1253,
        &["cp1253"],
        Codec::Single(&pages::WINDOWS_1253),
    ),
    info(
        "ISO 8859-8",
        28598,
        &["hebrew"],
        Codec::Single(&pages::ISO_8859_8),
    ),
    info("OEM 862", 862, &["cp862"], Codec::Single(&pages::OEM_862)),
    info(
        "Windows-1255",
        1255,
        &["cp1255"],
        Codec::Single(&pages::WINDOWS_1255),
    ),
    info(
        "Shift_JIS",
        932,
        &["sjis", "cp932", "windows-31j"],
        Codec::Double(&SHIFT_JIS),
    ),
    info("EUC-JP", 51932, &[], Codec::Double(&EUC_JP)),
    info("EUC-KR", 51949, &[], Codec::Double(&EUC_KR)),
    info(
        "Windows-949",
        949,
        &["cp949", "uhc"],
        Codec::Double(&WINDOWS949),
    ),
    info("OEM 861", 861, &["cp861"], Codec::Single(&pages::OEM_861)),
    info("OEM 865", 865, &["cp865"], Codec::Single(&pages::OEM_865)),
    info(
        "TIS-620/Windows-874",
        874,
        &["tis-620", "windows-874", "cp874"],
        Codec::Single(&pages::WINDOWS_874),
    ),
    info(
        "ISO 8859-3",
        28593,
        &["latin3"],
        Codec::Single(&pages::ISO_8859_3),
    ),
    info(
        "ISO 8859-9",
        28599,
        &["latin5"],
        Codec::Single(&pages::ISO_8859_9),
    ),
    info("OEM 857", 857, &["cp857"], Codec::Single(&pages::OEM_857)),
    info(
        "Windows-1254",
        1254,
        &["cp1254"],
        Codec::Single(&pages::WINDOWS_1254),
    ),
    info(
        "ISO 8859-1",
        28591,
        &["latin1"],
        Codec::Single(&pages::ISO_8859_1),
    ),
    info(
        "ISO 8859-15",
        28605,
        &["latin9"],
        Codec::Single(&pages::ISO_8859_15),
    ),
    info("OEM 437", 437, &["cp437"], Codec::Single(&pages::OEM_437)),
    info("OEM 850", 850, &["cp850"], Codec::Single(&pages::OEM_850)),
    info("OEM 858", 858, &["cp858"], Codec::Single(&pages::OEM_858)),
    info("OEM 860", 860, &["cp860"], Codec::Single(&pages::OEM_860)),
    info("OEM 863", 863, &["cp863"], Codec::Single(&pages::OEM_863)),
    info(
        "Windows-1258",
        1258,
        &["cp1258"],
        Codec::Single(&pages::WINDOWS_1258),
    ),
];

/// The character sets by region, as Notepad++ has them.
pub static GROUPS: [(&str, &[Encoding]); 16] = [
    (
        "Arabic",
        &[Encoding::Iso8859_6, Encoding::Oem720, Encoding::Windows1256],
    ),
    (
        "Baltic",
        &[
            Encoding::Iso8859_4,
            Encoding::Iso8859_13,
            Encoding::Oem775,
            Encoding::Windows1257,
        ],
    ),
    ("Celtic", &[Encoding::Iso8859_14]),
    (
        "Cyrillic",
        &[
            Encoding::Iso8859_5,
            Encoding::Koi8R,
            Encoding::Koi8U,
            Encoding::MacCyrillic,
            Encoding::Oem855,
            Encoding::Oem866,
            Encoding::Windows1251,
        ],
    ),
    (
        "Central European",
        &[Encoding::Oem852, Encoding::Windows1250],
    ),
    (
        "Chinese",
        &[Encoding::Big5, Encoding::Gbk, Encoding::Gb18030],
    ),
    ("Eastern European", &[Encoding::Iso8859_2]),
    (
        "Greek",
        &[
            Encoding::Iso8859_7,
            Encoding::Oem737,
            Encoding::Oem869,
            Encoding::Windows1253,
        ],
    ),
    (
        "Hebrew",
        &[Encoding::Iso8859_8, Encoding::Oem862, Encoding::Windows1255],
    ),
    ("Japanese", &[Encoding::ShiftJis, Encoding::EucJp]),
    ("Korean", &[Encoding::EucKr, Encoding::Windows949]),
    ("North European", &[Encoding::Oem861, Encoding::Oem865]),
    ("Thai", &[Encoding::Windows874]),
    (
        "Turkish",
        &[
            Encoding::Iso8859_3,
            Encoding::Iso8859_9,
            Encoding::Oem857,
            Encoding::Windows1254,
        ],
    ),
    (
        "Western European",
        &[
            Encoding::Iso8859_1,
            Encoding::Iso8859_15,
            Encoding::Oem437,
            Encoding::Oem850,
            Encoding::Oem858,
            Encoding::Oem860,
            Encoding::Oem863,
            Encoding::Windows1252,
        ],
    ),
    ("Vietnamese", &[Encoding::Windows1258]),
];

/// Its number in [`Encoding::ALL`].
static ANSI: AtomicU8 = AtomicU8::new(Encoding::Windows1252 as u8);

/// Chooses what "ANSI" means on this computer.
pub fn set_ansi(encoding: Encoding) {
    ANSI.store(encoding as u8, Ordering::Relaxed);
}

pub fn ansi() -> Encoding {
    Encoding::ALL[usize::from(ANSI.load(Ordering::Relaxed))]
}

impl Encoding {
    pub const ALL: [Encoding; 51] = [
        Encoding::Utf8,
        Encoding::Utf16Le,
        Encoding::Utf16Be,
        Encoding::Windows1252,
        Encoding::Iso8859_6,
        Encoding::Oem720,
        Encoding::Windows1256,
        Encoding::Iso8859_4,
        Encoding::Iso8859_13,
        Encoding::Oem775,
        Encoding::Windows1257,
        Encoding::Iso8859_14,
        Encoding::Iso8859_5,
        Encoding::Koi8R,
        Encoding::Koi8U,
        Encoding::MacCyrillic,
        Encoding::Oem855,
        Encoding::Oem866,
        Encoding::Windows1251,
        Encoding::Oem852,
        Encoding::Windows1250,
        Encoding::Big5,
        Encoding::Gbk,
        Encoding::Gb18030,
        Encoding::Iso8859_2,
        Encoding::Iso8859_7,
        Encoding::Oem737,
        Encoding::Oem869,
        Encoding::Windows1253,
        Encoding::Iso8859_8,
        Encoding::Oem862,
        Encoding::Windows1255,
        Encoding::ShiftJis,
        Encoding::EucJp,
        Encoding::EucKr,
        Encoding::Windows949,
        Encoding::Oem861,
        Encoding::Oem865,
        Encoding::Windows874,
        Encoding::Iso8859_3,
        Encoding::Iso8859_9,
        Encoding::Oem857,
        Encoding::Windows1254,
        Encoding::Iso8859_1,
        Encoding::Iso8859_15,
        Encoding::Oem437,
        Encoding::Oem850,
        Encoding::Oem858,
        Encoding::Oem860,
        Encoding::Oem863,
        Encoding::Windows1258,
    ];

    fn info(self) -> &'static Info {
        &INFO[self as usize]
    }

    pub fn label(self) -> &'static str {
        self.info().label
    }

    /// The label, which also says whether there is a byte-order mark.
    pub fn name(self, marked: bool) -> String {
        match (self, marked) {
            (_, false) => self.label().into(),
            (Encoding::Utf8, _) => "UTF-8-BOM".into(),
            _ => format!("{} BOM", self.label()),
        }
    }

    /// By its label or another name, however that is written.
    pub fn find(name: &str) -> Option<Self> {
        let plain = |name: &str| -> String {
            let letters = name.chars().filter(|c| c.is_ascii_alphanumeric());
            letters.map(|c| c.to_ascii_lowercase()).collect()
        };
        let wanted = plain(name);
        Self::ALL.into_iter().find(|encoding| {
            let info = encoding.info();
            plain(info.label) == wanted || info.aliases.iter().any(|a| plain(a) == wanted)
        })
    }

    pub fn of_page(page: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.info().page == page)
    }

    pub fn page(self) -> u32 {
        self.info().page
    }

    pub fn is_unicode(self) -> bool {
        matches!(self.info().codec, Codec::Unicode)
    }

    /// Whether the place of a character can only be told from those before.
    pub fn is_double(self) -> bool {
        matches!(self.info().codec, Codec::Double(_))
    }

    /// Bytes of a code unit.
    pub fn unit(self) -> usize {
        match self {
            Encoding::Utf16Le | Encoding::Utf16Be => 2,
            _ => 1,
        }
    }

    pub fn bom(self) -> &'static [u8] {
        match self {
            Encoding::Utf8 => &[0xEF, 0xBB, 0xBF],
            Encoding::Utf16Le => &[0xFF, 0xFE],
            Encoding::Utf16Be => &[0xFE, 0xFF],
            _ => &[],
        }
    }

    /// The code unit at `at`, or `None` past the end.
    pub fn unit_at(self, bytes: &[u8], at: usize) -> Option<u16> {
        match self {
            Encoding::Utf16Le => Some(u16::from_le_bytes([*bytes.get(at)?, *bytes.get(at + 1)?])),
            Encoding::Utf16Be => Some(u16::from_be_bytes([*bytes.get(at)?, *bytes.get(at + 1)?])),
            _ => bytes.get(at).copied().map(u16::from),
        }
    }
}

/// The characters of two bytes, by both bytes.
struct Double {
    codec: &'static encoding_rs::Encoding,
    one: Box<[u32]>,
    two: Box<[u32]>,
    back: HashMap<char, [u8; 2]>,
    /// The first byte of characters with three bytes, and whether there are
    /// some with four, whose second byte is a digit.
    three: Option<u8>,
    four: bool,
}

const NONE: u32 = u32::MAX;

impl Double {
    fn new(
        codec: &'static encoding_rs::Encoding,
        lead: u8,
        low: u8,
        three: Option<u8>,
        four: bool,
    ) -> Self {
        let mut table = Self {
            codec,
            one: vec![NONE; 0x100].into(),
            two: vec![NONE; 0x1_0000].into(),
            back: HashMap::new(),
            three,
            four,
        };
        for first in 0..=0xFF {
            if let Some(c) = table.ask(&[first]) {
                table.one[usize::from(first)] = c.into();
                continue;
            }
            for second in low..=0xFF {
                if first >= lead
                    && let Some(c) = table.ask(&[first, second])
                {
                    table.two[usize::from(first) << 8 | usize::from(second)] = c.into();
                }
            }
        }
        // Some characters are there twice. The codec knows which place is
        // usual, but also takes characters for others that look like them.
        let all = table.two.iter().filter_map(|&code| char::from_u32(code));
        table.back = all
            .filter_map(|c| {
                let bytes: [u8; 2] = table.bytes(c)?.try_into().ok()?;
                (table.two[usize::from(bytes[0]) << 8 | usize::from(bytes[1])] == c.into())
                    .then_some((c, bytes))
            })
            .collect();
        // Others it only reads, such as those for private use.
        for first in 0..=0xFF_u8 {
            for second in 0..=0xFF {
                let code = table.two[usize::from(first) << 8 | usize::from(second)];
                if let Some(c) = char::from_u32(code)
                    && !table.back.contains_key(&c)
                    && !table
                        .bytes(c)
                        .is_some_and(|b| table.decode(&b, true) == Some((c, b.len())))
                {
                    table.back.insert(c, [first, second]);
                }
            }
        }
        table
    }

    /// The one character that these bytes are.
    fn ask(&self, bytes: &[u8]) -> Option<char> {
        let text = self
            .codec
            .decode_without_bom_handling_and_without_replacement(bytes)?;
        let mut chars = text.chars();
        let c = chars.next()?;
        chars.next().is_none().then_some(c)
    }

    fn bytes(&self, c: char) -> Option<Vec<u8>> {
        let mut text = [0; 4];
        let (bytes, _, failed) = self.codec.encode(c.encode_utf8(&mut text));
        (!failed).then(|| bytes.into_owned())
    }

    /// `None` when more bytes are needed.
    fn decode(&self, bytes: &[u8], at_eof: bool) -> Option<(char, usize)> {
        let wrong = Some(('\u{FFFD}', 1));
        let first = usize::from(bytes[0]);
        if let Some(c) = char::from_u32(self.one[first]) {
            return Some((c, 1));
        }
        let Some(&second) = bytes.get(1) else {
            return if at_eof { wrong } else { None };
        };
        if let Some(c) = char::from_u32(self.two[first << 8 | usize::from(second)]) {
            return Some((c, 2));
        }
        let count = match bytes[0] {
            first if self.three == Some(first) => 3,
            0x81..=0xFE if self.four && second.is_ascii_digit() => 4,
            _ => return wrong,
        };
        match bytes.get(..count) {
            Some(bytes) => match self.ask(bytes) {
                Some(c) => Some((c, count)),
                None => wrong,
            },
            None if at_eof => wrong,
            None => None,
        }
    }

    fn encode(&self, c: char, out: &mut Vec<u8>) -> bool {
        if let Some(bytes) = self.back.get(&c) {
            out.extend_from_slice(bytes);
            return true;
        }
        let Some(bytes) = self.bytes(c) else {
            return false;
        };
        let right = self.decode(&bytes, true) == Some((c, bytes.len()));
        if right {
            out.extend_from_slice(&bytes);
        }
        right
    }
}

static BIG5: LazyLock<Double> =
    LazyLock::new(|| Double::new(encoding_rs::BIG5, 0x81, 0x40, None, false));
static GBK: LazyLock<Double> =
    LazyLock::new(|| Double::new(encoding_rs::GBK, 0x81, 0x40, None, false));
static GB18030: LazyLock<Double> =
    LazyLock::new(|| Double::new(encoding_rs::GB18030, 0x81, 0x40, None, true));
static SHIFT_JIS: LazyLock<Double> =
    LazyLock::new(|| Double::new(encoding_rs::SHIFT_JIS, 0x81, 0x40, None, false));
static EUC_JP: LazyLock<Double> =
    LazyLock::new(|| Double::new(encoding_rs::EUC_JP, 0x81, 0xA1, Some(0x8F), false));
/// What the codec calls EUC-KR is the larger set of Windows.
static EUC_KR: LazyLock<Double> =
    LazyLock::new(|| Double::new(encoding_rs::EUC_KR, 0xA1, 0xA1, None, false));
static WINDOWS949: LazyLock<Double> =
    LazyLock::new(|| Double::new(encoding_rs::EUC_KR, 0x81, 0x40, None, false));

/// Up to here from the start of `bytes` it is not known where characters
/// begin; at the place returned one does. Only for encodings that are double.
pub fn boundary(encoding: Encoding, bytes: &[u8]) -> Option<usize> {
    let four = encoding == Encoding::Gb18030;
    (1..=bytes.len()).rev().find(|&at| {
        // These are never the first byte of a pair, so a character ends here.
        // But a digit can be the second byte of four.
        bytes[at - 1] < 0x80
            && !(four
                && bytes[at - 1].is_ascii_digit()
                && at.checked_sub(2).is_none_or(|i| bytes[i] >= 0x80))
    })
}

/// What a file seems to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Guess {
    pub encoding: Encoding,
    /// It looks like binary data, which is better shown as hex.
    pub binary: bool,
    /// Another encoding is possible, too.
    pub unsure: bool,
}

/// Guesses the encoding of `sample`, the start of a file.
pub fn detect(sample: &[u8]) -> Guess {
    let guess = |encoding, binary, unsure| Guess {
        encoding,
        binary,
        unsure,
    };
    for encoding in [Encoding::Utf8, Encoding::Utf16Le, Encoding::Utf16Be] {
        if sample.starts_with(encoding.bom()) {
            return guess(encoding, false, false);
        }
    }
    let pairs = sample.len() / 2;
    if pairs >= 2 {
        let even = sample.iter().step_by(2).filter(|&&b| b == 0).count();
        let odd = sample
            .iter()
            .skip(1)
            .step_by(2)
            .filter(|&&b| b == 0)
            .count();
        // Mostly ASCII text in UTF-16 has a zero in every other byte.
        if odd * 10 >= pairs * 3 && even * 20 <= pairs {
            return guess(Encoding::Utf16Le, false, true);
        }
        if even * 10 >= pairs * 3 && odd * 20 <= pairs {
            return guess(Encoding::Utf16Be, false, true);
        }
    }
    let controls = sample
        .iter()
        .filter(|&&b| b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r' | 0x0C | 0x1B))
        .count();
    let binary = sample.contains(&0) || controls * 20 > sample.len();
    let utf8 = match std::str::from_utf8(sample) {
        Ok(_) => true,
        // A character cut off by the end of the sample is fine.
        Err(error) => error.error_len().is_none(),
    };
    if utf8 && !binary {
        guess(Encoding::Utf8, false, false)
    } else {
        guess(ansi(), binary, !binary)
    }
}

/// All of these bytes as text. What is not valid becomes U+FFFD.
pub fn text(encoding: Encoding, bytes: &[u8]) -> String {
    let (mut at, mut out) = (0, String::with_capacity(bytes.len()));
    while let Some((c, n)) = decode(encoding, bytes, at, true) {
        out.push(c);
        at += n;
    }
    out
}

/// Adds the bytes of a character. `false` when the encoding lacks it.
pub fn put(encoding: Encoding, c: char, out: &mut Vec<u8>) -> bool {
    let mut units = [0; 2];
    match (&encoding.info().codec, encoding) {
        (_, Encoding::Utf8) => out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
        (_, Encoding::Utf16Le) => {
            let units = c.encode_utf16(&mut units).iter();
            out.extend(units.flat_map(|unit| unit.to_le_bytes()));
        }
        (Codec::Unicode, _) => {
            let units = c.encode_utf16(&mut units).iter();
            out.extend(units.flat_map(|unit| unit.to_be_bytes()));
        }
        _ if c.is_ascii() => out.push(c as u8),
        (Codec::Single(upper), _) => {
            let code = u32::from(c);
            let known = |&other: &u16| u32::from(other) == code && c != '\u{FFFD}';
            match upper.iter().position(known) {
                Some(at) => out.push(0x80 + at as u8),
                None => return false,
            }
        }
        (Codec::Double(table), _) => return table.encode(c, out),
    }
    true
}

/// The bytes of a text, or the first character that the encoding lacks.
pub fn encode(encoding: Encoding, text: &str) -> Result<Vec<u8>, char> {
    let mut out = Vec::with_capacity(text.len());
    match text.chars().find(|&c| !put(encoding, c, &mut out)) {
        Some(c) => Err(c),
        None => Ok(out),
    }
}

/// The line break that a text uses first; that of Windows if it has none.
pub fn line_break(encoding: Encoding, sample: &[u8]) -> &'static str {
    let unit = encoding.unit();
    for at in (0..sample.len()).step_by(unit) {
        match encoding.unit_at(sample, at) {
            Some(0x0A) => return "\n",
            Some(0x0D) if encoding.unit_at(sample, at + unit) == Some(0x0A) => return "\r\n",
            Some(0x0D) => return "\r",
            _ => {}
        }
    }
    "\r\n"
}

/// Decodes one character at `pos`. Returns `None` when the bytes end inside
/// a character and more may follow; at the end of the file a cut-off
/// character becomes U+FFFD.
pub fn decode(encoding: Encoding, bytes: &[u8], pos: usize, at_eof: bool) -> Option<(char, usize)> {
    let rest = &bytes[pos..];
    let first = *rest.first()?;
    let short = |need: usize| {
        if rest.len() < need {
            if at_eof {
                Some(Some(('\u{FFFD}', rest.len())))
            } else {
                Some(None)
            }
        } else {
            None
        }
    };
    match encoding {
        Encoding::Utf8 => {
            let (need, min, init) = match first {
                0x00..=0x7F => return Some((char::from(first), 1)),
                0xC2..=0xDF => (2, 0x80, u32::from(first & 0x1F)),
                0xE0..=0xEF => (3, 0x800, u32::from(first & 0x0F)),
                0xF0..=0xF4 => (4, 0x10000, u32::from(first & 0x07)),
                _ => return Some(('\u{FFFD}', 1)),
            };
            let mut value = init;
            for i in 1..need {
                match rest.get(i) {
                    Some(&b) if b & 0xC0 == 0x80 => value = (value << 6) | u32::from(b & 0x3F),
                    Some(_) => return Some(('\u{FFFD}', 1)),
                    None if at_eof => return Some(('\u{FFFD}', 1)),
                    None => return None,
                }
            }
            match char::from_u32(value) {
                Some(c) if value >= min => Some((c, need)),
                _ => Some(('\u{FFFD}', 1)),
            }
        }
        Encoding::Utf16Le | Encoding::Utf16Be => {
            if let Some(cut) = short(2) {
                return cut;
            }
            let unit = |i: usize| {
                let pair = [rest[i], rest[i + 1]];
                if encoding == Encoding::Utf16Le {
                    u16::from_le_bytes(pair)
                } else {
                    u16::from_be_bytes(pair)
                }
            };
            let high = unit(0);
            match high {
                0xD800..=0xDBFF => {
                    if let Some(cut) = short(4) {
                        return cut.map(|_| ('\u{FFFD}', 2));
                    }
                    let low = unit(2);
                    if (0xDC00..=0xDFFF).contains(&low) {
                        let value = 0x10000
                            + ((u32::from(high) - 0xD800) << 10)
                            + (u32::from(low) - 0xDC00);
                        Some((char::from_u32(value).unwrap_or('\u{FFFD}'), 4))
                    } else {
                        Some(('\u{FFFD}', 2))
                    }
                }
                0xDC00..=0xDFFF => Some(('\u{FFFD}', 2)),
                _ => Some((char::from_u32(u32::from(high)).unwrap_or('\u{FFFD}'), 2)),
            }
        }
        _ if first < 0x80 => Some((char::from(first), 1)),
        _ => match &encoding.info().codec {
            Codec::Double(table) => table.decode(rest, at_eof),
            Codec::Single(upper) => {
                let code = u32::from(upper[usize::from(first - 0x80)]);
                Some((char::from_u32(code).unwrap_or('\u{FFFD}'), 1))
            }
            Codec::Unicode => unreachable!(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(encoding: Encoding, bytes: &[u8]) -> String {
        let (mut out, mut pos) = (String::new(), 0);
        while let Some((c, n)) = decode(encoding, bytes, pos, true) {
            out.push(c);
            pos += n;
        }
        assert_eq!(pos, bytes.len());
        out
    }

    #[test]
    fn valid_utf8_decodes_as_std_does() {
        let text = "aé€😀\u{7FF}\u{800}\u{FFFF}\u{10000}";
        assert_eq!(all(Encoding::Utf8, text.as_bytes()), text);
    }

    #[test]
    fn invalid_bytes_are_visible_and_none_is_lost() {
        assert_eq!(
            all(Encoding::Utf8, b"a\xFFb\xE2\x82"),
            "a\u{FFFD}b\u{FFFD}\u{FFFD}"
        );
        assert_eq!(
            all(Encoding::Utf16Le, b"a\0\0\xD8b\0\x01"),
            "a\u{FFFD}b\u{FFFD}"
        );
    }

    #[test]
    fn a_cut_character_waits_for_more() {
        assert_eq!(decode(Encoding::Utf8, b"\xE2\x82", 0, false), None);
        assert_eq!(decode(Encoding::Utf16Le, b"\x3D\xD8", 0, false), None);
    }

    #[test]
    fn encodings_are_guessed() {
        let guess = |sample: &[u8]| {
            let guess = detect(sample);
            (guess.encoding, guess.binary, guess.unsure)
        };
        assert_eq!(guess("Grüße".as_bytes()), (Encoding::Utf8, false, false));
        assert_eq!(guess(b"Gr\xFC\xDFe"), (Encoding::Windows1252, false, true));
        assert_eq!(guess(b"\xFF\xFEa\0"), (Encoding::Utf16Le, false, false));
        assert_eq!(guess(b"\0a\0b\0c"), (Encoding::Utf16Be, false, true));
        assert!(detect(&[0, 1, 2, 3, 0, 0, 0, 0, 9]).binary);
        assert!(!detect(b"").binary);
    }

    #[test]
    fn what_is_encoded_decodes_to_the_same() {
        let text = "aé€\u{81}\n";
        for encoding in &Encoding::ALL[..4] {
            let encoding = *encoding;
            let bytes = encode(encoding, text).unwrap();
            let (mut at, mut back) = (0, String::new());
            while let Some((c, n)) = decode(encoding, &bytes, at, true) {
                back.push(c);
                at += n;
            }
            assert_eq!(back, text);
        }
        assert_eq!(encode(Encoding::Windows1252, "aあ"), Err('あ'));
        assert_eq!(encode(Encoding::Utf16Le, "😀").unwrap().len(), 4);
        assert_eq!(line_break(Encoding::Utf16Le, b"a\0\r\0\n\0"), "\r\n");
        assert_eq!(line_break(Encoding::Utf8, b"a\nb\r\n"), "\n");
        assert_eq!(line_break(Encoding::Utf8, b"a\rb"), "\r");
    }

    #[test]
    fn the_registry_is_in_order() {
        for (i, encoding) in Encoding::ALL.into_iter().enumerate() {
            assert_eq!(encoding as usize, i);
            assert_eq!(Encoding::find(encoding.label()), Some(encoding));
            assert_eq!(Encoding::of_page(encoding.page()), Some(encoding));
        }
        assert_eq!(Encoding::find("windows_31J"), Some(Encoding::ShiftJis));
        assert_eq!(Encoding::find("ebcdic"), None);
        let sets = GROUPS.iter().flat_map(|(_, all)| *all);
        assert_eq!(sets.count() + 3, Encoding::ALL.len());
    }

    /// The bytes of a character are those that were decoded, unless it is there
    /// twice. Then they still give the same character.
    #[test]
    fn characters_come_back_in_every_encoding() {
        for encoding in Encoding::ALL.into_iter().filter(|e| !e.is_unicode()) {
            let (mut known, mut other) = (0, 0);
            let singles = (0..=0xFFu8).map(|b| vec![b]);
            let pairs = (0x81..=0xFEu8).flat_map(|a| (0x30..=0xFFu8).map(move |b| vec![a, b]));
            let wide = encoding.is_double();
            for bytes in singles.chain(pairs.filter(|_| wide)) {
                let Some((c, n)) = decode(encoding, &bytes, 0, true) else {
                    panic!("nothing for {bytes:X?}");
                };
                if c == '\u{FFFD}' || n != bytes.len() {
                    continue;
                }
                known += 1;
                match encode(encoding, &c.to_string()) {
                    Ok(back) => {
                        assert_eq!(decode(encoding, &back, 0, true), Some((c, back.len())));
                        other += usize::from(back != bytes);
                    }
                    Err(_) => panic!("{encoding:?} {bytes:X?} {c:?}"),
                }
            }
            assert!(
                known >= if wide { 7500 } else { 128 + 38 },
                "{encoding:?} {known}"
            );
            assert!(other <= 400, "{encoding:?} {other}");
        }
    }

    #[test]
    fn known_words_have_their_bytes() {
        let words: [(Encoding, &str, &[u8]); 12] = [
            (Encoding::Windows1251, "Привет", b"\xCF\xF0\xE8\xE2\xE5\xF2"),
            (Encoding::Koi8R, "Привет", b"\xF0\xD2\xC9\xD7\xC5\xD4"),
            (Encoding::Oem866, "Привет", b"\x8F\xE0\xA8\xA2\xA5\xE2"),
            (Encoding::Iso8859_14, "Ŵŵ", b"\xD0\xF0"),
            (Encoding::Iso8859_15, "€", b"\xA4"),
            (Encoding::ShiftJis, "日本ｱ", b"\x93\xFA\x96\x7B\xB1"),
            (Encoding::EucJp, "日本ｱ", b"\xC6\xFC\xCB\xDC\x8E\xB1"),
            (
                Encoding::Gb18030,
                "中€😀",
                b"\xD6\xD0\xA2\xE3\x94\x39\xFC\x36",
            ),
            (Encoding::Gbk, "中文", b"\xD6\xD0\xCE\xC4"),
            (Encoding::Big5, "中文", b"\xA4\xA4\xA4\xE5"),
            (Encoding::EucKr, "한글", b"\xC7\xD1\xB1\xDB"),
            (Encoding::Windows949, "똠", b"\x8C\x63"),
        ];
        for (encoding, word, bytes) in words {
            assert_eq!(encode(encoding, word).as_deref(), Ok(bytes), "{encoding:?}");
            assert_eq!(all(encoding, bytes), word);
        }
        // Lookalikes are not put in the place of others.
        assert_eq!(encode(Encoding::ShiftJis, "¥"), Err('¥'));
        assert_eq!(encode(Encoding::EucKr, "똠"), Err('똠'));
        assert_eq!(encode(Encoding::Iso8859_1, "€"), Err('€'));
        assert_eq!(encode(Encoding::Windows1252, "\u{FFFD}"), Err('\u{FFFD}'));
        // The rest after a wrong byte is not lost.
        assert_eq!(
            all(Encoding::ShiftJis, b"\x93 \xFF\x93"),
            "\u{FFFD} \u{FFFD}\u{FFFD}"
        );
        assert_eq!(decode(Encoding::Gb18030, b"\x94\x39", 0, false), None);
    }
}
