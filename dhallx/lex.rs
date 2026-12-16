use alloc::collections::VecDeque;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Display;
use hashbrown::{HashMap, HashSet};

use crate::{Error, SLoc};

#[cfg(not(feature = "std"))]
use alloc::borrow::ToOwned;
#[cfg(not(feature = "std"))]
use alloc::string::ToString;
#[cfg(not(feature = "std"))]
use alloc::{format, vec};

/// `\uXXXX` escapes carry exactly this many hex digits
const UNICODE_ESCAPE_HEX_DIGITS: usize = 4;
/// `\u{...}` escapes carry at most this many significant hex digits
/// (any number of leading zeros may precede them)
const UNICODE_ESCAPE_MAX_HEX_DIGITS: usize = 6;
/// Largest valid Unicode codepoint
const MAX_CODEPOINT: u32 = 0x10FFFF;
/// UTF-16 surrogate halves are not valid codepoints
const SURROGATE_RANGE: core::ops::RangeInclusive<u32> = 0xD800..=0xDFFF;
/// UTF-8 lead-byte prefixes: ASCII, then 110/1110/11110 masks for 2/3/4 bytes
const UTF8_ASCII_MAX: u8 = 0x80;
const UTF8_LEAD_MASK_2: u8 = 0xE0;
const UTF8_LEAD_2: u8 = 0xC0;
const UTF8_LEAD_MASK_3: u8 = 0xF0;
const UTF8_LEAD_3: u8 = 0xE0;
const UTF8_LEAD_MASK_4: u8 = 0xF8;
const UTF8_LEAD_4: u8 = 0xF0;

/// `Infinity` — the bare spelling is a `Double` literal, `±Infinity` too
const INFINITY: &[u8] = b"Infinity";
/// Radix of the `0x` natural-literal prefix
const RADIX_HEX: u32 = 16;
/// Radix of the `0b` natural-literal prefix
const RADIX_BINARY: u32 = 2;
/// Preprocessor directive names, recognized after a leading `#`
const DIRECTIVES: [&str; 8] = [
    "define", "include", "ifdef", "ifndef", "if", "endif", "else", "undef",
];

/// Dhall tokens
#[derive(Clone, PartialEq, Debug)]
pub enum Tok {
    /* Special: */
    EndOfFile,
    EndOfMacro,
    Backslash,
    StartOfDirective,
    SkipMe,

    /* Literals: */
    Id(Rc<str>),
    StrLit(Rc<str>),
    /// A chunk of a multi-line `''...''` string literal (needs indentation stripping)
    StrLitMl(Rc<str>),
    NaturalLit(u64),
    IntegerLit(i64),
    DoubleLit(f64),
    /// `0x"..."` bytes literal; raw hex content, case preserved
    BytesLit(Rc<str>),
    BoolLit(bool),
    /// `HH:MM:SS[.frac]` time literal; raw text, fraction preserved verbatim
    TimeLit(Rc<str>),
    /// `YYYY-MM-DD` date literal; raw text
    DateLit(Rc<str>),
    /// `±HH:MM` time zone literal; raw text, sign included
    TimeZoneLit(Rc<str>),
    /// `YYYY-MM-DDTHH:MM:SS[.frac][±HH:MM]` date-time literal; raw text
    DateTimeLit(Rc<str>),
    /// `HH:MM:SS[.frac]±HH:MM` time-with-timezone; raw text (the parser
    /// desugars it to a `{ time, timeZone }` record)
    TimeTzLit(Rc<str>),

    /* Keywords: */
    Let,
    In,
    As,
    If,
    Then,
    Else,
    True,
    False,
    Some,
    None,
    Merge,
    Assert,
    ToMap,
    With,

    /* Operators */
    Lambda,
    Arrow,
    Forall,
    Assign,
    Plus,
    Minus,
    Multiply,
    Divide,
    Modulo,
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    LogicalAnd,
    LogicalOr,
    LogicalNot,
    Concat,
    Prefer,
    Combine,
    VBar,
    ImportAlt,
    /// A local path import: `./x.dhall`, `../x`, `/x`, `~/x`
    /// (quoted segments already unquoted)
    ImportPath(Rc<str>),
    /// A remote URL import: `http://…`, `https://…` (the lexer sniffs the
    /// scheme, so the parser does not have to)
    RemoteImport(Rc<str>),
    /// `env:VAR`
    EnvImport(Rc<str>),
    /// `missing`
    Missing,
    /// `sha256:<hex>` import hash (hex digits only)
    ImportHash(Rc<str>),
    Equiv,
    CombineTypes,
    ListAppend,
    InterpolationStart,
    InterpolationEnd,

    /* Delimiters */
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Dot,
    Colon,
    DoubleColon,
    SemiColon,

    /* Other */
    At,
}

impl Display for Tok {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        use Tok::*;
        f.write_str(match self {
            EndOfFile => return Ok(()),
            EndOfMacro => "<END-OF-MACRO>",
            Backslash => "\\",
            StartOfDirective => "<START-OF-DIRECTIVE>",
            SkipMe => "<SKIP-ME>",
            Id(id) => return write!(f, "{}", &**id),
            StrLit(str) => return write!(f, "\"{}\"", &**str),
            StrLitMl(str) => return write!(f, "''{}''", &**str),
            NaturalLit(n) => return write!(f, "{}", n),
            IntegerLit(n) => return write!(f, "{}", n),
            DoubleLit(n) => return write!(f, "{}", n),
            BytesLit(h) => return write!(f, "0x\"{}\"", h),
            BoolLit(b) => return write!(f, "{}", b),
            TimeLit(t) => return write!(f, "{}", t),
            DateLit(d) => return write!(f, "{}", d),
            TimeZoneLit(z) => return write!(f, "{}", z),
            DateTimeLit(dt) => return write!(f, "{}", dt),
            TimeTzLit(t) => return write!(f, "{}", t),
            Let => "let",
            In => "in",
            As => "as",
            If => "if",
            Then => "then",
            Else => "else",
            True => "True",
            False => "False",
            Some => "Some",
            None => "None",
            Merge => "merge",
            Assert => "assert",
            ToMap => "toMap",
            With => "with",
            Lambda => "λ",
            Arrow => "→",
            Forall => "∀",
            Assign => "=",
            Plus => "+",
            Minus => "-",
            Multiply => "*",
            Divide => "/",
            Modulo => "%",
            Equal => "==",
            NotEqual => "!=",
            Less => "<",
            LessOrEqual => "<=",
            Greater => ">",
            GreaterOrEqual => ">=",
            LogicalAnd => "&&",
            LogicalOr => "||",
            LogicalNot => "!",
            Concat => "++",
            Prefer => "//",
            Combine => "∧",
            VBar => "|",
            Equiv => "≡",
            CombineTypes => "⩓",
            ListAppend => "#",
            ImportAlt => "?",
            ImportPath(p) => return write!(f, "{}", &**p),
            RemoteImport(p) => return write!(f, "{}", &**p),
            EnvImport(v) => return write!(f, "env:{}", &**v),
            Missing => "missing",
            ImportHash(h) => return write!(f, "sha256:{}", &**h),
            InterpolationStart => "${",
            InterpolationEnd => "}",
            LParen => "(",
            RParen => ")",
            LBracket => "[",
            RBracket => "]",
            LBrace => "{",
            RBrace => "}",
            Comma => ",",
            Dot => ".",
            Colon => ":",
            DoubleColon => "::",
            SemiColon => ";",
            At => "@",
        })
    }
}

impl Tok {
    /// Compare against a keyword/identifier string. `#if` and `#else` reach
    /// the keyword arms: the directive name is lexed as a normal token, so
    /// `if` arrives as `Tok::If`, not `Tok::Id("if")`.
    pub fn eq_to_str(&self, m: &str) -> bool {
        match self {
            Tok::Id(id) => id.as_ref() == m,
            Tok::Let => m == "let",
            Tok::In => m == "in",
            Tok::As => m == "as",
            Tok::If => m == "if",
            Tok::Then => m == "then",
            Tok::Else => m == "else",
            Tok::True => m == "True",
            Tok::False => m == "False",
            Tok::Some => m == "Some",
            Tok::None => m == "None",
            Tok::Merge => m == "merge",
            Tok::Assert => m == "assert",
            Tok::ToMap => m == "toMap",
            Tok::With => m == "with",
            _ => false,
        }
    }
}

/// A comment captured by the lexer (used by `dhall --format` to re-emit
/// comments the AST itself does not carry): byte offset and 1-based line and
/// column of the comment start, plus the full text including `--` / `{- -}`
/// delimiters.
#[derive(Clone, Debug)]
pub struct Comment {
    pub offset: usize,
    pub line: usize,
    pub col: usize,
    pub text: String,
}

/// File being lexed
pub struct File {
    sloc: SLoc,
    data: Vec<u8>,
    pos: usize,
    /// Comments skipped while lexing this file, in source order
    comments: Vec<Comment>,
}

/// Macro definition for preprocessor support
#[derive(Clone, Debug)]
pub struct Macro {
    sloc: SLoc,
    parameters: Vec<Rc<str>>,
    value: Vec<(SLoc, Tok)>,
    disabled: bool,
}

impl Macro {
    fn disabled() -> Self {
        Self {
            sloc: SLoc::unknown(),
            parameters: vec![],
            value: vec![],
            disabled: true,
        }
    }
}

/// Lexer state
pub struct State {
    pub string_pool: HashSet<Rc<str>>,
    pub macros: Vec<HashMap<Rc<str>, Macro>>,
    pub buf: String,
    pub tokqueue: VecDeque<(SLoc, Tok)>,
    pub in_string: bool,
    pub string_multiline: bool,
    pub interpolation_depth: usize,
    /// Multiline flags of strings suspended by a nested `${` interpolation
    /// (stack: one entry per open interpolation level)
    pub suspended_strings: Vec<bool>,
    /// Open `{` braces per interpolation level (record literals etc.), so
    /// their closing `}` is not mistaken for the end of the `${...}`
    pub interp_brace_depths: Vec<usize>,
    /// The last emitted token, used to disambiguate a leading `/` (absolute
    /// path import) from the divide operator: after a token that can end an
    /// expression, `/` is division
    pub prev: Option<Tok>,
}

/// Can this token end an expression (making a following `/` a division)?
fn tok_ends_expr(tok: &Tok) -> bool {
    matches!(
        tok,
        Tok::Id(_)
            | Tok::StrLit(_)
            | Tok::StrLitMl(_)
            | Tok::NaturalLit(_)
            | Tok::IntegerLit(_)
            | Tok::DoubleLit(_)
            | Tok::BytesLit(_)
            | Tok::BoolLit(_)
            | Tok::TimeLit(_)
            | Tok::DateLit(_)
            | Tok::TimeZoneLit(_)
            | Tok::DateTimeLit(_)
            | Tok::TimeTzLit(_)
            | Tok::InterpolationEnd
            | Tok::RParen
            | Tok::RBracket
            | Tok::RBrace
    )
}

/// `simple-label-next-char` (`ALPHANUM / "-" / "/" / "_"`), plus `'` which
/// dhallx accepts as a superset extension
fn is_label_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '/' | '_' | '\'')
}

/// `is_label_char` for an ASCII byte (used on raw input, where a non-ASCII
/// byte can never be a `simple-label-next-char`)
fn is_label_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'/' | b'_')
}

/// Characters that may appear in an `http-raw` URL: `unreserved`,
/// `pct-encoded`, `sub-delims`, `":"`, `"@"`, `"/"` and `"?"`. `#`, `(`, `)`,
/// `,` and `"` are deliberately absent — they have meaning in Dhall — and
/// `[`/`]` are handled separately because they only delimit an `IP-literal`.
fn is_url_char(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(
            c,
            '-' | '.'
                | '_'
                | '~'
                | '%'
                | '!'
                | '$'
                | '&'
                | '\''
                | '*'
                | '+'
                | ';'
                | '='
                | ':'
                | '@'
                | '/'
                | '?'
        )
}

/// `±n` as an `i64`. `i64::MIN`'s magnitude has no positive `i64` twin, so it
/// is special-cased rather than rejected.
fn signed_i64(n: u64, negative: bool) -> Option<i64> {
    if !negative {
        return i64::try_from(n).ok();
    }
    if n == i64::MAX as u64 + 1 {
        return Some(i64::MIN);
    }
    i64::try_from(n).ok().map(core::ops::Neg::neg)
}

impl State {
    /// Intern `s` in the string pool, returning the shared `Rc<str>`
    fn pool(&mut self, s: &str) -> Rc<str> {
        if let Some(rc) = self.string_pool.get(s) {
            rc.clone()
        } else {
            let rc: Rc<str> = Rc::from(s);
            self.string_pool.insert(rc.clone());
            rc
        }
    }

    /// Intern the current contents of `buf`
    fn get_buf(&mut self) -> Rc<str> {
        let buf = core::mem::take(&mut self.buf);
        let rc = self.pool(&buf);
        self.buf = buf;
        rc
    }

    fn get_macro(&mut self, id: &str) -> Option<&Macro> {
        for map in self.macros.iter().rev() {
            if let Some(m) = map.get(id) {
                if m.disabled {
                    return None;
                }
                return Some(m);
            }
        }
        None
    }
}

/// The Dhall lexer
pub struct Lexer {
    pub files: Vec<File>,
    pub state: State,
    pub peeked: Option<(SLoc, Tok)>,
    pub expand: bool,
    pub ifdef_stack: Vec<bool>,
    /// Directories searched for `#include "..."` / `#include <...>` (std only)
    pub include_paths: Vec<String>,
}

