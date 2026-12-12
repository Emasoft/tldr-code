//! Terminal-text parser: splits ANSI / ECMA-48 / xterm text into visible text and control sequences.
//!
//! Pure function: no I/O, never panics. The input is raw bytes. ESC sequences and C1 characters
//! encoded in UTF-8 (U+0080..=U+009F) are controls in both `parse` and `parse_c1`. A raw
//! 0x80..=0x9F byte outside valid UTF-8 is plain text in `parse` (shown as U+FFFD) and an 8-bit
//! C1 control only in `parse_c1`.
//! Visible text is what a terminal would show: a lone CR moves the write position to the start of
//! the line so that following characters overwrite, and a backspace moves it back one character.
//! CSI K (erase in line), CSI C (cursor forward) and CSI G (cursor to column) also change the
//! visible text of the current line; other cursor movement is recorded but ignored.
//! Every control is recorded in `controls` with its byte offset and byte length in the input.

const ESC: char = '\u{1b}';
const C1_DCS: char = '\u{90}';
const C1_SOS: char = '\u{98}';
const C1_ST: char = '\u{9c}';
const C1_CSI: char = '\u{9b}';
const C1_OSC: char = '\u{9d}';
const C1_PM: char = '\u{9e}';
const C1_APC: char = '\u{9f}';

/// A string sequence may span lines only when its terminator starts within this many bytes
/// after the introducer.
const STRING_SPAN_BYTES: usize = 4096;

/// A CSI C or G parameter is capped at this many columns.
const CSI_CURSOR_MAX: usize = 4096;

/// Result of [`parse`] or [`parse_c1`]. A raw 0x80..=0x9F byte is a control only in `parse_c1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnsiText {
    /// Visible text. Each visible line ends with `'\n'` where the input had a line end.
    pub visible: String,
    /// `line_map[i]` is the 1-based original line of visible line `i`.
    pub line_map: Vec<u32>,
    /// `offset_map[k]` is the original byte offset of the `k`-th char of `visible`.
    pub offset_map: Vec<usize>,
    /// Every control, in input order.
    pub controls: Vec<Control>,
}

/// One control sequence or non-printing control character.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Control {
    /// 1-based original line where the control starts.
    pub line: u32,
    /// Byte offset of the control in the input.
    pub offset: usize,
    /// Byte length of the control, introducer and terminator included.
    pub len: usize,
    /// Kind of the control.
    pub kind: ControlKind,
    /// Searchable form: `CSI 31m`, `OSC 8;;https://...`, `DCS <payload>`, `C0 0x07`.
    pub decoded: String,
}

/// Kind of control sequence. Each C1 introducer below is a control when UTF-8 encoded
/// (U+0080..=U+009F), and as a raw byte only in `parse_c1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlKind {
    /// Non-printing C0 control character (0x00..=0x1F, 0x7F), such as BEL, BS, CR or NUL.
    C0,
    /// ESC sequence that is neither CSI nor a string control, such as `ESC ( B`.
    Esc,
    /// Control Sequence Introducer: `ESC [`, or U+009B (raw byte 0x9B in `parse_c1` only).
    Csi,
    /// Operating System Command: `ESC ]`, or U+009D (raw byte 0x9D in `parse_c1` only).
    Osc,
    /// Device Control String: `ESC P`, or U+0090 (raw byte 0x90 in `parse_c1` only).
    Dcs,
    /// Start of String: `ESC X`, or U+0098 (raw byte 0x98 in `parse_c1` only).
    Sos,
    /// Privacy Message: `ESC ^`, or U+009E (raw byte 0x9E in `parse_c1` only).
    Pm,
    /// Application Program Command: `ESC _`, or U+009F (raw byte 0x9F in `parse_c1` only).
    Apc,
}

/// True when the input contains an ESC or a UTF-8 encoded C1 control (U+0080..=U+009F). Raw
/// 0x80..=0x9F bytes are data here, as in [`parse`]. Stops at the first hit.
pub fn has_ansi(input: &[u8]) -> bool {
    decode(input, false).any(|(_, c)| c == ESC || is_c1(c))
}