impl File {
    /// Record the comment spanning `start..end` (starting at `line`/`col`).
    fn push_comment(&mut self, start: usize, line: usize, col: usize, end: usize) {
        self.comments.push(Comment {
            offset: start,
            line,
            col,
            text: String::from_utf8_lossy(&self.data[start..end]).into_owned(),
        });
    }

    fn skip_whitespace(&mut self) -> bool {
        while self.pos < self.data.len() {
            match self.data[self.pos] {
                b' ' | b'\t' | b'\r' => {
                    self.pos += 1;
                    self.sloc.col += 1;
                    continue;
                }
                b'\n' => {
                    self.pos += 1;
                    self.sloc.line += 1;
                    self.sloc.col = 1;
                    continue;
                }
                // Single-line comments: `--` only. (`//` is the prefer
                // operator in Dhall, not a comment.)
                b'-' if self.data.get(self.pos + 1).cloned() == Some(b'-') => {
                    let start = self.pos;
                    let line = self.sloc.line as usize;
                    let col = self.sloc.col as usize;
                    self.pos += 2;
                    self.sloc.col += 2;
                    // count characters, not bytes: `sloc.col` is a column
                    while let Some((c, _)) = self.read_char() {
                        if c == '\n' {
                            self.sloc.line += 1;
                            self.sloc.col = 1;
                            break;
                        }
                    }
                    // the loop consumed the trailing newline (1 byte)
                    let end = if self.data.get(self.pos.wrapping_sub(1)) == Some(&b'\n') {
                        self.pos - 1
                    } else {
                        self.pos
                    };
                    self.push_comment(start, line, col, end);
                    continue;
                }
                // Multi-line comments: {- -} or /* */
                b'{' if self.data.get(self.pos + 1).cloned() == Some(b'-') => {
                    let start = self.pos;
                    let line = self.sloc.line as usize;
                    let col = self.sloc.col as usize;
                    self.pos += 2;
                    self.sloc.col += 2;
                    self.skip_block_comment(b"{-", b"-}");
                    let end = self.pos;
                    self.push_comment(start, line, col, end);
                    continue;
                }
                b'/' if self.data.get(self.pos + 1).cloned() == Some(b'*') => {
                    let start = self.pos;
                    let line = self.sloc.line as usize;
                    let col = self.sloc.col as usize;
                    self.pos += 2;
                    self.sloc.col += 2;
                    self.skip_block_comment(b"/*", b"*/");
                    let end = self.pos;
                    self.push_comment(start, line, col, end);
                    continue;
                }
                _ => return false,
            }
        }
        true
    }

    /// Skip a block comment body up to and including the matching `end`
    /// terminator. Block comments nest (`{- a {- b -} c -}`), so track the
    /// depth of the `start`/`end` pair. Unterminated comments run to EOF.
    fn skip_block_comment(&mut self, start: &[u8; 2], end: &[u8; 2]) {
        let mut depth = 1usize;
        while let Some((c, _)) = self.read_char() {
            if c == '\n' {
                self.sloc.line += 1;
                self.sloc.col = 1;
                continue;
            }
            if c == end[0] as char && self.data.get(self.pos).cloned() == Some(end[1]) {
                self.read_char();
                depth -= 1;
                if depth == 0 {
                    return;
                }
            } else if c == start[0] as char && self.data.get(self.pos).cloned() == Some(start[1]) {
                self.read_char();
                depth += 1;
            }
        }
    }

    // Decode the UTF-8 character starting at `pos`: returns the character
    // and its byte length, or None on invalid/truncated UTF-8
    fn char_at(&self, pos: usize) -> Option<(char, usize)> {
        let first_byte = *self.data.get(pos)?;
        if first_byte < UTF8_ASCII_MAX {
            return Some((first_byte as char, 1));
        }
        let char_len = match first_byte {
            b if (b & UTF8_LEAD_MASK_2) == UTF8_LEAD_2 => 2,
            b if (b & UTF8_LEAD_MASK_3) == UTF8_LEAD_3 => 3,
            b if (b & UTF8_LEAD_MASK_4) == UTF8_LEAD_4 => 4,
            _ => return None, // Invalid UTF-8
        };
        let bytes = self.data.get(pos..pos + char_len)?;
        let c = core::str::from_utf8(bytes).ok()?.chars().next()?;
        Some((c, char_len))
    }

    // Read a single character (handles both ASCII and UTF-8), returning it
    // with its byte length so callers never decode it twice
    fn read_char(&mut self) -> Option<(char, usize)> {
        let (c, char_len) = self.char_at(self.pos)?;
        self.pos += char_len;
        self.sloc.col += 1;
        Some((c, char_len))
    }

    // Peek at the next character without consuming it
    fn peek_char(&self) -> Option<char> {
        self.char_at(self.pos).map(|(c, _)| c)
    }

    /// Does a preprocessor directive (or a shebang) start at `pos`? `#` is
    /// also Dhall's list-append operator, so the name has to be one of
    /// `DIRECTIVES` and must not be a prefix of a longer label. `#!` is only
    /// a shebang in the prologue (`complete-dhall-file = *shebang …`).
    fn at_directive(&self, prologue: bool) -> bool {
        if prologue && self.data.get(self.pos).cloned() == Some(b'!') {
            return true;
        }
        let rest = &self.data[self.pos..];
        DIRECTIVES.iter().any(|d| {
            rest.starts_with(d.as_bytes())
                && !matches!(rest.get(d.len()), Some(b) if is_label_byte(*b))
        })
    }

    // Read an identifier (can start with letter, underscore, or Unicode letter)
    fn read_identifier(
        &mut self,
        state: &mut State,
        sloc: SLoc,
        first_char: char,
    ) -> Result<(SLoc, Tok), Error> {
        state.buf.clear();
        state.buf.push(first_char);

        // `simple-label-next-char` minus `/`: the `/` continuation is
        // deferred so an import prefix can win over the label rule, which
        // would otherwise swallow the `//` of `http://…`
        while let Some(c) = self.peek_char() {
            if is_label_char(c) && c != '/' {
                self.read_char();
                state.buf.push(c);
            } else {
                break;
            }
        }

        // Import keywords/prefixes (`missing`, `env:…`, `http(s)://…`,
        // `sha256:…`, `text:…`); these fall back to a plain identifier when
        // the following characters don't match the import syntax
        if matches!(first_char, 'm' | 'e' | 'h' | 's' | 't') {
            if let Some(tok) = self.read_import_keyword(state, sloc.clone())? {
                return Ok((sloc, tok));
            }
        }

        // `/` is a `simple-label-next-char`: `Natural/fold`, `a/b`, `missing/`
        while let Some(c) = self.peek_char() {
            if is_label_char(c) {
                self.read_char();
                state.buf.push(c);
            } else {
                break;
            }
        }

        match state.buf.as_str() {
            "let" => Ok((sloc, Tok::Let)),
            "in" => Ok((sloc, Tok::In)),
            "as" => Ok((sloc, Tok::As)),
            "if" => Ok((sloc, Tok::If)),
            "then" => Ok((sloc, Tok::Then)),
            "else" => Ok((sloc, Tok::Else)),
            "True" => Ok((sloc, Tok::BoolLit(true))),
            "False" => Ok((sloc, Tok::BoolLit(false))),
            "Some" => Ok((sloc, Tok::Some)),
            "None" => Ok((sloc, Tok::None)),
            "merge" => Ok((sloc, Tok::Merge)),
            "assert" => Ok((sloc, Tok::Assert)),
            "toMap" => Ok((sloc, Tok::ToMap)),
            "with" => Ok((sloc, Tok::With)),
            "forall" => Ok((sloc, Tok::Forall)),
            "Infinity" => Ok((sloc, Tok::DoubleLit(f64::INFINITY))),
            "NaN" => Ok((sloc, Tok::DoubleLit(f64::NAN))),
            _ => {
                let id = state.get_buf();
                Ok((sloc, Tok::Id(id)))
            }
        }
    }

    /// Consume `n` characters (advancing pos + sloc)
    fn skip(&mut self, n: usize) {
        for _ in 0..n {
            self.read_char();
        }
    }

    /// Try to lex a date / time / datetime literal starting with the already
    /// consumed digit `first_char` (pos points just past it). Returns None
    /// when the input does not match any of those patterns.
    fn try_date_time(&mut self, sloc: SLoc, first_char: char) -> Option<(SLoc, Tok)> {
        let start = self.pos - first_char.len_utf8();
        // match first (immutable borrows), consume afterwards
        let matched: Option<(usize, u8)> = {
            let b = |off: usize| self.data.get(start + off).copied();
            let dig = |off: usize, n: usize| {
                (0..n).all(|i| matches!(b(off + i), Some(c) if c.is_ascii_digit()))
            };
            // date: `dddd-dd-dd`
            let is_date =
                dig(1, 3) && b(4) == Some(b'-') && dig(5, 2) && b(7) == Some(b'-') && dig(8, 2);
            // time: `dd:dd:dd` (first_char + one more digit)
            let is_time =
                dig(1, 1) && b(2) == Some(b':') && dig(3, 2) && b(5) == Some(b':') && dig(6, 2);
            // time zone suffix: `Z` or `±dd:dd`
            let tz_len = |off: usize| {
                if b(off) == Some(b'Z') {
                    return Some(1);
                }
                if matches!(b(off), Some(b'+') | Some(b'-'))
                    && dig(off + 1, 2)
                    && b(off + 3) == Some(b':')
                    && dig(off + 4, 2)
                {
                    Some(6)
                } else {
                    None
                }
            };
            // fractional seconds: `.` followed by 1+ digits
            let frac_len = |off: usize| {
                if b(off) == Some(b'.') {
                    let mut n = 1;
                    while matches!(b(off + n), Some(c) if c.is_ascii_digit()) {
                        n += 1;
                    }
                    if n > 1 {
                        return Some(n);
                    }
                }
                None
            };
            if is_date {
                if b(10) == Some(b'T') {
                    // datetime: date `T` time [frac] [tz]
                    let t = 11; // past 'T'
                    if dig(t, 2)
                        && b(t + 2) == Some(b':')
                        && dig(t + 3, 2)
                        && b(t + 5) == Some(b':')
                        && dig(t + 6, 2)
                    {
                        let mut end = t + 8;
                        if let Some(n) = frac_len(end) {
                            end += n;
                        }
                        if let Some(n) = tz_len(end) {
                            end += n;
                        }
                        Some((end, b'D'))
                    } else {
                        None
                    }
                } else {
                    Some((10, b'd'))
                }
            } else if is_time {
                let mut end = 8; // `dd:dd:dd`
                if let Some(n) = frac_len(end) {
                    end += n;
                }
                if let Some(n) = tz_len(end) {
                    Some((end + n, b'z'))
                } else {
                    Some((end, b't'))
                }
            } else {
                None
            }
        };
        let (end, kind) = matched?;
        let text = core::str::from_utf8(&self.data[start..start + end]).unwrap();
        // `time-offset = "Z" / time-numoffset`: `Z` desugars to `+00:00`
        let raw: Rc<str> = match text.strip_suffix('Z') {
            Some(head) => Rc::from(format!("{}+00:00", head).as_str()),
            None => Rc::from(text),
        };
        self.skip(end - 1); // first_char already consumed
        let tok = match kind {
            b'D' => Tok::DateTimeLit(raw),
            b'd' => Tok::DateLit(raw),
            b'z' => Tok::TimeTzLit(raw),
            _ => Tok::TimeLit(raw),
        };
        Some((sloc, tok))
    }

    /// Try to lex a `±HH:MM` time zone literal starting with the already
    /// consumed sign `first_char`.
    fn try_timezone(&mut self, sloc: SLoc, first_char: char) -> Option<(SLoc, Tok)> {
        let start = self.pos - first_char.len_utf8();
        let matched = {
            let b = |off: usize| self.data.get(start + off).copied();
            let dig = |off: usize, n: usize| {
                (0..n).all(|i| matches!(b(off + i), Some(c) if c.is_ascii_digit()))
            };
            dig(1, 2) && b(3) == Some(b':') && dig(4, 2)
        };
        if matched {
            let raw: Rc<str> = Rc::from(
                core::str::from_utf8(&self.data[start..start + 6]).expect("ascii literal"),
            );
            self.skip(5); // rest of the 6 tz chars
            return Some((sloc, Tok::TimeZoneLit(raw)));
        }
        None
    }

    // Read a number literal (natural, integer, or double)
    fn read_number(
        &mut self,
        state: &mut State,
        sloc: SLoc,
        first_char: char,
    ) -> Result<(SLoc, Tok), Error> {
        // Date/time/datetime literals (`2000-01-01`, `12:00:00.5`, …) and
        // time zones (`+08:00`) match before the generic number path
        if first_char.is_ascii_digit() {
            if let Some(tok) = self.try_date_time(sloc.clone(), first_char) {
                return Ok(tok);
            }
        } else if let Some(tok) = self.try_timezone(sloc.clone(), first_char) {
            return Ok(tok);
        }

        let negative = first_char == '-';
        let signed = negative || first_char == '+';

        // `0x` hexadecimal and `0b` binary naturals. Both are standard Dhall
        // and both may carry a sign (`-0x1A`, `+0b101`); `_` separates digits.
        // For a signed literal the leading `0` is still ahead of `pos`.
        let zero_at = if signed { self.pos } else { self.pos - 1 };
        let radix = if self.data.get(zero_at).cloned() == Some(b'0') {
            match self.data.get(zero_at + 1).cloned() {
                Some(b'x') => Some((RADIX_HEX, 'x')),
                Some(b'b') => Some((RADIX_BINARY, 'b')),
                _ => None,
            }
        } else {
            None
        };
        if let Some((radix, letter)) = radix {
            if signed {
                self.read_char(); // the leading '0'
            }
            self.read_char(); // the radix letter
            state.buf.clear();
            while let Some(c) = self.peek_char() {
                if c == '_' {
                    self.read_char();
                } else if c.is_digit(radix) {
                    self.read_char();
                    state.buf.push(c);
                } else {
                    break;
                }
            }
            if state.buf.is_empty() {
                return Err(Error::Lex(
                    sloc,
                    format!("`0{}` literal needs at least one digit", letter),
                ));
            }
            let digits = state.buf.as_str();
            let n = u64::from_str_radix(digits, radix).map_err(|_| {
                Error::Lex(
                    sloc.clone(),
                    format!("natural literal out of range: 0{}{}", letter, digits),
                )
            })?;
            if !signed {
                return Ok((sloc, Tok::NaturalLit(n)));
            }
            return match signed_i64(n, negative) {
                Some(v) => Ok((sloc, Tok::IntegerLit(v))),
                None => Err(Error::Lex(
                    sloc,
                    format!("integer literal out of range: {}{}", first_char, digits),
                )),
            };
        }

        state.buf.clear();
        state.buf.push(first_char);

        // Read the rest of the number
        while let Some(c) = self.peek_char() {
            if c.is_ascii_digit() || c == '.' || c == '_' {
                self.read_char();
                state.buf.push(c);
            } else if c == 'e' || c == 'E' {
                // Scientific notation: read e/E and optional +/-
                self.read_char();
                state.buf.push(c);
                if let Some(next_c) = self.peek_char() {
                    if next_c == '+' || next_c == '-' {
                        self.read_char();
                        state.buf.push(next_c);
                    }
                }
            } else {
                break;
            }
        }

        let num_str = state.buf.as_str();
        // Signed literals (`+10`, `-7`) are Integers, never Naturals
        let is_integral =
            !num_str.contains('.') && !num_str.contains('e') && !num_str.contains('E');

        // Try to parse as Natural first (no sign, no decimal)
        if !signed && is_integral {
            if let Ok(n) = num_str.parse::<u64>() {
                return Ok((sloc, Tok::NaturalLit(n)));
            }
        }

        // Try to parse as Integer
        if is_integral {
            if let Ok(n) = num_str.parse::<i64>() {
                return Ok((sloc, Tok::IntegerLit(n)));
            }
        }

        // An integral literal that overflowed is an error, NOT a Double: the
        // fallback silently changed the literal's type (`+2^1024` became
        // `+Infinity : Double`). dhallx uses fixed-width integers, so the
        // honest answer is to say so.
        if is_integral {
            return Err(Error::Lex(
                sloc,
                format!(
                    "integer literal out of range for {}: {}",
                    if signed { "i64" } else { "u64" },
                    num_str
                ),
            ));
        }

        // Try to parse as Double
        if let Ok(n) = num_str.parse::<f64>() {
            return Ok((sloc, Tok::DoubleLit(n)));
        }

        Err(Error::Lex(
            sloc,
            format!("invalid number literal: {}", num_str),
        ))
    }

    // Read a chunk of a string literal. Returns:
    // - Ok(Some(tok)) if we hit the end of the string or an interpolation
    // - Ok(None) if we need to continue reading (shouldn't happen with current design)
    // - Err on unterminated string or invalid escape
    fn read_string_chunk(
        &mut self,
        state: &mut State,
        sloc: SLoc,
        multiline: bool,
    ) -> Result<(SLoc, Tok), Error> {
        state.buf.clear();
        loop {
            let c = match self.read_char() {
                Some((c, _)) => c,
                None => return Err(Error::Lex(sloc, "unterminated string literal".to_owned())),
            };

            // `end-of-line = %x0A / %x0D.0A`: fold CRLF so the indentation
            // stripper sees plain `\n` line breaks
            if multiline && c == '\r' && self.peek_char() == Some('\n') {
                self.read_char();
                state.buf.push('\n');
                continue;
            }

            // Check for end of string
            if !multiline && c == '"' {
                state.in_string = false;
                let res = state.get_buf(); // Uses string pooling
                return Ok((sloc, Tok::StrLit(res)));
            }
            if multiline && c == '\'' && self.peek_char() == Some('\'') {
                self.read_char(); // consume second '\''
                                  // `'''` escapes a literal `''`; `''${` escapes a literal `${`
                                  // (otherwise `''` terminates the string)
                match self.peek_char() {
                    Some('\'') => {
                        self.read_char();
                        state.buf.push_str("''");
                        continue;
                    }
                    Some('$') if self.data.get(self.pos + 1).cloned() == Some(b'{') => {
                        self.read_char(); // '$'
                        self.read_char(); // '{'
                        state.buf.push_str("${");
                        continue;
                    }
                    _ => {}
                }
                state.in_string = false;
                let res = state.get_buf(); // Uses string pooling
                return Ok((sloc, Tok::StrLitMl(res)));
            }

            // Check for interpolation start
            if c == '$' && self.peek_char() == Some('{') {
                self.read_char(); // consume '{'
                state.interpolation_depth += 1;
                // Suspend the string we were reading; its `}` resumes it
                state.suspended_strings.push(state.string_multiline);
                state.interp_brace_depths.push(0); // fresh brace counter at this level
                state.in_string = false; // Exit string mode for the expression
                                         // Push InterpolationStart, then the string chunk before it (if non-empty)
                state
                    .tokqueue
                    .push_front((sloc.clone(), Tok::InterpolationStart));
                if !state.buf.is_empty() {
                    let res = state.get_buf(); // Uses string pooling
                    let tok = if multiline {
                        Tok::StrLitMl(res)
                    } else {
                        Tok::StrLit(res)
                    };
                    state.tokqueue.push_front((sloc.clone(), tok));
                }
                // Return the first token (string chunk or InterpolationStart)
                return Ok(state.tokqueue.pop_front().unwrap());
            }

            // Handle escapes (only in double-quoted strings)
            if !multiline && c == '\\' {
                let escaped = match self.read_char() {
                    Some(('\\', _)) => '\\',
                    Some(('\n', _)) => '\n',
                    Some(('\t', _)) => '\t',
                    Some(('"', _)) => '"',
                    Some(('n', _)) => '\n',
                    Some(('r', _)) => '\r',
                    Some(('t', _)) => '\t',
                    Some(('b', _)) => '\u{8}',
                    Some(('f', _)) => '\u{c}',
                    Some(('$', _)) => '$',
                    Some(('/', _)) => '/',
                    // \uXXXX (exactly 4 hex digits) or \u{...} (1-6
                    // significant hex digits, any number of leading zeros)
                    Some(('u', _)) => {
                        let braced = self.data.get(self.pos).cloned() == Some(b'{');
                        if braced {
                            self.read_char(); // consume '{'
                        }
                        let mut value: u32 = 0;
                        let mut significant = 0usize;
                        loop {
                            let c = match self.read_char() {
                                Some((c, _)) => c,
                                None => return Err(Error::EndOfFile(sloc)),
                            };
                            if braced && c == '}' {
                                break;
                            }
                            let digit = match c.to_digit(RADIX_HEX) {
                                Some(d) => d,
                                None => {
                                    return Err(Error::Lex(
                                        sloc.clone(),
                                        "invalid unicode escape".to_string(),
                                    ))
                                }
                            };
                            // in the braced form leading zeros are padding
                            if braced && significant == 0 && digit == 0 {
                                continue;
                            }
                            significant += 1;
                            if significant > UNICODE_ESCAPE_MAX_HEX_DIGITS {
                                return Err(Error::Lex(
                                    sloc.clone(),
                                    format!(
                                        "unicode escape needs at most {} hex digits",
                                        UNICODE_ESCAPE_MAX_HEX_DIGITS
                                    ),
                                ));
                            }
                            value = value * RADIX_HEX + digit;
                            if !braced && significant == UNICODE_ESCAPE_HEX_DIGITS {
                                break;
                            }
                        }
                        if !braced && significant != UNICODE_ESCAPE_HEX_DIGITS {
                            return Err(Error::Lex(
                                sloc.clone(),
                                format!(
                                    "unicode escape needs {} hex digits",
                                    UNICODE_ESCAPE_HEX_DIGITS
                                ),
                            ));
                        }
                        match char::from_u32(value) {
                            Some(c)
                                if value <= MAX_CODEPOINT && !SURROGATE_RANGE.contains(&value) =>
                            {
                                c
                            }
                            _ => {
                                return Err(Error::Lex(
                                    sloc.clone(),
                                    format!("invalid codepoint {:X}", value),
                                ))
                            }
                        }
                    }
                    Some((c, _)) => {
                        return Err(Error::Lex(
                            sloc,
                            format!("invalid string escape character: {:?}", c),
                        ))
                    }
                    None => return Err(Error::EndOfFile(sloc)),
                };
                state.buf.push(escaped);
                continue;
            }

            state.buf.push(c);
        }
    }