/// Splits `input` into visible text and control sequences. Raw 0x80..=0x9F bytes are text here
/// (shown as U+FFFD, like any other byte outside valid UTF-8); use [`parse_c1`] to read them as
/// 8-bit controls.
pub fn parse(input: &[u8]) -> AnsiText {
    parse_with(input, false)
}

/// Like [`parse`], but a raw 0x80..=0x9F byte outside valid UTF-8 is an 8-bit C1 control, the
/// ECMA-48 8-bit form of ESC plus (byte - 0x40). Use it only for input known to carry 8-bit
/// controls: in UTF-8 or Latin-1 style text such bytes are usually ordinary data.
pub fn parse_c1(input: &[u8]) -> AnsiText {
    parse_with(input, true)
}

/// Shared body of [`parse`] and [`parse_c1`]. `raw_c1` selects how raw 0x80..=0x9F bytes decode.
fn parse_with(input: &[u8], raw_c1: bool) -> AnsiText {
    let mut parser = Parser {
        units: decode(input, raw_c1).collect(),
        len: input.len(),
        pos: 0,
        line: 1,
        buf: Vec::new(),
        cursor: 0,
        pad_left: input.len() + CSI_CURSOR_MAX,
        erase_left: input.len().saturating_mul(2) + 1024,
        out: AnsiText {
            visible: String::new(),
            line_map: Vec::new(),
            offset_map: Vec::new(),
            controls: Vec::new(),
        },
    };
    parser.run();
    parser.out
}

/// Lazy decoder over raw bytes, yielding (byte offset, char) units. A valid UTF-8 sequence gives
/// one char. A byte outside any valid sequence gives U+FFFD, except that with `raw_c1` set,
/// 0x80..=0x9F gives the C1 control with the same code point.
struct Decoder<'a> {
    bytes: &'a [u8],
    i: usize,
    raw_c1: bool,
}

fn decode(bytes: &[u8], raw_c1: bool) -> Decoder<'_> {
    Decoder {
        bytes,
        i: 0,
        raw_c1,
    }
}

impl Iterator for Decoder<'_> {
    type Item = (usize, char);

    fn next(&mut self) -> Option<(usize, char)> {
        let i = self.i;
        let b = *self.bytes.get(i)?;
        if b < 0x80 {
            self.i += 1;
            return Some((i, char::from(b)));
        }
        let width = match b {
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            _ => 0,
        };
        let multi = if width > 0 && i + width <= self.bytes.len() {
            std::str::from_utf8(&self.bytes[i..i + width]) // ubs:ignore - i + width <= len is checked in the if above
                .ok()
                .and_then(|s| s.chars().next())
        } else {
            None
        };
        if let Some(c) = multi {
            self.i += width;
            return Some((i, c));
        }
        self.i += 1;
        let c = if self.raw_c1 && (0x80..=0x9f).contains(&b) {
            char::from(b)
        } else {
            '\u{FFFD}'
        };
        Some((i, c))
    }
}

fn is_c1(c: char) -> bool {
    ('\u{80}'..='\u{9f}').contains(&c)
}

struct Parser {
    /// (byte offset, char) of every input unit.
    units: Vec<(usize, char)>,
    /// Input length in bytes.
    len: usize,
    /// Index into `units` of the next unconsumed unit.
    pos: usize,
    /// 1-based original line of the current visible line.
    line: u32,
    /// Current visible line as (char, byte offset). CR and backspace move `cursor`, and writes
    /// overwrite in place. CSI C and G move `cursor`; CSI K truncates or blanks `buf`.
    buf: Vec<(char, usize)>,
    cursor: usize,
    /// Spaces that `put` may still add to pad lines up to a CSI cursor position. Starts at the
    /// input length plus one full cursor move, so padding stays linear in the input.
    pad_left: usize,
    /// Slots that CSI 1K and 2K may still blank on the whole input; keeps erasing linear.
    erase_left: usize,
    out: AnsiText,
}