    fn next(&mut self, state: &mut State) -> Result<(SLoc, Tok), Error> {
        // If we're in the middle of a string, continue parsing it
        if state.in_string {
            let sloc = self.sloc.clone();
            return self.read_string_chunk(state, sloc, state.string_multiline);
        }

        self.skip_whitespace();
        let sloc = self.sloc.clone();
        if self.pos >= self.data.len() {
            return Ok((sloc, Tok::EndOfFile));
        }

        let c = match self.read_char() {
            Some((c, _)) => c,
            None => return Ok((sloc, Tok::EndOfFile)),
        };

        // Handle Unicode operators first
        match c {
            // Unicode operators
            'λ' => Ok((sloc, Tok::Lambda)),
            '→' => Ok((sloc, Tok::Arrow)),
            '∀' => Ok((sloc, Tok::Forall)),
            '∧' => Ok((sloc, Tok::Combine)),
            '≡' => Ok((sloc, Tok::Equiv)),
            '⩓' => Ok((sloc, Tok::CombineTypes)),
            '⫽' => Ok((sloc, Tok::Prefer)), // record prefer (list append is `#`)

            // ASCII single-character tokens
            '{' => {
                if let Some(brace_depth) = state.interp_brace_depths.last_mut() {
                    *brace_depth += 1;
                }
                Ok((sloc, Tok::LBrace))
            }
            '}' => {
                if state.interpolation_depth > 0 {
                    let brace_depth = state.interp_brace_depths.last_mut().unwrap();
                    if *brace_depth > 0 {
                        // Closing a `{` opened inside the interpolation
                        *brace_depth -= 1;
                        Ok((sloc, Tok::RBrace))
                    } else {
                        state.interpolation_depth -= 1;
                        state.interp_brace_depths.pop();
                        // Resume the string that contained this `${...}`
                        if let Some(multiline) = state.suspended_strings.pop() {
                            state.in_string = true;
                            state.string_multiline = multiline;
                        }
                        Ok((sloc, Tok::InterpolationEnd))
                    }
                } else {
                    Ok((sloc, Tok::RBrace))
                }
            }
            '(' => Ok((sloc, Tok::LParen)),
            ')' => Ok((sloc, Tok::RParen)),
            '[' => Ok((sloc, Tok::LBracket)),
            ']' => Ok((sloc, Tok::RBracket)),
            ',' => Ok((sloc, Tok::Comma)),
            ';' => Ok((sloc, Tok::SemiColon)),
            '.' => match self.data.get(self.pos).cloned() {
                // `./x` — relative path import
                Some(b'/') => {
                    self.read_char(); // consume the '/'
                    self.read_import_path(state, sloc, "./", false)
                }
                // `../x` — parent path import
                Some(b'.') => {
                    self.read_char(); // consume the second '.'
                    if self.data.get(self.pos).cloned() == Some(b'/') {
                        self.read_char(); // consume the '/'
                        self.read_import_path(state, sloc, "../", false)
                    } else {
                        Err(Error::Lex(
                            sloc,
                            "'..' is only valid as part of an import path (`../`)".to_string(),
                        ))
                    }
                }
                _ => Ok((sloc, Tok::Dot)),
            },
            '@' => Ok((sloc, Tok::At)),
            '\\' => Ok((sloc, Tok::Backslash)),
            '?' => Ok((sloc, Tok::ImportAlt)),
            '~' => {
                if self.data.get(self.pos).cloned() == Some(b'/') {
                    // `~/x` — home path import
                    self.read_char(); // consume the '/'
                    self.read_import_path(state, sloc, "~/", false)
                } else {
                    Err(Error::Lex(
                        sloc,
                        "'~' is only valid as part of an import path (`~/`)".to_string(),
                    ))
                }
            }
            '`' => {
                // Backticked identifier: read until next backtick
                state.buf.clear();
                loop {
                    match self.read_char() {
                        Some((c, _)) => {
                            if c == '`' {
                                let id = state.get_buf();
                                return Ok((sloc, Tok::Id(id)));
                            }
                            state.buf.push(c);
                        }
                        None => {
                            return Err(Error::Lex(
                                sloc,
                                "unterminated backtick identifier".to_owned(),
                            ))
                        }
                    }
                }
            }

            // Multi-character tokens
            ':' => {
                if self.data.get(self.pos).cloned() == Some(b':') {
                    self.read_char(); // consume the second ':'
                    Ok((sloc, Tok::DoubleColon))
                } else {
                    Ok((sloc, Tok::Colon))
                }
            }

            '+' => match self.data.get(self.pos).cloned() {
                Some(b'+') => {
                    self.read_char();
                    Ok((sloc, Tok::Concat))
                }
                // `+10` / `+Infinity`: explicit positive numeric literal
                Some(c) if c.is_ascii_digit() => self.read_number(state, sloc, '+'),
                _ if self.data[self.pos..].starts_with(INFINITY) => {
                    self.skip(INFINITY.len());
                    Ok((sloc, Tok::DoubleLit(f64::INFINITY)))
                }
                _ => Ok((sloc, Tok::Plus)),
            },

            '-' => match self.data.get(self.pos).cloned() {
                Some(b'>') => {
                    self.read_char();
                    Ok((sloc, Tok::Arrow))
                }
                // `-7`: negative numeric literal
                Some(c) if c.is_ascii_digit() => self.read_number(state, sloc, '-'),
                _ if self.data[self.pos..].starts_with(INFINITY) => {
                    self.skip(INFINITY.len());
                    Ok((sloc, Tok::DoubleLit(f64::NEG_INFINITY)))
                }
                _ => Ok((sloc, Tok::Minus)),
            },

            '*' => Ok((sloc, Tok::Multiply)),

            '/' => match self.data.get(self.pos).cloned() {
                // `//\\` is combine-types, `//` is prefer
                Some(b'/')
                    if self.data.get(self.pos + 1).cloned() == Some(b'\\')
                        && self.data.get(self.pos + 2).cloned() == Some(b'\\') =>
                {
                    self.skip(3);
                    Ok((sloc, Tok::CombineTypes))
                }
                Some(b'/') => {
                    self.read_char();
                    Ok((sloc, Tok::Prefer))
                }
                // `/\` is combine (record merge)
                Some(b'\\') => {
                    self.read_char();
                    Ok((sloc, Tok::Combine))
                }
                // `/x.dhall` — absolute path import, but only where an
                // expression can start (after an expression-ending token,
                // `/` is the divide operator)
                Some(c)
                    if (c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.' | b'"'))
                        && !state.prev.as_ref().is_some_and(tok_ends_expr) =>
                {
                    self.read_import_path(state, sloc, "/", false)
                }
                _ => Ok((sloc, Tok::Divide)),
            },

            '%' => Ok((sloc, Tok::Modulo)),

            '=' => match self.data.get(self.pos).cloned() {
                Some(b'=') => {
                    self.read_char();
                    // ASCII `===` is the equivalence operator `≡`
                    if self.data.get(self.pos).cloned() == Some(b'=') {
                        self.read_char();
                        Ok((sloc, Tok::Equiv))
                    } else {
                        Ok((sloc, Tok::Equal))
                    }
                }
                _ => Ok((sloc, Tok::Assign)),
            },

            '!' => match self.data.get(self.pos).cloned() {
                Some(b'=') => {
                    self.read_char();
                    Ok((sloc, Tok::NotEqual))
                }
                _ => Ok((sloc, Tok::LogicalNot)),
            },

            '<' => match self.data.get(self.pos).cloned() {
                Some(b'=') => {
                    self.read_char();
                    Ok((sloc, Tok::LessOrEqual))
                }
                _ => Ok((sloc, Tok::Less)),
            },

            '>' => match self.data.get(self.pos).cloned() {
                Some(b'=') => {
                    self.read_char();
                    Ok((sloc, Tok::GreaterOrEqual))
                }
                _ => Ok((sloc, Tok::Greater)),
            },

            '&' => match self.data.get(self.pos).cloned() {
                Some(b'&') => {
                    self.read_char();
                    Ok((sloc, Tok::LogicalAnd))
                }
                _ => Ok((sloc, Tok::Combine)), // Single & is ASCII for ∧ (combine)
            },

            '|' => match self.data.get(self.pos).cloned() {
                Some(b'|') => {
                    self.read_char();
                    Ok((sloc, Tok::LogicalOr))
                }
                _ => Ok((sloc, Tok::VBar)), // Single | is the union-type separator
            },

            '#' => {
                // HACK: the preprocessor is a superset extension that
                // collides with Dhall's list-append operator — `whsp`
                // includes end-of-line, so `#` may legally start a line.
                // A leading `#` is only a directive when a known directive
                // name (or a line-1 `#!` shebang) follows; everything else
                // is list append.
                if sloc.col == 1 && self.at_directive(state.prev.is_none()) {
                    if self.data.get(self.pos).cloned() == Some(b'!') {
                        // Skip the rest of the shebang line
                        while let Some((c, _)) = self.read_char() {
                            if c == '\n' {
                                self.sloc.line += 1;
                                self.sloc.col = 1;
                                break;
                            }
                        }
                        return self.next(state);
                    }
                    Ok((sloc, Tok::StartOfDirective))
                } else {
                    Ok((sloc, Tok::ListAppend))
                }
            }

            // String literals
            '"' => {
                state.in_string = true;
                state.string_multiline = false;
                self.read_string_chunk(state, sloc, false)
            }

            // Multiline string literals (Dhall uses single quotes: ''...'')
            '\'' => {
                // Check if this is a double single quote (multiline string start/end)
                if self.data.get(self.pos).cloned() == Some(b'\'') {
                    self.read_char(); // consume the second '
                    state.in_string = true;
                    state.string_multiline = true;
                    self.read_string_chunk(state, sloc, true)
                } else {
                    // Single quote not part of multiline string - error for now
                    // (Dhall doesn't have single-quoted strings, only multiline with '')
                    Err(Error::Lex(
                        sloc,
                        "single quote must be part of multiline string ('')".to_owned(),
                    ))
                }
            }

            // Digits - start of a number
            c if c.is_ascii_digit() => {
                // `0x"..."` bytes literal
                if c == '0'
                    && self.data.get(self.pos).cloned() == Some(b'x')
                    && self.data.get(self.pos + 1).cloned() == Some(b'"')
                {
                    self.read_char(); // 'x'
                    self.read_char(); // '"'
                    state.buf.clear();
                    loop {
                        match self.read_char() {
                            Some(('"', _)) => break,
                            Some((c, _)) if c.is_ascii_hexdigit() => state.buf.push(c),
                            Some((c, _)) => {
                                return Err(Error::Lex(
                                    sloc.clone(),
                                    format!("invalid hex digit in bytes literal: {:?}", c),
                                ))
                            }
                            None => return Err(Error::EndOfFile(sloc.clone())),
                        }
                    }
                    if !state.buf.len().is_multiple_of(2) {
                        return Err(Error::Lex(
                            sloc.clone(),
                            "bytes literal needs an even number of hex digits".to_string(),
                        ));
                    }
                    return Ok((sloc, Tok::BytesLit(state.get_buf())));
                }
                self.read_number(state, sloc, c)
            }

            // Letters and underscore - start of an identifier
            c if c.is_alphabetic() || c == '_' => self.read_identifier(state, sloc, c),

            _ => Err(Error::Lex(sloc, format!("unexpected character: {:?}", c))),
        }
    }

    /// Recognize import keywords after an identifier was read: `missing`,
    /// `env:VAR`, `http://…`/`https://…`, `sha256:<hex>`. Returns `None`
    /// (identifier stays a plain `Tok::Id`) when the following characters do
    /// not match the import syntax.
    fn read_import_keyword(&mut self, state: &mut State, sloc: SLoc) -> Result<Option<Tok>, Error> {
        /// Read a run of identifier chars into a fresh buffer
        fn read_name(lexer: &mut File, state: &mut State, pred: impl Fn(char) -> bool) -> Rc<str> {
            state.buf.clear();
            while let Some(c) = lexer.peek_char() {
                if pred(c) {
                    lexer.read_char();
                    state.buf.push(c);
                } else {
                    break;
                }
            }
            state.get_buf()
        }
        match state.buf.as_str() {
            // `missing` is only the keyword when no label char follows, so
            // `missing/` stays a variable
            "missing" if !matches!(self.peek_char(), Some(c) if is_label_char(c)) => {
                Ok(Some(Tok::Missing))
            }
            "env" if self.peek_char() == Some(':') => {
                let (save_pos, save_col) = (self.pos, self.sloc.col);
                self.read_char(); // ':'
                                  // whitespace between `env:` and the variable name is allowed
                while matches!(self.peek_char(), Some(' ') | Some('\t')) {
                    self.read_char();
                }
                // `env:"…"` is the POSIX form: any printable character
                // except `=` and NUL, with its own escape set
                if self.peek_char() == Some('"') {
                    self.read_char(); // opening quote
                    state.buf.clear();
                    loop {
                        let c = match self.read_char() {
                            Some((c, _)) => c,
                            None => return Err(Error::EndOfFile(sloc)),
                        };
                        if c == '"' {
                            break;
                        }
                        if c == '=' || c == '\0' {
                            return Err(Error::Lex(
                                sloc,
                                format!("invalid character in environment variable name: {:?}", c),
                            ));
                        }
                        if c == '\\' {
                            let escaped = match self.read_char() {
                                Some(('"', _)) => '"',
                                Some(('\\', _)) => '\\',
                                Some(('a', _)) => '\u{7}',
                                Some(('b', _)) => '\u{8}',
                                Some(('f', _)) => '\u{c}',
                                Some(('n', _)) => '\n',
                                Some(('r', _)) => '\r',
                                Some(('t', _)) => '\t',
                                Some(('v', _)) => '\u{b}',
                                Some((c, _)) => {
                                    return Err(Error::Lex(
                                        sloc,
                                        format!(
                                            "invalid escape in environment variable name: {:?}",
                                            c
                                        ),
                                    ))
                                }
                                None => return Err(Error::EndOfFile(sloc)),
                            };
                            state.buf.push(escaped);
                            continue;
                        }
                        state.buf.push(c);
                    }
                    if state.buf.is_empty() {
                        return Err(Error::Lex(
                            sloc,
                            "environment variable name must not be empty".to_string(),
                        ));
                    }
                    return Ok(Some(Tok::EnvImport(state.get_buf())));
                }
                if matches!(self.peek_char(), Some(c) if c.is_alphanumeric() || c == '_') {
                    let name = read_name(self, state, |c| c.is_alphanumeric() || c == '_');
                    Ok(Some(Tok::EnvImport(name)))
                } else {
                    self.pos = save_pos;
                    self.sloc.col = save_col;
                    Ok(None)
                }
            }
            "http" | "https" if self.data[self.pos..].starts_with(b"://") => {
                let prefix = if state.buf.as_str() == "https" {
                    "https://"
                } else {
                    "http://"
                };
                self.skip(b"://".len());
                let (_, tok) = self.read_import_path(state, sloc, prefix, true)?;
                Ok(Some(tok))
            }
            "sha256" if self.peek_char() == Some(':') => {
                let (save_pos, save_col) = (self.pos, self.sloc.col);
                self.read_char(); // ':'
                if matches!(self.peek_char(), Some(c) if c.is_ascii_hexdigit()) {
                    let hash = read_name(self, state, |c| c.is_ascii_hexdigit());
                    Ok(Some(Tok::ImportHash(hash)))
                } else {
                    self.pos = save_pos;
                    self.sloc.col = save_col;
                    Ok(None)
                }
            }
            // `text:./x.txt` — dhallx extension: a remote-scheme import whose
            // `text:` scheme reads the path as raw Text. The path after the
            // scheme uses the local-path character set (so `text:~/x`,
            // `text:/abs`, `text:../x` all lex); it is reclassified as a
            // remote import so the parser/resolver treat it as a URL.
            "text" if self.peek_char() == Some(':') => {
                self.read_char(); // ':'
                let (_, tok) = self.read_import_path(state, sloc, "text:", false)?;
                match tok {
                    Tok::ImportPath(p) => Ok(Some(Tok::RemoteImport(p))),
                    _ => unreachable!("local path charset never yields a remote token"),
                }
            }
            _ => Ok(None),
        }
    }

    /// Lex a full import path starting with `prefix` (`./`, `../`, `/`, `~/`,
    /// `http://`, `https://`). Local segments are separated by `/`; a segment
    /// may be a quoted string (`"file with spaces.txt"`, escapes `\"` and
    /// `\\`). `remote` paths are URLs and take the `http-raw` character set.
    fn read_import_path(
        &mut self,
        state: &mut State,
        sloc: SLoc,
        prefix: &str,
        remote: bool,
    ) -> Result<(SLoc, Tok), Error> {
        state.buf.clear();
        state.buf.push_str(prefix);
        if remote {
            // `http-raw = scheme "://" authority path-abempty [ "?" query ]`.
            // Accepting the union of the authority/path/query character sets
            // is a superset of the standard, which additionally validates the
            // authority shape (userinfo, IP-literal, port). What must stop the
            // URL is a character with meaning in Dhall: `#` (list append),
            // `(`, `)`, `,`, `"` and whitespace.
            let mut in_brackets = false;
            while let Some(c) = self.peek_char() {
                // `[`/`]` only delimit an `IP-literal` in the authority, so a
                // stray `]` still closes a surrounding list
                let keep = match c {
                    '[' if !in_brackets => {
                        in_brackets = true;
                        true
                    }
                    ']' if in_brackets => {
                        in_brackets = false;
                        true
                    }
                    '[' | ']' => false,
                    c => is_url_char(c),
                };
                if !keep {
                    break;
                }
                self.read_char();
                state.buf.push(c);
            }
            return Ok((sloc, Self::import_path_tok(state.get_buf())));
        }
        loop {
            match self.peek_char() {
                Some('/') => {
                    self.read_char();
                    state.buf.push('/');
                }
                Some('"') => {
                    self.read_char(); // opening quote
                    loop {
                        match self.read_char() {
                            Some(('"', _)) => break,
                            Some(('\\', _)) => match self.read_char() {
                                Some((c, _)) => state.buf.push(c),
                                None => return Err(Error::EndOfFile(sloc)),
                            },
                            Some((c, _)) => state.buf.push(c),
                            None => return Err(Error::EndOfFile(sloc)),
                        }
                    }
                }
                // `~` is an unreserved path char and lets `text:~/x` lex
                Some(c) if c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '~') => {
                    self.read_char();
                    state.buf.push(c);
                }
                _ => break,
            }
        }
        let path = state.get_buf();
        Ok((sloc, Self::import_path_tok(path)))
    }