impl Parser {
    fn run(&mut self) {
        while self.pos < self.units.len() {
            let p = self.pos;
            let c = self.units[p].1; // ubs:ignore - p < len is the while condition
            let off = self.byte_at(p);
            match c {
                '\n' => {
                    self.end_line(Some(off));
                    self.pos += 1;
                }
                // CRLF: the '\n' is the line end; the '\r' is neither visible nor a control.
                '\r' if self.at(p + 1) == Some('\n') => {
                    self.pos += 1;
                }
                '\r' => {
                    self.cursor = 0;
                    self.record(ControlKind::C0, p, p + 1, c0_decoded(c));
                }
                '\t' => {
                    self.put(c, off);
                    self.pos += 1;
                }
                ESC => self.escape(),
                C1_CSI => self.csi(p, p + 1),
                C1_DCS => self.string(ControlKind::Dcs, p, p + 1),
                C1_SOS => self.string(ControlKind::Sos, p, p + 1),
                C1_OSC => self.string(ControlKind::Osc, p, p + 1),
                C1_PM => self.string(ControlKind::Pm, p, p + 1),
                C1_APC => self.string(ControlKind::Apc, p, p + 1),
                c if (c as u32) < 0x20 || c == '\u{7f}' => {
                    if c == '\u{8}' {
                        self.cursor = self.cursor.saturating_sub(1);
                    }
                    self.record(ControlKind::C0, p, p + 1, c0_decoded(c));
                }
                // A stray C1 control is the 8-bit form of ESC plus (char - 0x40) (ECMA-48 5.5).
                c if is_c1(c) => {
                    let final_char = char::from((c as u32 - 0x40) as u8);
                    let decoded = format!("ESC {final_char}"); // ubs:ignore - stored per control
                    self.record(ControlKind::Esc, p, p + 1, decoded);
                }
                c => {
                    self.put(c, off);
                    self.pos += 1;
                }
            }
        }
        // A last line without a line end is kept only when it holds visible text.
        if !self.buf.is_empty() {
            self.end_line(None);
        }
    }

    /// Ends the current visible line. `newline_at` is the byte offset of the newline that ends
    /// it, or None for a last line that has no newline.
    fn end_line(&mut self, newline_at: Option<usize>) {
        for (c, off) in self.buf.drain(..) {
            self.out.visible.push(c);
            self.out.offset_map.push(off);
        }
        self.cursor = 0;
        self.out.line_map.push(self.line);
        if let Some(off) = newline_at {
            self.out.visible.push('\n');
            self.out.offset_map.push(off);
            self.line += 1;
        }
    }

    /// Writes one visible char at the cursor, overwriting the char that is there.
    fn put(&mut self, c: char, off: usize) {
        if self.cursor > self.buf.len() {
            let pad = (self.cursor - self.buf.len()).min(self.pad_left);
            self.pad_left -= pad;
            self.buf.resize(self.buf.len() + pad, (' ', off));
            if self.cursor > self.buf.len() {
                // Budget spent: the char goes at the line end, not at the far cursor.
                self.cursor = self.buf.len();
            }
        }
        if self.cursor < self.buf.len() {
            self.buf[self.cursor] = (c, off); // ubs:ignore - cursor < len is checked in the if above
        } else {
            self.buf.push((c, off));
        }
        self.cursor += 1;
    }

    fn at(&self, idx: usize) -> Option<char> {
        self.units.get(idx).map(|&(_, c)| c)
    }

    fn text(&self, from: usize, to: usize) -> String {
        self.units[from..to].iter().map(|&(_, c)| c).collect() // ubs:ignore - from and to are parser positions inside units
    }

    fn byte_at(&self, idx: usize) -> usize {
        self.units.get(idx).map_or(self.len, |&(b, _)| b)
    }

    /// Records the control spanning units `start..end` and moves the parser past it.
    fn record(&mut self, kind: ControlKind, start: usize, end: usize, decoded: String) {
        let offset = self.byte_at(start);
        let len = self.byte_at(end) - offset;
        self.out.controls.push(Control {
            line: self.line,
            offset,
            len,
            kind,
            decoded,
        });
        self.pos = end;
    }

    /// ESC at `self.pos`. Every branch consumes at least the ESC.
    fn escape(&mut self) {
        let p = self.pos;
        match self.at(p + 1) {
            None | Some('\n') => self.record(ControlKind::Esc, p, p + 1, "ESC".to_string()),
            Some('[') => self.csi(p, p + 2),
            Some(']') => self.string(ControlKind::Osc, p, p + 2),
            Some('P') => self.string(ControlKind::Dcs, p, p + 2),
            Some('X') => self.string(ControlKind::Sos, p, p + 2),
            Some('^') => self.string(ControlKind::Pm, p, p + 2),
            Some('_') => self.string(ControlKind::Apc, p, p + 2),
            Some(_) => {
                // Other ESC: intermediates 0x20-0x2F, then one final 0x30-0x7E.
                let mut i = p + 1;
                while self
                    .at(i)
                    .is_some_and(|c| ('\u{20}'..='\u{2f}').contains(&c))
                {
                    i += 1;
                }
                if self
                    .at(i)
                    .is_some_and(|c| ('\u{30}'..='\u{7e}').contains(&c))
                {
                    i += 1;
                }
                let payload = self.text(p + 1, i);
                self.record(ControlKind::Esc, p, i, join("ESC", &payload));
            }
        }
    }

    /// CSI: parameters 0x30-0x3F, then intermediates 0x20-0x2F, then one final 0x40-0x7E.
    /// `body` is the index of the first unit after the introducer. The first unit outside the
    /// grammar (a newline, end of input, or a bad byte) ends the control and is not consumed.
    fn csi(&mut self, start: usize, body: usize) {
        let mut i = body;
        let mut in_intermediates = false;
        while let Some(c) = self.at(i) {
            let v = c as u32;
            if (0x30..=0x3f).contains(&v) && !in_intermediates {
                i += 1;
            } else if (0x20..=0x2f).contains(&v) {
                in_intermediates = true;
                i += 1;
            } else {
                if (0x40..=0x7e).contains(&v) {
                    i += 1;
                }
                break;
            }
        }
        // The loop takes a final byte (0x40..=0x7E) only as its last unit. Parameters and
        // intermediates never fall in that range, so the last unit taken is the final byte.
        let last = if i > body { self.at(i - 1) } else { None };
        let final_char = last.filter(|c| ('\u{40}'..='\u{7e}').contains(c));
        let payload = self.text(body, i);
        self.record(ControlKind::Csi, start, i, join("CSI", &payload));
        if let Some(final_char) = final_char {
            let params = self.text(body, i - 1);
            self.apply_csi(final_char, &params);
        }
    }

    /// line), C (cursor forward), D (cursor back) and G (cursor to column). Other finals change
    /// nothing visible, and neither does a parameter that is not plain decimal digits (`?`, `;`,
    /// intermediates).
    fn apply_csi(&mut self, final_char: char, params: &str) {
        if !matches!(final_char, 'K' | 'C' | 'D' | 'G')
            || !params.bytes().all(|b| b.is_ascii_digit())
        {
            return;
        }
        let n = params.bytes().fold(0usize, |n, b| {
            n.saturating_mul(10).saturating_add(usize::from(b - b'0'))
        });
        match final_char {
            'K' => match n {
                0 => self.buf.truncate(self.cursor),
                // Why a budget (TRDD-AFBD76TV): blanking the line on every ESC[1K or ESC[2K costs the
                // line length each time, quadratic on a long crafted line. Normal redraws write
                // before they erase again, so the work stays within the input length; once the
                // budget is spent the erase is skipped (the text stays visible).
                1 => {
                    let count = self
                        .buf
                        .len()
                        .min(self.cursor.saturating_add(1))
                        .min(self.erase_left);
                    self.erase_left -= count;
                    for slot in self.buf.iter_mut().take(count) {
                        slot.0 = ' ';
                    }
                }
                2 => {
                    let count = self.buf.len().min(self.erase_left);
                    self.erase_left -= count;
                    for slot in self.buf.iter_mut().take(count) {
                        slot.0 = ' ';
                    }
                }
                _ => {}
            },
            // D: cursor back n columns, stopping at column 0 (the cursor moves only; the text
            // under it stays until a write overwrites it).
            'D' => self.cursor = self.cursor.saturating_sub(n.max(1)),
            // The cap is relative to the line, so a long line never moves the cursor backward.
            'C' => {
                let cap = self.buf.len().saturating_add(CSI_CURSOR_MAX);
                self.cursor = self.cursor.saturating_add(n.max(1)).min(cap);
            }
            // G: same relative cap, so a column far along a long line is reached.
            _ => {
                let cap = self.buf.len().saturating_add(CSI_CURSOR_MAX);
                self.cursor = (n.max(1) - 1).min(cap);
            }
        }
    }