    /// Classify a lexed import path: remote URLs get their own token.
    fn import_path_tok(path: Rc<str>) -> Tok {
        if path.starts_with("http://") || path.starts_with("https://") {
            Tok::RemoteImport(path)
        } else {
            Tok::ImportPath(path)
        }
    }

    // Parse everything after the `<` in `#include <...>`
    fn system_include_path(&mut self, state: &mut State) -> Result<Rc<str>, Error> {
        state.buf.clear();
        while let Some((c, _)) = self.read_char() {
            if c == '>' {
                return Ok(state.get_buf());
            }
            state.buf.push(c);
        }
        Err(Error::Lex(
            self.sloc.clone(),
            "expected a path ending in '>'".to_owned(),
        ))
    }
}

impl Lexer {
    pub fn new(path: &str, data: Vec<u8>) -> Self {
        Self {
            state: State {
                string_pool: HashSet::new(),
                macros: vec![HashMap::new()],
                buf: String::with_capacity(128),
                tokqueue: VecDeque::new(),
                in_string: false,
                string_multiline: false,
                interpolation_depth: 0,
                suspended_strings: Vec::new(),
                interp_brace_depths: Vec::new(),
                prev: None,
            },
            files: vec![File {
                sloc: SLoc::new(path, 1, 1),
                data,
                pos: 0,
                comments: Vec::new(),
            }],
            peeked: None,
            expand: true,
            ifdef_stack: vec![],
            include_paths: vec![],
        }
    }

    /// Retained for `ast.rs`'s call site. The lexer no longer needs the
    /// builtin registry: `/` always continues a label, so `Natural/fold` and
    /// a user's `a/b` lex the same way.
    pub fn with_context(self, _ctx: &crate::Context) -> Self {
        self
    }

    /// All comments skipped while lexing (every file, `#include`s included),
    /// sorted by byte offset. Consumed by `dhall --format`.
    pub fn comments(&self) -> Vec<Comment> {
        let mut all: Vec<Comment> = self
            .files
            .iter()
            .flat_map(|f| f.comments.iter().cloned())
            .collect();
        all.sort_by_key(|c| c.offset);
        all
    }

    pub fn def(&mut self, sloc: SLoc, name: &str, value: &[Tok]) {
        let d = Macro {
            sloc: sloc.clone(),
            parameters: vec![],
            value: value.iter().map(|t| (sloc.clone(), t.clone())).collect(),
            disabled: false,
        };
        let name = self.state.pool(name);
        self.state.macros.last_mut().unwrap().insert(name, d);
    }

    pub fn peek(&mut self) -> Result<(SLoc, Tok), Error> {
        if let Some(res) = &self.peeked {
            return Ok(res.clone());
        }
        let res = self.next()?;
        self.peeked = Some(res.clone());
        Ok(res)
    }

    pub fn unread(&mut self, tok: (SLoc, Tok)) {
        assert!(self.peeked.is_none());
        self.peeked = Some(tok);
    }

    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Result<(SLoc, Tok), Error> {
        // A loop, not recursion: a `#define M0 M1 …` chain of 50k macros
        // would otherwise overflow the stack
        loop {
            if let Some((sloc, tok)) = self.peeked.take() {
                return Ok((sloc, tok));
            }

            let (sloc, tok) = if let Some((sloc, tok)) = self.state.tokqueue.pop_front() {
                (sloc, tok)
            } else {
                if self.files.is_empty() {
                    return Ok((SLoc::unknown(), Tok::EndOfFile));
                }
                self.files.last_mut().unwrap().next(&mut self.state)?
            };

            if !matches!(
                tok,
                Tok::SkipMe | Tok::StartOfDirective | Tok::EndOfMacro | Tok::EndOfFile
            ) {
                self.state.prev = Some(tok.clone());
            }

            match tok {
                Tok::SkipMe => continue,
                Tok::StartOfDirective if self.expand => {
                    self.expand = false;
                    self.directive()?;
                    self.expand = true;
                    continue;
                }
                Tok::EndOfFile if self.files.len() > 1 => {
                    assert!(self.expand);
                    self.files.pop();
                    continue;
                }
                Tok::EndOfMacro => {
                    assert!(self.expand);
                    self.state.macros.pop();
                    continue;
                }
                Tok::Id(id) if let Some(m) = self.state.get_macro(id.as_ref()).cloned() => {
                    if !self.expand {
                        return Ok((sloc, Tok::Id(id)));
                    }

                    if !m.parameters.is_empty() && self.expand_function_macro(id.clone(), &m)? {
                        continue;
                    }

                    let mut disabled = HashMap::new();
                    disabled.insert(id, Macro::disabled());
                    self.state.macros.push(disabled);
                    self.state.tokqueue.push_front((m.sloc, Tok::EndOfMacro));
                    for (sloc, tok) in m.value.into_iter().rev() {
                        self.state.tokqueue.push_front((sloc, tok));
                    }
                    continue;
                }
                tok => return Ok((sloc, tok)),
            }
        }
    }

    pub fn expect_id(&mut self, errmsg: &str) -> Result<(SLoc, Rc<str>), Error> {
        match self.next()? {
            (sloc, Tok::Id(id)) => Ok((sloc, id)),
            (sloc, tok) => Err(Error::Lex(sloc, format!("{}, found: '{}'", errmsg, tok))),
        }
    }

    pub fn expect_tok(&mut self, expected: Tok, errmsg: &'static str) -> Result<SLoc, Error> {
        let (sloc, t) = self.next()?;
        if t != expected {
            return Err(Error::Unexpected(sloc, t, errmsg));
        }
        Ok(sloc)
    }

    pub fn consume_if_next(&mut self, t: Tok) -> Result<bool, Error> {
        if self.peek()?.1 == t {
            self.peeked.take();
            return Ok(true);
        }
        Ok(false)
    }

    fn directive(&mut self) -> Result<(), Error> {
        // A directive should never be expanded while expanding!
        assert!(self.peeked.is_none() && self.state.tokqueue.is_empty());
        assert!(self.state.macros.len() == 1 && !self.expand);
        let (sloc, dir) = self.next()?;

        if dir.eq_to_str("define") {
            let (sloc, name) = self.expect_id("expected macro name")?;
            let mut parameters = vec![];
            if self.peek()?.1 == Tok::LParen {
                self.peeked.take();
                loop {
                    let (sloc, name) = self.expect_id("expected macro parameter name")?;
                    parameters.push(name);
                    match self.next()?.1 {
                        Tok::Comma => continue,
                        Tok::RParen => break,
                        tok => {
                            return Err(Error::Lex(
                                sloc,
                                format!("expected ',' or ')', found: {}", tok),
                            ))
                        }
                    }
                }
            }

            let mut value: Vec<(SLoc, Tok)> = vec![];
            let mut cline = sloc.line;
            loop {
                let (nsloc, tok) = self.next()?;
                if tok == Tok::Backslash {
                    cline += 1;
                    continue;
                }
                if nsloc.line != cline || tok == Tok::EndOfFile {
                    // Push into tokqueue for possible expansion.
                    // Remember that expansion is disabled here.
                    self.state.tokqueue.push_front((nsloc, tok));
                    break;
                }
                value.push((nsloc, tok));
            }

            self.state.macros.last_mut().unwrap().insert(
                name,
                Macro {
                    sloc,
                    parameters,
                    value,
                    disabled: false,
                },
            );
            return Ok(());
        }

        if dir.eq_to_str("include") {
            let s = match self.next()? {
                (_, Tok::StrLit(s)) => s,
                (_, Tok::Less) => self
                    .files
                    .last_mut()
                    .unwrap()
                    .system_include_path(&mut self.state)?,
                (sloc, tok) => {
                    return Err(Error::Lex(
                        sloc,
                        format!(
                            "expected a string after the include directive, got: {}",
                            tok
                        ),
                    ))
                }
            };

            #[cfg(feature = "std")]
            {
                for dir in self.include_paths.iter() {
                    // Path::join handles absolute include paths correctly
                    let filepath = std::path::Path::new(dir).join(s.as_ref());
                    if filepath.exists() {
                        let data = std::fs::read_to_string(&filepath)
                            .map_err(|e| Error::IO(sloc.clone(), e.to_string()))?;
                        let label = filepath.to_string_lossy().into_owned();
                        self.files.push(File {
                            sloc: SLoc::new(&label, 1, 1),
                            data: data.into_bytes(),
                            pos: 0,
                            comments: Vec::new(),
                        });
                        return Ok(());
                    }
                }

                return Err(Error::Lex(
                    sloc,
                    alloc::format!("included file not found: {:?}", s.as_ref()),
                ));
            }

            #[cfg(not(feature = "std"))]
            {
                let _ = s;
                return Err(Error::Lex(
                    sloc,
                    "#include requires the std feature (no filesystem in no_std)".to_string(),
                ));
            }
        }

        if dir.eq_to_str("ifdef") {
            let (_, id) = self.expect_id("expected a identifier after '#ifdef'")?;
            let defined = self.state.macros[0].contains_key(id.as_ref());
            return self.directive_cond(defined);
        }

        if dir.eq_to_str("if") {
            // Don't expand macros in #if conditions - directives are processed with expand=false
            match self.next()?.1 {
                Tok::NaturalLit(0) | Tok::IntegerLit(0) => {
                    return self.directive_cond(false);
                }
                Tok::NaturalLit(_) | Tok::IntegerLit(_) | Tok::DoubleLit(_) => {
                    return self.directive_cond(true);
                }
                _ => {
                    return Err(Error::Lex(
                        sloc,
                        "#if expects a numeric literal argument".to_string(),
                    ))
                }
            }
        }

        if dir.eq_to_str("ifndef") {
            let (_, id) = self.expect_id("expected a identifier after '#if<n>def'")?;
            let defined = self.state.macros[0].contains_key(id.as_ref());
            return self.directive_cond(!defined);
        }

        if dir.eq_to_str("endif") {
            self.ifdef_stack.pop();
            return Ok(());
        }

        if dir.eq_to_str("else") {
            if self.ifdef_stack.pop().is_none() {
                return Err(Error::Lex(sloc, "#else without a matching #if".to_string()));
            }
            self.directive_cond(false)?;
            return Ok(());
        }

        if dir.eq_to_str("undef") {
            assert!(self.state.macros.len() == 1);
            let (_, id) = self.expect_id("expected a identifier after '#undef'")?;
            self.state.macros[0].remove(&id);
            return Ok(());
        }

        Err(Error::Lex(
            sloc,
            format!("unknown preprocessor directive: {}", dir),
        ))
    }

    fn directive_cond(&mut self, enabled: bool) -> Result<(), Error> {
        assert!(!self.expand && self.state.macros.len() == 1);
        let prev_depth = self.ifdef_stack.len();
        self.ifdef_stack.push(enabled);
        if !enabled {
            while self.ifdef_stack.len() != prev_depth {
                let (_, tok) = self.next()?;
                if tok != Tok::StartOfDirective {
                    continue;
                }
                let (_, dir) = self.next()?;
                if dir.eq_to_str("ifdef") || dir.eq_to_str("ifndef") || dir.eq_to_str("if") {
                    self.ifdef_stack.push(true);
                } else if dir.eq_to_str("else") && self.ifdef_stack.len() == prev_depth + 1 {
                    self.ifdef_stack.pop();
                    self.ifdef_stack.push(true);
                    return Ok(());
                } else if dir.eq_to_str("endif") {
                    self.ifdef_stack.pop();
                }
            }
            return Ok(());
        }
        Ok(())
    }