    /// String control (OSC, DCS, SOS, PM, APC). The payload runs to ST (ESC \ or U+009C), or to
    /// BEL for OSC. A terminator on the introducer's line may be any distance away. A terminator
    /// on a later line counts only when it starts within STRING_SPAN_BYTES of the introducer; then
    /// the newlines of the payload are visible line ends. Otherwise the string ends before the
    /// first newline. A bare ESC ends it before the ESC, unconsumed, so the ESC parses as a new
    /// sequence.
    fn string(&mut self, kind: ControlKind, start: usize, body: usize) {
        let limit = self.byte_at(body) + STRING_SPAN_BYTES;
        let mut i = body;
        let mut first_nl: Option<usize> = None;
        let mut newlines = Vec::new();
        // (end of payload, end after the terminator)
        let mut term: Option<(usize, usize)> = None;
        while let Some(c) = self.at(i) {
            if first_nl.is_some() && self.byte_at(i) >= limit {
                break;
            }
            if c == '\n' {
                if first_nl.is_none() {
                    first_nl = Some(i);
                }
                newlines.push(i);
            } else if c == C1_ST || (kind == ControlKind::Osc && c == '\u{7}') {
                term = Some((i, i + 1));
                break;
            } else if c == ESC {
                if self.at(i + 1) == Some('\\') {
                    term = Some((i, i + 2));
                }
                break;
            }
            i += 1;
        }
        match term {
            Some((payload_end, after)) => {
                let decoded = join(kind_name(kind), &self.text(body, payload_end));
                self.record(kind, start, after, decoded);
                for nl in newlines {
                    let off = self.byte_at(nl);
                    self.end_line(Some(off));
                }
            }
            None => {
                let end = first_nl.unwrap_or(i);
                let decoded = join(kind_name(kind), &self.text(body, end));
                self.record(kind, start, end, decoded);
            }
        }
    }
}

/// `NAME payload`, or just `NAME` when the payload is empty.
fn join(name: &str, payload: &str) -> String {
    if payload.is_empty() {
        name.to_string()
    } else {
        format!("{name} {payload}")
    }
}

fn c0_decoded(c: char) -> String {
    let v = c as u32;
    format!("C0 0x{v:02x}")
}

fn kind_name(kind: ControlKind) -> &'static str {
    match kind {
        ControlKind::C0 => "C0",
        ControlKind::Esc => "ESC",
        ControlKind::Csi => "CSI",
        ControlKind::Osc => "OSC",
        ControlKind::Dcs => "DCS",
        ControlKind::Sos => "SOS",
        ControlKind::Pm => "PM",
        ControlKind::Apc => "APC",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_str(input: &str) -> AnsiText {
        parse(input.as_bytes())
    }

    #[test]
    fn sgr_before_every_letter_leaves_the_word_visible() {
        let parsed = parse_str("\x1b[31mN\x1b[32mE\x1b[33mE\x1b[34mD\x1b[35mL\x1b[36mE\x1b[0m");
        assert_eq!(parsed.visible, "NEEDLE");
        assert_eq!(parsed.controls.len(), 7);
        assert!(parsed.controls.iter().all(|c| c.kind == ControlKind::Csi));
    }

    #[test]
    fn osc8_hyperlink_keeps_text_visible_and_url_in_controls() {
        let parsed =
            parse_str("see \x1b]8;;https://example.invalid/doc\x1b\\the doc\x1b]8;;\x1b\\ now\n");
        assert_eq!(parsed.visible, "see the doc now\n");
        assert!(parsed.controls.iter().any(|c| {
            c.kind == ControlKind::Osc && c.decoded == "OSC 8;;https://example.invalid/doc"
        }));
    }

    #[test]
    fn carriage_return_overwrites_and_backspace_moves_back() {
        let parsed = parse_str("abcd\rXY\nab\u{8}c\n");
        assert_eq!(parsed.visible, "XYcd\nac\n");
        assert_eq!(parsed.line_map, [1, 2]);
    }

    #[test]
    fn truncated_csi_at_line_end_does_not_swallow_next_line() {
        let parsed = parse_str("a\x1b[31\nnext\n");
        assert_eq!(parsed.visible, "a\nnext\n");
        assert_eq!(parsed.line_map, [1, 2]);
        assert_eq!(parsed.line_map.len(), parsed.visible.lines().count());
        assert_eq!(parsed.controls.len(), 1);
        assert_eq!(parsed.controls[0].decoded, "CSI 31");
        assert_eq!(parsed.controls[0].line, 1);
    }

    #[test]
    fn raw_eight_bit_csi_byte_is_parsed() {
        let parsed = parse_c1(b"\x9b31mhi\n");
        assert_eq!(parsed.visible, "hi\n");
        assert_eq!(parsed.controls.len(), 1);
        assert_eq!(parsed.controls[0].kind, ControlKind::Csi);
        assert_eq!(parsed.controls[0].decoded, "CSI 31m");
        assert_eq!(parsed.controls[0].offset, 0);
        assert!(!has_ansi(b"\x9b31m"));
    }

    #[test]
    fn raw_c1_bytes_are_text_in_parse_and_controls_in_parse_c1() {
        // ESC colour around a word; raw 0x9B 0x9E 0x9F sit at byte offsets 16, 17, 18.
        let input = b"\x1b[31mNEEDLE\x1b[0m \x9b\x9e\x9f tail\n";
        let plain = parse(input);
        assert_eq!(plain.visible, "NEEDLE \u{FFFD}\u{FFFD}\u{FFFD} tail\n");
        let colours: Vec<&str> = plain.controls.iter().map(|c| c.decoded.as_str()).collect();
        assert_eq!(colours, ["CSI 31m", "CSI 0m"]);
        let c1 = parse_c1(input);
        assert!(c1
            .controls
            .iter()
            .any(|c| c.offset == 16 && c.kind == ControlKind::Csi));
    }

    #[test]
    fn cursor_forward_on_a_long_line_never_moves_back() {
        let mut input = vec![b'a'; 5000];
        input.extend_from_slice(b"\x1b[1Cb\n");
        let parsed = parse(&input);
        assert!(parsed.visible.ends_with("a b\n"));
        assert_eq!(parsed.visible.chars().count(), 5003);
    }

    #[test]
    fn cursor_to_column_past_4096_on_a_long_line() {
        let mut input = vec![b'a'; 5000];
        input.extend_from_slice(b"\x1b[4500Gb\n");
        let parsed = parse(&input);
        assert_eq!(parsed.visible.chars().nth(4499), Some('b'));
        assert_eq!(parsed.visible.chars().count(), 5001);
    }

    #[test]
    fn utf8_encoded_eight_bit_csi_is_parsed() {
        let parsed = parse_str("\u{9b}31mhi\n");
        assert_eq!(parsed.visible, "hi\n");
        assert_eq!(parsed.controls[0].decoded, "CSI 31m");
        assert!(has_ansi("\u{9b}31m".as_bytes()));
    }

    #[test]
    fn utf8_continuation_bytes_are_not_c1_controls() {
        let input = "€ “q”\n";
        let parsed = parse_str(input);
        assert_eq!(parsed.visible, input);
        assert!(parsed.controls.is_empty());
        assert!(!has_ansi(input.as_bytes()));
    }

    #[test]
    fn nul_is_removed_from_visible_text() {
        let parsed = parse_str("a\0b\n");
        assert_eq!(parsed.visible, "ab\n");
        assert_eq!(parsed.controls[0].kind, ControlKind::C0);
        assert_eq!(parsed.controls[0].decoded, "C0 0x00");
    }

    #[test]
    fn offset_map_gives_original_byte_offset_of_each_visible_char() {
        let parsed = parse_str("a\x1b[31mb");
        assert_eq!(parsed.visible, "ab");
        assert_eq!(parsed.offset_map, [0, 6]);
    }

    #[test]
    fn string_spanning_lines_keeps_line_structure() {
        let parsed = parse_str("x\x1b]0;title\nmore\x1b\\y\n");
        assert_eq!(parsed.visible, "x\ny\n");
        assert_eq!(parsed.line_map, [1, 2]);
        assert_eq!(parsed.controls[0].kind, ControlKind::Osc);
        assert_eq!(parsed.controls[0].line, 1);
        assert_eq!(parsed.controls[0].decoded, "OSC 0;title\nmore");
    }

    #[test]
    fn string_does_not_span_lines_when_terminator_is_beyond_4096_bytes() {
        let mut input = b"\x1b]0;\n".to_vec();
        input.extend_from_slice(&[b'a'; 5000]);
        input.extend_from_slice(b"\x1b\\");
        let parsed = parse(&input);
        assert_eq!(parsed.controls[0].kind, ControlKind::Osc);
        assert_eq!(parsed.controls[0].decoded, "OSC 0;");
        assert_eq!(parsed.line_map, [1, 2]);
    }

    #[test]
    fn every_string_kind_and_charset_sequence_is_a_control() {
        let parsed = parse_str(
            "a\x1b]0;t\x07b\x1bPq1\x1b\\c\x1b(Bd\x1bXs\x1b\\e\x1b^p\x1b\\f\x1b_a\x1b\\g\n",
        );
        assert_eq!(parsed.visible, "abcdefg\n");
        let kinds: Vec<ControlKind> = parsed.controls.iter().map(|c| c.kind).collect();
        assert_eq!(
            kinds,
            [
                ControlKind::Osc,
                ControlKind::Dcs,
                ControlKind::Esc,
                ControlKind::Sos,
                ControlKind::Pm,
                ControlKind::Apc
            ]
        );
        let decoded: Vec<&str> = parsed.controls.iter().map(|c| c.decoded.as_str()).collect();
        assert_eq!(
            decoded,
            ["OSC 0;t", "DCS q1", "ESC (B", "SOS s", "PM p", "APC a"]
        );
    }

    #[test]
    fn crlf_is_a_line_end_and_invalid_byte_is_replacement_char() {
        let parsed = parse(b"ab\r\nc\xffd\n");
        assert_eq!(parsed.visible, "ab\nc\u{FFFD}d\n");
        assert!(parsed.controls.is_empty());
        assert_eq!(parsed.line_map, [1, 2]);
    }

    #[test]
    fn erase_in_line_drops_text_overwritten_after_cr() {
        let parsed = parse_str("Downloading 100%\r\x1b[KDone\n");
        assert_eq!(parsed.visible, "Done\n");
        assert_eq!(parsed.offset_map.len(), parsed.visible.chars().count());
    }

    #[test]
    fn cursor_forward_leaves_a_space_gap() {
        let parsed = parse_str("a\x1b[1Cb\n");
        assert_eq!(parsed.visible, "a b\n");
        assert_eq!(parsed.offset_map.len(), parsed.visible.chars().count());
    }

    #[test]
    fn cursor_to_column_overwrites_in_place() {
        let parsed = parse_str("abcdef\x1b[3GXY\n");
        assert_eq!(parsed.visible, "abXYef\n");
        assert_eq!(parsed.offset_map.len(), parsed.visible.chars().count());
    }

    #[test]
    fn huge_cursor_forward_is_capped_and_does_not_panic() {
        let parsed = parse_str("a\x1b[999999999999Cb\n");
        assert!(parsed.visible.chars().count() < 5000);
        assert_eq!(parsed.offset_map.len(), parsed.visible.chars().count());
    }

    #[test]
    fn csi_with_private_parameter_changes_no_visible_text() {
        let parsed = parse_str("abc\x1b[?25Kd\n");
        assert_eq!(parsed.visible, "abcd\n");
        assert_eq!(parsed.offset_map.len(), parsed.visible.chars().count());
    }

    #[test]
    fn erase_to_cursor_blanks_text_up_to_and_at_cursor() {
        let parsed = parse_str("abcdef\x1b[3G\x1b[1K\n");
        assert_eq!(parsed.visible, "   def\n");
        assert_eq!(parsed.offset_map.len(), parsed.visible.chars().count());
    }

    #[test]
    fn erase_to_cursor_past_end_of_line_blanks_whole_line() {
        let parsed = parse_str("ab\x1b[5G\x1b[1Kc\n");
        assert_eq!(parsed.visible, "    c\n");
        assert_eq!(parsed.offset_map.len(), parsed.visible.chars().count());
    }

    #[test]
    fn erase_whole_line_keeps_cursor_position() {
        let parsed = parse_str("abc\x1b[2Kd\n");
        assert_eq!(parsed.visible, "   d\n");
        assert_eq!(parsed.offset_map.len(), parsed.visible.chars().count());
    }

    #[test]
    fn cursor_forward_without_parameter_moves_one_column() {
        let parsed = parse_str("a\x1b[Cb\n");
        assert_eq!(parsed.visible, "a b\n");
        assert_eq!(parsed.offset_map.len(), parsed.visible.chars().count());
    }

    #[test]
    fn cursor_to_column_without_parameter_goes_to_first_column() {
        let parsed = parse_str("abc\x1b[Gx\n");
        assert_eq!(parsed.visible, "xbc\n");
        assert_eq!(parsed.offset_map.len(), parsed.visible.chars().count());
    }

    #[test]
    fn repeated_cursor_jumps_stay_within_the_padding_budget() {
        let parsed = parse_str(&"\x1b[4096Cx\n".repeat(1000));
        assert!(parsed.visible.chars().count() < 30000);
        assert_eq!(parsed.offset_map.len(), parsed.visible.chars().count());
    }

    #[test]
    fn repeated_line_erases_stay_within_the_erase_budget() {
        // Each ESC[1K would blank the whole growing line: quadratic without a budget. 100k
        // units must finish at once, and the visible text keeps one char per write.
        let started = std::time::Instant::now();
        let parsed = parse_str(&"a\x1b[1K".repeat(100_000));
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert_eq!(parsed.offset_map.len(), parsed.visible.chars().count());
        let parsed = parse_str(&"a\x1b[2K".repeat(100_000));
        assert_eq!(parsed.offset_map.len(), parsed.visible.chars().count());
    }

    #[test]
    fn line_erases_within_the_budget_still_blank_text() {
        assert_eq!(parse_str("abc\x1b[2K").visible, "   ");
    }

    #[test]
    fn cursor_back_lets_a_write_overwrite_earlier_text() {
        // abc, back two columns, X: the cursor sits on b.
        assert_eq!(parse_str("abc\x1b[2DX").visible, "aXc");
        // No count means one column.
        assert_eq!(parse_str("abc\x1b[DX").visible, "abX");
    }

    #[test]
    fn cursor_back_stops_at_column_zero() {
        assert_eq!(parse_str("ab\x1b[99DX").visible, "Xb");
        assert_eq!(parse_str("ab\x1b[99999999999999999999DX").visible, "Xb");
    }
}