    fn expand_function_macro(&mut self, mname: Rc<str>, m: &Macro) -> Result<bool, Error> {
        assert!(self.peeked.is_none() && self.expand);
        self.expand = false;
        let (sloc, tok) = self.next()?;
        self.expand = true;
        if tok != Tok::LParen {
            // This should work even if the consumed token is a macro because it
            // was consumed with expansion disabled and tokqueue tokens will be
            // expanded. This is not true for peeked tokens!
            self.state.tokqueue.push_front((sloc, tok));
            return Ok(false);
        }

        let mut parens = 0;
        let mut arguments: Vec<Vec<(SLoc, Tok)>> = vec![vec![]];
        loop {
            let (sloc, tok) = self.next()?;
            if parens == 0 && tok == Tok::RParen {
                self.peeked.take();
                break;
            }
            if parens == 0 && tok == Tok::Comma {
                arguments.push(Vec::new());
                continue;
            }
            if tok == Tok::LParen {
                parens += 1;
            }
            if tok == Tok::RParen {
                parens -= 1;
            }
            arguments.last_mut().unwrap().push((sloc, tok));
        }

        if m.parameters.len() != arguments.len() {
            return Err(Error::Lex(
                sloc,
                "macro called with bad number of arguments".to_owned(),
            ));
        }

        let mut disabled = HashMap::new();
        disabled.insert(mname, Macro::disabled());
        for p in m.parameters.iter() {
            disabled.insert(p.clone(), Macro::disabled());
        }
        self.state.macros.push(disabled);

        self.state
            .tokqueue
            .push_front((m.sloc.clone(), Tok::EndOfMacro));
        for (sloc, tok) in m.value.iter().rev() {
            let mut tok = tok.clone();
            for (name, value) in m.parameters.iter().zip(arguments.iter()) {
                if tok.eq_to_str(name.as_ref()) {
                    for (sloc, tok) in value.iter().rev() {
                        self.state.tokqueue.push_front((sloc.clone(), tok.clone()));
                    }
                    tok = Tok::SkipMe;
                    break;
                }
            }
            self.state.tokqueue.push_front((sloc.clone(), tok));
        }

        Ok(true)
    }
}

#[cfg(test)]
mod test {
    use super::*;

    fn lex(input: &str) -> Vec<Tok> {
        let buf = input.as_bytes().to_vec();
        let mut lex = Lexer::new("test.dhall", buf);
        let mut toks = Vec::new();
        loop {
            match lex.next().unwrap() {
                (_, Tok::EndOfFile) => break,
                (_, tok) => toks.push(tok),
            }
        }
        toks
    }

    #[test]
    fn basic_tokens() {
        let toks = lex("let x = 42 in x");
        assert_eq!(toks.len(), 6);
        assert_eq!(toks[0], Tok::Let);
        assert_eq!(toks[1], Tok::Id(Rc::from("x")));
        assert_eq!(toks[2], Tok::Assign);
        assert_eq!(toks[3], Tok::NaturalLit(42));
        assert_eq!(toks[4], Tok::In);
        assert_eq!(toks[5], Tok::Id(Rc::from("x")));
    }

    #[test]
    fn unicode_operators() {
        let toks = lex("λx → x");
        assert_eq!(toks.len(), 4);
        assert_eq!(toks[0], Tok::Lambda);
        assert_eq!(toks[1], Tok::Id(Rc::from("x")));
        assert_eq!(toks[2], Tok::Arrow);
        assert_eq!(toks[3], Tok::Id(Rc::from("x")));
    }

    #[test]
    fn string_literals() {
        let toks = lex("\"hello\"");
        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0], Tok::StrLit(Rc::from("hello")));
    }

    #[test]
    #[allow(clippy::approx_constant)]
    fn number_literals() {
        let toks = lex("42 + 3.14 - 10");
        assert_eq!(toks.len(), 5);
        assert_eq!(toks[0], Tok::NaturalLit(42));
        assert_eq!(toks[1], Tok::Plus);
        assert_eq!(toks[2], Tok::DoubleLit(3.14));
        assert_eq!(toks[3], Tok::Minus);
        assert_eq!(toks[4], Tok::NaturalLit(10));
    }

    #[test]
    fn comments() {
        let toks = lex("42 -- comment\n+ 1");
        assert_eq!(toks.len(), 3);
        assert_eq!(toks[0], Tok::NaturalLit(42));
        assert_eq!(toks[1], Tok::Plus);
        assert_eq!(toks[2], Tok::NaturalLit(1));
    }

    #[test]
    fn keywords() {
        // Type, Kind, Sort are now regular identifiers
        let toks = lex("let in as if then else Type Kind Sort True False");
        assert_eq!(toks.len(), 11);
        assert_eq!(toks[0], Tok::Let);
        assert_eq!(toks[1], Tok::In);
        assert_eq!(toks[2], Tok::As);
        assert_eq!(toks[3], Tok::If);
        assert_eq!(toks[4], Tok::Then);
        assert_eq!(toks[5], Tok::Else);
        assert_eq!(toks[6], Tok::Id(Rc::from("Type")));
        assert_eq!(toks[7], Tok::Id(Rc::from("Kind")));
        assert_eq!(toks[8], Tok::Id(Rc::from("Sort")));
        assert_eq!(toks[9], Tok::BoolLit(true));
        assert_eq!(toks[10], Tok::BoolLit(false));
    }

    #[test]
    fn builtin_types() {
        // Built-in types are now regular identifiers, not keywords
        let toks = lex("Natural Integer Double Text Bool List Optional");
        assert_eq!(toks.len(), 7);
        assert_eq!(toks[0], Tok::Id(Rc::from("Natural")));
        assert_eq!(toks[1], Tok::Id(Rc::from("Integer")));
        assert_eq!(toks[2], Tok::Id(Rc::from("Double")));
        assert_eq!(toks[3], Tok::Id(Rc::from("Text")));
        assert_eq!(toks[4], Tok::Id(Rc::from("Bool")));
        assert_eq!(toks[5], Tok::Id(Rc::from("List")));
        assert_eq!(toks[6], Tok::Id(Rc::from("Optional")));
    }

    #[test]
    fn operators() {
        let toks = lex("&& || ! == != < <= > >=");
        assert_eq!(toks.len(), 9);
        assert_eq!(toks[0], Tok::LogicalAnd);
        assert_eq!(toks[1], Tok::LogicalOr);
        assert_eq!(toks[2], Tok::LogicalNot);
        assert_eq!(toks[3], Tok::Equal);
        assert_eq!(toks[4], Tok::NotEqual);
        assert_eq!(toks[5], Tok::Less);
        assert_eq!(toks[6], Tok::LessOrEqual);
        assert_eq!(toks[7], Tok::Greater);
        assert_eq!(toks[8], Tok::GreaterOrEqual);
    }

    #[test]
    fn delimiters() {
        let toks = lex("()[]{}.,:;");
        assert_eq!(toks.len(), 10);
        assert_eq!(toks[0], Tok::LParen);
        assert_eq!(toks[1], Tok::RParen);
        assert_eq!(toks[2], Tok::LBracket);
        assert_eq!(toks[3], Tok::RBracket);
        assert_eq!(toks[4], Tok::LBrace);
        assert_eq!(toks[5], Tok::RBrace);
        assert_eq!(toks[6], Tok::Dot);
        assert_eq!(toks[7], Tok::Comma);
        assert_eq!(toks[8], Tok::Colon);
        assert_eq!(toks[9], Tok::SemiColon);
    }

    #[test]
    fn macros() {
        let mut lex = Lexer::new("test.dhall", b"42".to_vec());
        lex.def(SLoc::unknown(), "FOO", &[Tok::NaturalLit(42)]);

        let input = "FOO";
        let buf = input.as_bytes().to_vec();
        let mut lex = Lexer::new("test.dhall", buf);
        lex.def(SLoc::unknown(), "FOO", &[Tok::NaturalLit(42)]);

        let mut toks = Vec::new();
        loop {
            match lex.next().unwrap() {
                (_, Tok::EndOfFile) => break,
                (_, tok) => toks.push(tok),
            }
        }

        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0], Tok::NaturalLit(42));
    }

    #[test]
    fn ifdef_basic() {
        // Test basic #ifdef/#endif
        let input = "#define FOO 42\n#ifdef FOO\n42\n#endif\n";
        let buf = input.as_bytes().to_vec();
        let mut lex = Lexer::new("test.dhall", buf);

        let mut toks = Vec::new();
        loop {
            match lex.next().unwrap() {
                (_, Tok::EndOfFile) => break,
                (_, tok) => toks.push(tok),
            }
        }

        // Should only get 42 since FOO is defined
        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0], Tok::NaturalLit(42));
    }

    #[test]
    fn ifdef_else() {
        // Test #ifdef/#else/#endif
        let input = "#define FOO 42\n#ifdef FOO\n42\n#else\n99\n#endif\n";
        let buf = input.as_bytes().to_vec();
        let mut lex = Lexer::new("test.dhall", buf);

        let mut toks = Vec::new();
        loop {
            match lex.next().unwrap() {
                (_, Tok::EndOfFile) => break,
                (_, tok) => toks.push(tok),
            }
        }

        // Should get 42 since FOO is defined
        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0], Tok::NaturalLit(42));
    }

    #[test]
    fn ifndef_basic() {
        // Test #ifndef/#endif
        let input = "#ifndef FOO\n42\n#endif\n";
        let buf = input.as_bytes().to_vec();
        let mut lex = Lexer::new("test.dhall", buf);

        let mut toks = Vec::new();
        loop {
            match lex.next().unwrap() {
                (_, Tok::EndOfFile) => break,
                (_, tok) => toks.push(tok),
            }
        }

        // FOO is not defined, so should get 42
        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0], Tok::NaturalLit(42));
    }

    #[test]
    fn ifndef_else() {
        // Test #ifndef/#else/#endif
        let input = "#define FOO 42\n#ifndef FOO\n99\n#else\n42\n#endif\n";
        let buf = input.as_bytes().to_vec();
        let mut lex = Lexer::new("test.dhall", buf);

        let mut toks = Vec::new();
        loop {
            match lex.next().unwrap() {
                (_, Tok::EndOfFile) => break,
                (_, tok) => toks.push(tok),
            }
        }

        // FOO is defined, so should get 42 from else branch
        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0], Tok::NaturalLit(42));
    }

    #[test]
    fn nested_ifdef() {
        // Test nested #ifdef
        let input = "#define FOO 1\n#define BAR 1\n#ifdef FOO\n#ifdef BAR\n42\n#endif\n#endif\n";
        let buf = input.as_bytes().to_vec();
        let mut lex = Lexer::new("test.dhall", buf);

        let mut toks = Vec::new();
        loop {
            match lex.next().unwrap() {
                (_, Tok::EndOfFile) => break,
                (_, tok) => toks.push(tok),
            }
        }

        // Both FOO and BAR are defined, should get 42
        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0], Tok::NaturalLit(42));
    }

    #[test]
    fn if_with_numeric() {
        // Test #if with numeric constants
        let input = "#if 1\n42\n#endif\n";
        let buf = input.as_bytes().to_vec();
        let mut lex = Lexer::new("test.dhall", buf);

        let mut toks = Vec::new();
        loop {
            match lex.next().unwrap() {
                (_, Tok::EndOfFile) => break,
                (_, tok) => toks.push(tok),
            }
        }

        // 1 is truthy, should get 42
        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0], Tok::NaturalLit(42));
    }

    #[test]
    fn if_with_zero() {
        // Test #if with 0 (falsy)
        let input = "#if 0\n42\n#endif\n99\n";
        let buf = input.as_bytes().to_vec();
        let mut lex = Lexer::new("test.dhall", buf);

        let mut toks = Vec::new();
        loop {
            match lex.next().unwrap() {
                (_, Tok::EndOfFile) => break,
                (_, tok) => toks.push(tok),
            }
        }

        // 0 is falsy, should skip 42 and get 99
        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0], Tok::NaturalLit(99));
    }

    #[test]
    fn undef_basic() {
        // Test #undef
        let input = "#define FOO 42\n#undef FOO\n#ifdef FOO\n42\n#endif\n99\n";
        let buf = input.as_bytes().to_vec();
        let mut lex = Lexer::new("test.dhall", buf);

        let mut toks = Vec::new();
        loop {
            match lex.next().unwrap() {
                (_, Tok::EndOfFile) => break,
                (_, tok) => toks.push(tok),
            }
        }

        // FOO was undefined, so should skip 42 and get 99
        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0], Tok::NaturalLit(99));
    }

    // `#include` reads the filesystem, so these two only exist with `std`
    #[cfg(feature = "std")]
    #[test]
    fn include_string() {
        // Test #include with string
        use std::io::Write;
        use tempfile::NamedTempFile;

        // Create a temporary file with content
        let mut file = NamedTempFile::new().unwrap();
        writeln!(file, "42").unwrap();
        let path = file.path().to_str().unwrap().to_string();

        // Create input that includes the temp file
        let input = format!("#include \"{}\"\n", path);
        let buf = input.as_bytes().to_vec();
        let mut lex = Lexer::new("test.dhall", buf);
        lex.include_paths
            .push(file.path().parent().unwrap().to_string_lossy().into_owned());

        let mut toks = Vec::new();
        loop {
            match lex.next().unwrap() {
                (_, Tok::EndOfFile) => break,
                (_, tok) => toks.push(tok),
            }
        }

        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0], Tok::NaturalLit(42));
    }

    #[cfg(feature = "std")]
    #[test]
    fn include_system() {
        // Test #include with <...>
        use std::io::Write;
        use tempfile::tempdir;

        // Create a temporary directory
        let dir = tempdir().unwrap();
        let file_path = dir.path().join("test.h");
        let mut file = std::fs::File::create(&file_path).unwrap();
        writeln!(file, "99").unwrap();

        // Create input that includes the temp file
        let input = "#include <test.h>\n";
        let buf = input.as_bytes().to_vec();
        let mut lex = Lexer::new("test.dhall", buf);
        lex.include_paths
            .push(dir.path().to_string_lossy().into_owned());

        let mut toks = Vec::new();
        loop {
            match lex.next().unwrap() {
                (_, Tok::EndOfFile) => break,
                (_, tok) => toks.push(tok),
            }
        }

        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0], Tok::NaturalLit(99));
    }

    #[test]
    fn function_macro() {
        // Test function-like macro
        let input = "#define ADD(x, y) (x + y)\nADD(1, 2)\n";
        let buf = input.as_bytes().to_vec();
        let mut lex = Lexer::new("test.dhall", buf);

        let mut toks = Vec::new();
        loop {
            match lex.next().unwrap() {
                (_, Tok::EndOfFile) => break,
                (_, tok) => toks.push(tok),
            }
        }

        // ADD(1, 2) should expand to (1 + 2)
        assert_eq!(toks.len(), 5);
        assert_eq!(toks[0], Tok::LParen);
        assert_eq!(toks[1], Tok::NaturalLit(1));
        assert_eq!(toks[2], Tok::Plus);
        assert_eq!(toks[3], Tok::NaturalLit(2));
        assert_eq!(toks[4], Tok::RParen);
    }

    #[test]
    fn macro_with_whitespace() {
        // Test macro expansion with whitespace handling
        let input = "#define FOO bar\nfoo FOO baz\n";
        let buf = input.as_bytes().to_vec();
        let mut lex = Lexer::new("test.dhall", buf);

        let mut toks = Vec::new();
        loop {
            match lex.next().unwrap() {
                (_, Tok::EndOfFile) => break,
                (_, tok) => toks.push(tok),
            }
        }

        // Should get: Id("foo"), Id("bar"), Id("baz")
        assert_eq!(toks.len(), 3);
        assert_eq!(toks[0], Tok::Id(Rc::from("foo")));
        assert_eq!(toks[1], Tok::Id(Rc::from("bar")));
        assert_eq!(toks[2], Tok::Id(Rc::from("baz")));
    }

    // NEW FEATURE TESTS - Comprehensive tests for recently added features

    #[test]
    fn all_new_features_comprehensive() {
        // Test all new features in one big test
        // This tests: scientific notation, backticked ids, multiline strings,
        // string interpolation, hash operator, Type/Kind/Sort as identifiers

        // 1. Scientific notation
        let toks = lex("1.23e-4 1.5E+10 2.5e3");
        assert_eq!(toks.len(), 3);
        assert_eq!(toks[0], Tok::DoubleLit(1.23e-4));
        assert_eq!(toks[1], Tok::DoubleLit(1.5E+10));
        assert_eq!(toks[2], Tok::DoubleLit(2.5e3));

        // 2. Backticked identifiers
        let toks = lex("`foo` `bar-baz` `123`");
        assert_eq!(toks.len(), 3);
        assert_eq!(toks[0], Tok::Id(Rc::from("foo")));
        assert_eq!(toks[1], Tok::Id(Rc::from("bar-baz")));
        assert_eq!(toks[2], Tok::Id(Rc::from("123")));

        // 3. Type/Kind/Sort as regular identifiers
        let toks = lex("Type Kind Sort Natural Integer");
        assert_eq!(toks.len(), 5);
        assert_eq!(toks[0], Tok::Id(Rc::from("Type")));
        assert_eq!(toks[1], Tok::Id(Rc::from("Kind")));
        assert_eq!(toks[2], Tok::Id(Rc::from("Sort")));
        assert_eq!(toks[3], Tok::Id(Rc::from("Natural")));
        assert_eq!(toks[4], Tok::Id(Rc::from("Integer")));

        // 4. `#` mid-line is the list-append operator
        let toks = lex("List #Text foo #bar");
        assert_eq!(toks.len(), 6);
        assert_eq!(toks[0], Tok::Id(Rc::from("List")));
        assert_eq!(toks[1], Tok::ListAppend);
        assert_eq!(toks[2], Tok::Id(Rc::from("Text")));
        assert_eq!(toks[3], Tok::Id(Rc::from("foo")));
        assert_eq!(toks[4], Tok::ListAppend);
        assert_eq!(toks[5], Tok::Id(Rc::from("bar")));

        // 5. Multiline strings (Dhall uses single quotes)
        let toks = lex("''hello\nworld''");
        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0], Tok::StrLitMl(Rc::from("hello\nworld")));

        // 6. String interpolation
        let toks = lex("\"Hello, ${name}!\"");
        assert_eq!(toks.len(), 5);
        assert_eq!(toks[0], Tok::StrLit(Rc::from("Hello, ")));
        assert_eq!(toks[1], Tok::InterpolationStart);
        assert_eq!(toks[2], Tok::Id(Rc::from("name")));
        assert_eq!(toks[3], Tok::InterpolationEnd);
        assert_eq!(toks[4], Tok::StrLit(Rc::from("!")));

        // 7. Combined: interpolation with expression
        let toks = lex("\"${x + y} and ${z}\"");
        assert_eq!(toks.len(), 10);
        assert_eq!(toks[0], Tok::InterpolationStart);
        assert_eq!(toks[1], Tok::Id(Rc::from("x")));
        assert_eq!(toks[2], Tok::Plus);
        assert_eq!(toks[3], Tok::Id(Rc::from("y")));
        assert_eq!(toks[4], Tok::InterpolationEnd);
        assert_eq!(toks[5], Tok::StrLit(Rc::from(" and ")));
        assert_eq!(toks[6], Tok::InterpolationStart);
        assert_eq!(toks[7], Tok::Id(Rc::from("z")));
        assert_eq!(toks[8], Tok::InterpolationEnd);
        assert_eq!(toks[9], Tok::StrLit(Rc::from("")));

        // 8. Shebang support
        let toks = lex("#!/usr/bin/env dhall\n42");
        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0], Tok::NaturalLit(42));

        // 9. Preprocessor with hash operator
        let input = "#define FOO 42\nbar # FOO\n";
        let buf = input.as_bytes().to_vec();
        let mut lex = Lexer::new("test.dhall", buf);
        let mut toks = Vec::new();
        loop {
            match lex.next().unwrap() {
                (_, Tok::EndOfFile) => break,
                (_, tok) => toks.push(tok),
            }
        }
        assert_eq!(toks.len(), 3);
        assert_eq!(toks[0], Tok::Id(Rc::from("bar")));
        assert_eq!(toks[1], Tok::ListAppend);
        assert_eq!(toks[2], Tok::NaturalLit(42));
    }

    #[test]
    #[allow(clippy::approx_constant)]
    fn edge_cases_and_complex_scenarios() {
        // Test complex combinations of features

        // 1. Backticked identifier with special characters
        let toks = lex("`foo-bar_baz.123`");
        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0], Tok::Id(Rc::from("foo-bar_baz.123")));

        // 2. Multiline string with interpolation
        let input = "''Hello, ${name}!\nHow are you?''";
        let toks = lex(input);
        assert_eq!(toks.len(), 5);
        assert_eq!(toks[0], Tok::StrLitMl(Rc::from("Hello, ")));
        assert_eq!(toks[1], Tok::InterpolationStart);
        assert_eq!(toks[2], Tok::Id(Rc::from("name")));
        assert_eq!(toks[3], Tok::InterpolationEnd);
        assert_eq!(toks[4], Tok::StrLitMl(Rc::from("!\nHow are you?")));

        // 3. Scientific notation edge cases
        let toks = lex("1e10 2E5 3.14e-2 1.0E+0");
        assert_eq!(toks.len(), 4);
        assert_eq!(toks[0], Tok::DoubleLit(1e10));
        assert_eq!(toks[1], Tok::DoubleLit(2E5));
        assert_eq!(toks[2], Tok::DoubleLit(3.14e-2));
        assert_eq!(toks[3], Tok::DoubleLit(1.0E+0));

        // 4. `#` in various contexts (not at start of line)
        let toks = lex("foo #bar baz #qux");
        assert_eq!(toks.len(), 6);
        assert_eq!(toks[0], Tok::Id(Rc::from("foo")));
        assert_eq!(toks[1], Tok::ListAppend);
        assert_eq!(toks[2], Tok::Id(Rc::from("bar")));
        assert_eq!(toks[3], Tok::Id(Rc::from("baz")));
        assert_eq!(toks[4], Tok::ListAppend);
        assert_eq!(toks[5], Tok::Id(Rc::from("qux")));

        // 5. Nested backticks (should work - backticks can contain backticks?)
        // Actually in Dhall, backticks can't contain backticks, so this should error
        // But for now, let's just test simple cases

        // 6. Empty backticked identifier
        let toks = lex("``");
        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0], Tok::Id(Rc::from("")));

        // 7. Multiline string with empty content
        let toks = lex("''''");
        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0], Tok::StrLitMl(Rc::from("")));

        // 8. Interpolation at start of string
        let toks = lex("\"${x}\"");
        assert_eq!(toks.len(), 4);
        assert_eq!(toks[0], Tok::InterpolationStart);
        assert_eq!(toks[1], Tok::Id(Rc::from("x")));
        assert_eq!(toks[2], Tok::InterpolationEnd);
        assert_eq!(toks[3], Tok::StrLit(Rc::from("")));

        // 9. Interpolation at end of string
        let toks = lex("\"foo${x}\"");
        assert_eq!(toks.len(), 5);
        assert_eq!(toks[0], Tok::StrLit(Rc::from("foo")));
        assert_eq!(toks[1], Tok::InterpolationStart);
        assert_eq!(toks[2], Tok::Id(Rc::from("x")));
        assert_eq!(toks[3], Tok::InterpolationEnd);
        assert_eq!(toks[4], Tok::StrLit(Rc::from("")));

        // 10. Multiple interpolations in one string
        let toks = lex("\"${a}${b}${c}\"");
        assert_eq!(toks.len(), 10);
        assert_eq!(toks[0], Tok::InterpolationStart);
        assert_eq!(toks[1], Tok::Id(Rc::from("a")));
        assert_eq!(toks[2], Tok::InterpolationEnd);
        assert_eq!(toks[3], Tok::InterpolationStart);
        assert_eq!(toks[4], Tok::Id(Rc::from("b")));
        assert_eq!(toks[5], Tok::InterpolationEnd);
        assert_eq!(toks[6], Tok::InterpolationStart);
        assert_eq!(toks[7], Tok::Id(Rc::from("c")));
        assert_eq!(toks[8], Tok::InterpolationEnd);
        assert_eq!(toks[9], Tok::StrLit(Rc::from("")));
    }

    #[test]
    #[allow(clippy::approx_constant)]
    fn preprocessor_and_new_features_combined() {
        // Test preprocessor macros with new features

        // 1. Macro with backticked identifiers
        let input = "#define FOO `bar`\nFOO\n";
        let buf = input.as_bytes().to_vec();
        let mut lex = Lexer::new("test.dhall", buf);
        let mut toks = Vec::new();
        loop {
            match lex.next().unwrap() {
                (_, Tok::EndOfFile) => break,
                (_, tok) => toks.push(tok),
            }
        }
        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0], Tok::Id(Rc::from("bar")));

        // 2. Macro with scientific notation
        let input = "#define PI 3.14159e0\nPI\n";
        let buf = input.as_bytes().to_vec();
        let mut lex = Lexer::new("test.dhall", buf);
        let mut toks = Vec::new();
        loop {
            match lex.next().unwrap() {
                (_, Tok::EndOfFile) => break,
                (_, tok) => toks.push(tok),
            }
        }
        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0], Tok::DoubleLit(3.14159e0));

        // 3. Conditional with hash operator
        let input = "#define ENABLED 1\n#ifdef ENABLED\nList #Text\n#endif\n";
        let buf = input.as_bytes().to_vec();
        let mut lex = Lexer::new("test.dhall", buf);
        let mut toks = Vec::new();
        loop {
            match lex.next().unwrap() {
                (_, Tok::EndOfFile) => break,
                (_, tok) => toks.push(tok),
            }
        }
        assert_eq!(toks.len(), 3);
        assert_eq!(toks[0], Tok::Id(Rc::from("List")));
        assert_eq!(toks[1], Tok::ListAppend);
        assert_eq!(toks[2], Tok::Id(Rc::from("Text")));
    }

    #[test]
    fn slashed_identifiers() {
        // `simple-label-next-char` includes `/`, so a slash always continues
        // a label — builtin or not
        let toks = lex("Natural/fold");
        assert_eq!(toks, vec![Tok::Id(Rc::from("Natural/fold"))]);

        let toks = lex("List/map");
        assert_eq!(toks, vec![Tok::Id(Rc::from("List/map"))]);

        // `a/b` is one label, not a division
        let toks = lex("a/b");
        assert_eq!(toks, vec![Tok::Id(Rc::from("a/b"))]);

        // a label may end with `/` (`missingSlashA`)
        let toks = lex("missing/");
        assert_eq!(toks, vec![Tok::Id(Rc::from("missing/"))]);

        // whitespace still ends the label, so `/` stays the divide operator
        let toks = lex("a / b");
        assert_eq!(
            toks,
            vec![Tok::Id(Rc::from("a")), Tok::Divide, Tok::Id(Rc::from("b"))]
        );

        // a number is not a label, so `1/2` divides
        let toks = lex("1/2");
        assert_eq!(
            toks,
            vec![Tok::NaturalLit(1), Tok::Divide, Tok::NaturalLit(2)]
        );
    }

    #[test]
    fn combine_operators() {
        // `combine = "/\"`, `combine-types = "//\\"`, `prefer = "//"`
        assert_eq!(
            lex("x /\\ y"),
            vec![Tok::Id(Rc::from("x")), Tok::Combine, Tok::Id(Rc::from("y"))]
        );
        assert_eq!(
            lex("x //\\\\ y"),
            vec![
                Tok::Id(Rc::from("x")),
                Tok::CombineTypes,
                Tok::Id(Rc::from("y"))
            ]
        );
        assert_eq!(
            lex("x // y"),
            vec![Tok::Id(Rc::from("x")), Tok::Prefer, Tok::Id(Rc::from("y"))]
        );
        // `//` followed by a lambda is prefer, not combine-types
        assert_eq!(
            lex("x //\\y -> y"),
            vec![
                Tok::Id(Rc::from("x")),
                Tok::Prefer,
                Tok::Backslash,
                Tok::Id(Rc::from("y")),
                Tok::Arrow,
                Tok::Id(Rc::from("y"))
            ]
        );
    }

    #[test]
    fn list_append_at_start_of_line() {
        // `whsp` includes end-of-line, so `#` may legally start a line
        assert_eq!(
            lex("[ 1 ]\n# [ 2 ]"),
            vec![
                Tok::LBracket,
                Tok::NaturalLit(1),
                Tok::RBracket,
                Tok::ListAppend,
                Tok::LBracket,
                Tok::NaturalLit(2),
                Tok::RBracket
            ]
        );
        // ... but a known directive name still wins
        assert_eq!(lex("#define FOO 1\n42"), vec![Tok::NaturalLit(42)]);
    }

    #[test]
    fn infinity_and_nan() {
        assert_eq!(lex("Infinity"), vec![Tok::DoubleLit(f64::INFINITY)]);
        assert_eq!(lex("-Infinity"), vec![Tok::DoubleLit(f64::NEG_INFINITY)]);
        assert_eq!(lex("+Infinity"), vec![Tok::DoubleLit(f64::INFINITY)]);
        assert!(matches!(lex("NaN")[..], [Tok::DoubleLit(n)] if n.is_nan()));
        // `Infinity/foo` is a label, not `Infinity` followed by `/foo`
        assert_eq!(lex("Infinity/foo"), vec![Tok::Id(Rc::from("Infinity/foo"))]);
    }

    #[test]
    fn radix_naturals() {
        assert_eq!(lex("0x1A"), vec![Tok::NaturalLit(26)]);
        assert_eq!(lex("0b101"), vec![Tok::NaturalLit(5)]);
        assert_eq!(lex("0b1_0_1"), vec![Tok::NaturalLit(5)]);
        assert_eq!(lex("-0x1A"), vec![Tok::IntegerLit(-26)]);
        assert_eq!(lex("+0b101"), vec![Tok::IntegerLit(5)]);
        assert_eq!(lex("-0b11"), vec![Tok::IntegerLit(-3)]);
        // `i64::MIN`'s magnitude has no positive `i64` twin
        assert_eq!(lex("-0x8000000000000000"), vec![Tok::IntegerLit(i64::MIN)]);
    }

    #[test]
    fn nested_block_comments() {
        assert_eq!(lex("{- a {- b -} c -} 1"), vec![Tok::NaturalLit(1)]);
        assert_eq!(lex("{- {- {- -} -} -} 1"), vec![Tok::NaturalLit(1)]);
        assert_eq!(lex("/* a /* b */ c */ 1"), vec![Tok::NaturalLit(1)]);
        // an unterminated comment runs to EOF
        assert_eq!(lex("{- a"), vec![]);
    }

    #[test]
    fn comment_columns_count_characters() {
        // `{- ∀∀∀ -} @`: `@` is the 11th character, not the 17th byte
        let buf = "{- ∀∀∀ -} @".as_bytes().to_vec();
        let mut lex = Lexer::new("test.dhall", buf);
        let (sloc, _) = lex.next().unwrap();
        assert_eq!(sloc.col, 11);
    }

    #[test]
    fn multiline_crlf_is_normalised() {
        // the lexer only folds CRLF; indentation stripping happens in `ast.rs`
        assert_eq!(
            lex("''\nhello\n\r\nthere\n''"),
            vec![Tok::StrLitMl(Rc::from("\nhello\n\nthere\n"))]
        );
    }

    #[test]
    fn unicode_escape_leading_zeros() {
        assert_eq!(
            lex(r#""\u{00000001F574}""#),
            vec![Tok::StrLit(Rc::from("\u{1F574}"))]
        );
        assert_eq!(lex(r#""\u{0000}""#), vec![Tok::StrLit(Rc::from("\0"))]);
        assert_eq!(lex(r#""\u{43}""#), vec![Tok::StrLit(Rc::from("C"))]);
        assert_eq!(lex(r#""\u0043""#), vec![Tok::StrLit(Rc::from("C"))]);
    }

    #[test]
    fn escaped_solidus() {
        assert_eq!(lex(r#""a\/b""#), vec![Tok::StrLit(Rc::from("a/b"))]);
    }

    #[test]
    fn deep_macro_chain_does_not_overflow() {
        // `Lexer::next` must iterate, not recurse: 50k nested expansions
        const DEPTH: usize = 50_000;
        let mut src = String::from("#define M0 1\n");
        for i in 1..DEPTH {
            src.push_str(&format!("#define M{} M{}\n", i, i - 1));
        }
        src.push_str(&format!("M{}\n", DEPTH - 1));
        let mut lex = Lexer::new("test.dhall", src.into_bytes());
        assert_eq!(lex.next().unwrap().1, Tok::NaturalLit(1));
    }

    /// Lex `input` and require a `Error::Lex` (or `Error::EndOfFile`)
    fn lex_err(input: &str) -> Error {
        let mut lex = Lexer::new("test.dhall", input.as_bytes().to_vec());
        loop {
            match lex.next() {
                Ok((_, Tok::EndOfFile)) => panic!("expected an error, lexed {:?}", input),
                Ok(_) => continue,
                Err(e) => return e,
            }
        }
    }

    #[test]
    fn error_unterminated_constructs() {
        assert!(matches!(lex_err("\"abc"), Error::Lex(..)));
        assert!(matches!(lex_err("''abc"), Error::Lex(..)));
        assert!(matches!(lex_err("`abc"), Error::Lex(..)));
        assert!(matches!(lex_err("'a'"), Error::Lex(..)));
        assert!(matches!(lex_err("0x\"abc"), Error::EndOfFile(..)));
        assert!(matches!(lex_err("0x\"0\""), Error::Lex(..)));
        assert!(matches!(lex_err("0x\"zz\""), Error::Lex(..)));
        assert!(matches!(lex_err("0x"), Error::Lex(..)));
        assert!(matches!(lex_err("0b"), Error::Lex(..)));
        assert!(matches!(lex_err("0xFFFFFFFFFFFFFFFFF"), Error::Lex(..)));
        assert!(matches!(lex_err(".."), Error::Lex(..)));
        assert!(matches!(lex_err("~"), Error::Lex(..)));
        assert!(matches!(lex_err("\u{1F600}"), Error::Lex(..)));
    }

    #[test]
    fn error_string_escapes() {
        assert!(matches!(lex_err(r#""\q""#), Error::Lex(..)));
        assert!(matches!(lex_err(r#""\u12""#), Error::Lex(..)));
        assert!(matches!(lex_err(r#""\u{""#), Error::Lex(..)));
        assert!(matches!(lex_err(r#""\u{1234567}""#), Error::Lex(..)));
        assert!(matches!(lex_err(r#""\u{D800}""#), Error::Lex(..)));
        assert!(matches!(lex_err(r#""\uD800""#), Error::Lex(..)));
        assert!(matches!(lex_err(r#""\u{110000}""#), Error::Lex(..)));
        assert!(matches!(lex_err(r#""\u{zz}""#), Error::Lex(..)));
    }

    #[test]
    fn temporal_literals() {
        assert_eq!(
            lex("2000-01-01"),
            vec![Tok::DateLit(Rc::from("2000-01-01"))]
        );
        assert_eq!(lex("12:34:56"), vec![Tok::TimeLit(Rc::from("12:34:56"))]);
        assert_eq!(
            lex("12:34:56.5"),
            vec![Tok::TimeLit(Rc::from("12:34:56.5"))]
        );
        assert_eq!(lex("+08:00"), vec![Tok::TimeZoneLit(Rc::from("+08:00"))]);
        assert_eq!(lex("-08:00"), vec![Tok::TimeZoneLit(Rc::from("-08:00"))]);
        assert_eq!(
            lex("2000-01-01T12:34:56"),
            vec![Tok::DateTimeLit(Rc::from("2000-01-01T12:34:56"))]
        );
        // `Z` desugars to `+00:00`
        assert_eq!(
            lex("2000-01-01T12:34:56Z"),
            vec![Tok::DateTimeLit(Rc::from("2000-01-01T12:34:56+00:00"))]
        );
        assert_eq!(
            lex("00:00:00Z"),
            vec![Tok::TimeTzLit(Rc::from("00:00:00+00:00"))]
        );
        assert_eq!(
            lex("12:34:56+08:00"),
            vec![Tok::TimeTzLit(Rc::from("12:34:56+08:00"))]
        );
    }

    #[test]
    fn import_forms() {
        assert_eq!(lex("missing"), vec![Tok::Missing]);
        assert_eq!(lex("env:FOO"), vec![Tok::EnvImport(Rc::from("FOO"))]);
        assert_eq!(lex("env: FOO"), vec![Tok::EnvImport(Rc::from("FOO"))]);
        assert_eq!(
            lex("./a/b.dhall"),
            vec![Tok::ImportPath(Rc::from("./a/b.dhall"))]
        );
        assert_eq!(lex("../a"), vec![Tok::ImportPath(Rc::from("../a"))]);
        assert_eq!(lex("~/a"), vec![Tok::ImportPath(Rc::from("~/a"))]);
        assert_eq!(
            lex("http://example.com/a"),
            vec![Tok::RemoteImport(Rc::from("http://example.com/a"))]
        );
        assert_eq!(
            lex("https://example.com:8080/a"),
            vec![Tok::RemoteImport(Rc::from("https://example.com:8080/a"))]
        );
        assert_eq!(
            lex("sha256:0123456789abcdef"),
            vec![Tok::ImportHash(Rc::from("0123456789abcdef"))]
        );
        // a quoted segment keeps its spaces
        assert_eq!(lex("./\"a b\""), vec![Tok::ImportPath(Rc::from("./a b"))]);
        // `env` without a variable name is a plain identifier
        assert_eq!(lex("env"), vec![Tok::Id(Rc::from("env"))]);
        assert_eq!(lex("sha256"), vec![Tok::Id(Rc::from("sha256"))]);
        // `text:` URLs lex as remote imports with a local-style path
        assert_eq!(
            lex("text:./notes.txt"),
            vec![Tok::RemoteImport(Rc::from("text:./notes.txt"))]
        );
        assert_eq!(
            lex("text:/abs/path.txt"),
            vec![Tok::RemoteImport(Rc::from("text:/abs/path.txt"))]
        );
        assert_eq!(
            lex("text:~/notes.txt"),
            vec![Tok::RemoteImport(Rc::from("text:~/notes.txt"))]
        );
        assert_eq!(
            lex("text:../up.txt"),
            vec![Tok::RemoteImport(Rc::from("text:../up.txt"))]
        );
        assert_eq!(
            lex("text:./\"a b.txt\" as Text"),
            vec![
                Tok::RemoteImport(Rc::from("text:./a b.txt")),
                Tok::As,
                Tok::Id(Rc::from("Text"))
            ]
        );
        // `text` without a path is a plain identifier
        assert_eq!(lex("text"), vec![Tok::Id(Rc::from("text"))]);
    }

    #[test]
    fn url_imports() {
        // `http-raw = scheme "://" authority path-abempty [ "?" query ]`
        for url in [
            "https://example.com",
            "https://example.com/",
            "https://example.com/foo//bar",
            "https://example.com/foo?",
            "https://example.com/foo?a%20b=c%2fd&e+f/?",
            "https://example.com/a%20b/c%2fd/e+f/g%2dh",
            "https://127.0.0.1/index.dhall",
            "https://example.com:1234/foo",
            "https://john:doe@example.com/foo",
            "https://[::]/index.dhall",
            "https://[2001:db8:85a3::8a2e:3.112.115.52]/tutorial.dhall",
            "https://@[vbc.sdd---78$::0!~0]",
            "http://[V9.o*.]?/",
        ] {
            assert_eq!(lex(url), vec![Tok::RemoteImport(Rc::from(url))], "{}", url);
        }
        // `#` is list append, not a fragment identifier
        assert_eq!(
            lex("https://example.com/foo#bar"),
            vec![
                Tok::RemoteImport(Rc::from("https://example.com/foo")),
                Tok::ListAppend,
                Tok::Id(Rc::from("bar"))
            ]
        );
        // `,` and `)` end the URL so list/record syntax still works
        assert_eq!(
            lex("[https://example.com/a, https://example.com/b]"),
            vec![
                Tok::LBracket,
                Tok::RemoteImport(Rc::from("https://example.com/a")),
                Tok::Comma,
                Tok::RemoteImport(Rc::from("https://example.com/b")),
                Tok::RBracket
            ]
        );
    }

    #[test]
    fn error_import_forms() {
        assert!(matches!(lex_err("./\"abc"), Error::EndOfFile(..)));
        assert!(matches!(lex_err("#include <abc"), Error::Lex(..)));
        assert!(matches!(lex_err("#include 42"), Error::Lex(..)));
        assert!(matches!(lex_err("#else"), Error::Lex(..)));
        assert!(matches!(lex_err("#if x"), Error::Lex(..)));
        assert!(matches!(lex_err("#define"), Error::Lex(..)));
        assert!(matches!(lex_err("#define FOO(a b) 1"), Error::Lex(..)));
    }
}
