//! `fast-glob` is a high-performance glob matching crate for Rust, originally forked from [`devongovett/glob-match`](https://github.com/devongovett/glob-match).
//! This crate provides efficient glob pattern matching with support for multi-pattern matching and brace expansion.
//!
//! ## Key Features
//!
//! - Up to 60% performance improvement.
//! - Support for more complex and efficient brace expansion.
//! - Fixed matching issues with wildcard and globstar [`glob-match/issues#9`](https://github.com/devongovett/glob-match/issues/9).
//!
//! ## Examples
//!
//! ```rust
//! use fast_glob::glob_match;
//!
//! let glob = "some/**/n*d[k-m]e?txt";
//! let path = "some/a/bigger/path/to/the/crazy/needle.txt";
//!
//! assert!(glob_match(glob, path));
//! ```
//!
//! ## Validation
//!
//! [`glob_match`] does not report invalid patterns — an unclosed `{` or `[`,
//! a trailing `\`, more than 10 brace groups, or brace expansions nested deeper
//! than 10 levels have an unspecified result (typically no match). This is a deliberate performance
//! trade-off: there is no compile step, and the pattern is interpreted lazily
//! while matching, so reliably detecting a malformed pattern would require an
//! extra scan on every call. Validation is instead a separate, one-time step —
//! use [`validate`] to reject such patterns with a descriptive [`Error`]:
//!
//! ```rust
//! use fast_glob::{validate, Error, ErrorKind};
//!
//! assert!(validate("some/**/n*d[k-m]e?txt").is_ok());
//! assert_eq!(
//!     validate("src/**/*.{js,ts"),
//!     Err(Error { kind: ErrorKind::UnclosedBrace, index: 9 })
//! );
//! ```
//!
//! ## Syntax
//!
//! `fast-glob` supports the following glob pattern syntax:
//!
//! | Syntax  | Meaning                                                                                                                                                                                             |
//! | ------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
//! | `?`     | Matches any single character.                                                                                                                                                                       |
//! | `*`     | Matches zero or more characters, except for path separators (e.g., `/`).                                                                                                                             |
//! | `**`    | Matches zero or more characters, including path separators. Must match a complete path segment (i.e., followed by a `/` or the end of the pattern).                                                  |
//! | `[ab]`  | Matches one of the characters contained in the brackets, except path separators. Character ranges, e.g., `[a-z]`, are also supported. Use `[!ab]` or `[^ab]` to match any character _except_ those contained in the brackets. |
//! | `{a,b}` | Matches one of the patterns contained in the braces. Any of the wildcard characters can be used in the sub-patterns. Patterns may contain up to 10 brace groups, nested up to 10 levels deep.        |
//! | `!`     | When at the start of the glob, this negates the result. Multiple `!` characters negate the glob multiple times.                                                                                     |
//! | `\`     | A backslash character may be used to escape any of the above special characters.                                                                                                                    |
//!
//! ---
//!
//! For detailed usage and API reference, refer to the specific function and struct documentation.
//!
//! For any issues or contributions, please visit the [GitHub repository](https://github.com/oxc-project/fast-glob).

/**
 * The following code was originally forked from
 * <https://github.com/devongovett/glob-match/blob/d5a6c67/src/lib.rs>
 *
 * MIT Licensed
 * Copyright (c) 2023 Devon Govett
 * <https://github.com/devongovett/glob-match/tree/main/LICENSE>
 */
use std::fmt;
use std::path::is_separator;

use arrayvec::ArrayVec;

const MAX_BRACE_NESTING: usize = 10;
const MAX_BRACE_GROUPS: usize = 10;

#[derive(Clone, Debug, Default)]
struct State {
    path_index: usize,
    glob_index: usize,
    brace_depth: usize,

    wildcard: Wildcard,
    globstar: Wildcard,
}

#[derive(Clone, Copy, Debug, Default)]
struct Wildcard {
    glob_index: u32,
    path_index: u32,
    brace_depth: u32,
}

#[derive(Default)]
struct BraceStack {
    /// The `{` and the start of the selected branch of every group entered so far.
    branches: ArrayVec<(u32, u32), MAX_BRACE_GROUPS>,
    /// Only looked for when a group follows a wildcard.
    simple_tail: Option<SimpleTail>,
}

/// The end of a glob that has only literals, `?` and brace groups, so that
/// nothing in it can set a wildcard or be invalid, but for an unclosed brace.
#[derive(Clone, Copy)]
struct SimpleTail {
    start: usize,
    brace_groups: usize,
}

impl SimpleTail {
    const NONE: Self = Self { start: usize::MAX, brace_groups: 0 };

    #[inline]
    fn find(glob: &[u8]) -> Self {
        let mut start = glob.len();
        let mut brace_groups = 0;
        while start > 0 && !matches!(glob[start - 1], b'*' | b'[' | b'\\') {
            start -= 1;
            brace_groups += usize::from(glob[start] == b'{');
        }
        Self { start, brace_groups }
    }
}

/// A [`State`] without wildcards, for where there is nothing to backtrack to.
#[derive(Clone, Copy)]
struct Cursor {
    glob_index: usize,
    path_index: usize,
    brace_depth: usize,
}

/// An error describing why a glob pattern is invalid, returned by [`validate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Error {
    /// The kind of invalid construct that was found.
    pub kind: ErrorKind,
    /// Byte offset in the pattern of the offending character.
    pub index: usize,
}

/// The kind of invalid construct described by an [`Error`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ErrorKind {
    /// A `{` is never closed by a matching `}`.
    UnclosedBrace,
    /// A `[` is never closed by a matching `]`.
    UnclosedBracket,
    /// A `\` at the end of the pattern has no character to escape.
    TrailingBackslash,
    /// Brace expansions nest deeper than the supported 10 levels.
    BraceNestingTooDeep,
    /// A pattern contains more than the supported 10 brace groups.
    TooManyBraceGroups,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let index = self.index;
        match self.kind {
            ErrorKind::UnclosedBrace => write!(
                f,
                "unclosed brace expansion at byte {index}; missing '}}' (to match a literal '{{', escape it as '\\{{' or '[{{]')"
            ),
            ErrorKind::UnclosedBracket => write!(
                f,
                "unclosed character class at byte {index}; missing ']' (to match a literal '[', escape it as '\\[' or '[[]')"
            ),
            ErrorKind::TrailingBackslash => write!(
                f,
                "trailing backslash at byte {index} has no character to escape (to match a literal '\\', use '\\\\')"
            ),
            ErrorKind::BraceNestingTooDeep => write!(
                f,
                "brace expansion at byte {index} nests deeper than the supported {MAX_BRACE_NESTING} levels"
            ),
            ErrorKind::TooManyBraceGroups => write!(
                f,
                "brace expansion at byte {index} exceeds the supported limit of {MAX_BRACE_GROUPS} groups"
            ),
        }
    }
}

impl std::error::Error for Error {}

/// Performs glob pattern matching for `glob` against `path`.
///
/// `glob` is expected to be a valid pattern. An invalid pattern — an unclosed
/// `{` or `[`, a trailing `\`, more than 10 brace groups, or brace expansions
/// nested deeper than 10 levels — cannot be reported here and its result is
/// unspecified: typically it matches nothing, and it never matches through
/// `!` negation, but the exact behavior may change between releases. Callers
/// accepting user-written patterns should reject invalid ones up front with
/// [`validate`].
pub fn glob_match(glob: impl AsRef<[u8]>, path: impl AsRef<[u8]>) -> bool {
    let (matched, invalid_pattern) = glob_match_internal(glob.as_ref(), path.as_ref());
    matched && !invalid_pattern
}

/// Checks that `glob` is a valid pattern.
///
/// [`glob_match`] has no way to report an invalid pattern, and its result for
/// one is unspecified. Call this once when a pattern is first accepted (e.g.
/// at configuration load time) to reject invalid patterns with an actionable
/// error instead of silently matching nothing.
///
/// A pattern accepted here is never treated as invalid by [`glob_match`], so
/// its matching behavior is well-defined. For a rejected pattern the result
/// of [`glob_match`] is unspecified — typically it matches nothing.
///
/// # Examples
///
/// ```rust
/// use fast_glob::{validate, Error, ErrorKind};
///
/// assert!(validate("some/**/n*d[k-m]e?txt").is_ok());
/// assert_eq!(
///     validate("src/**/*.{js,ts"),
///     Err(Error { kind: ErrorKind::UnclosedBrace, index: 9 })
/// );
/// ```
pub fn validate(glob: impl AsRef<[u8]>) -> Result<(), Error> {
    let glob = glob.as_ref();
    let mut index = 0;

    // Leading `!` characters negate the glob and are not part of the pattern.
    while index < glob.len() && glob[index] == b'!' {
        index += 1;
    }

    let mut open_braces = ArrayVec::<usize, MAX_BRACE_NESTING>::new();
    let mut brace_groups = 0;

    while index < glob.len() {
        match glob[index] {
            b'\\' => {
                if index + 1 >= glob.len() {
                    return Err(Error { kind: ErrorKind::TrailingBackslash, index });
                }
                index += 2;
            }
            b'[' => match skip_class(glob, index) {
                Some(next) => index = next,
                None => return Err(Error { kind: ErrorKind::UnclosedBracket, index }),
            },
            b'{' => {
                if open_braces.try_push(index).is_err() {
                    return Err(Error { kind: ErrorKind::BraceNestingTooDeep, index });
                }
                brace_groups += 1;
                if brace_groups > MAX_BRACE_GROUPS {
                    return Err(Error { kind: ErrorKind::TooManyBraceGroups, index });
                }
                index += 1;
            }
            // A `}` without a matching `{` is an ordinary character.
            b'}' => {
                open_braces.pop();
                index += 1;
            }
            _ => index += 1,
        }
    }

    if let Some(&index) = open_braces.first() {
        return Err(Error { kind: ErrorKind::UnclosedBrace, index });
    }

    Ok(())
}

/// Returns the match result (with negation applied) alongside whether the
/// pattern was detected as invalid, so tests can check the latter against
/// [`validate`].
fn glob_match_internal(glob: &[u8], path: &[u8]) -> (bool, bool) {
    if glob.first() == Some(&b'!') {
        return match_negated(glob, path);
    }
    match_pattern(glob, path, 0)
}

/// Not inlined, to keep the more common globs without `!` cheap.
#[inline(never)]
fn match_negated(glob: &[u8], path: &[u8]) -> (bool, bool) {
    let match_start = glob.iter().take_while(|&&c| c == b'!').count();
    let negated = match_start % 2 == 1;
    let (matched, invalid_pattern) = match_pattern(glob, path, match_start);

    // A negated glob matches every path its pattern does not — for an invalid
    // pattern that would be every path, even when the matcher never reaches
    // the invalid construct (e.g. after an early literal mismatch). Gate the
    // negation flip on validity instead of relying on lazy detection.
    if negated && !matched && !invalid_pattern && may_be_invalid(glob) && is_invalid(glob) {
        return (false, true);
    }

    (negated ^ matched, invalid_pattern)
}

/// Matches the glob from `match_start` on, after any `!`.
#[inline(always)]
fn match_pattern(glob: &[u8], path: &[u8], match_start: usize) -> (bool, bool) {
    match skip_literal_prefix(glob, path, match_start) {
        Some(start) if ends_like(&glob[start..], &path[start - match_start..]) => {
            match_from_wildcard(glob, path, match_start, start)
        }
        _ => (false, false),
    }
}

/// Matches from the first character of the glob that is not plain text, at
/// `start`. Not inlined, as most paths are rejected before.
#[inline(never)]
fn match_from_wildcard(glob: &[u8], path: &[u8], match_start: usize, start: usize) -> (bool, bool) {
    let mut state =
        State { glob_index: start, path_index: start - match_start, ..State::default() };
    let mut brace_stack = BraceStack::default();
    let mut invalid_pattern = false;
    let matched =
        state.glob_match_from(glob, path, match_start, &mut brace_stack, &mut invalid_pattern);
    (matched, invalid_pattern)
}

/// Returns where the plain text that the glob has from `match_start` on ends,
/// or `None` if the path starts differently, which decides most calls.
#[inline(always)]
fn skip_literal_prefix(glob: &[u8], path: &[u8], match_start: usize) -> Option<usize> {
    let mut path = path.iter();
    for (index, &c) in glob.iter().enumerate().skip(match_start) {
        // Most characters are letters, which takes a single comparison.
        let is_plain = c.is_ascii_lowercase() || !matches!(c, b'*' | b'?' | b'[' | b'{' | b'\\');
        if !is_plain {
            return Some(index);
        }
        if !path.next().is_some_and(|&p| is_same(c, p)) {
            return None;
        }
    }
    Some(glob.len())
}

/// Whether the glob has a `{`, `[` or `\`. It is always valid without, and a
/// negated glob is checked for each path that it matches. `true` if in doubt.
#[inline(always)]
fn may_be_invalid(glob: &[u8]) -> bool {
    const ONES: u64 = u64::from_ne_bytes([1; 8]);
    // Without the bit for the case, `{` is `[`, and `\` is the next one.
    let has_any = |bytes: &[u8; 8]| {
        let word = u64::from_ne_bytes(*bytes) & (ONES * 0x5f);
        let has_zero = |word: u64| word.wrapping_sub(ONES) & !word & (ONES * 0x80);
        has_zero(word ^ (ONES * 0x5b)) | has_zero(word ^ (ONES * 0x5c)) != 0
    };
    match glob.last_chunk() {
        Some(last) => has_any(last) || glob.as_chunks().0.iter().any(has_any),
        None => glob.iter().any(|&c| matches!(c, b'{' | b'[' | b'\\')),
    }
}

/// The slow part of checking a negated glob, kept out of the way of the matcher.
#[cold]
#[inline(never)]
fn is_invalid(glob: &[u8]) -> bool {
    validate(glob).is_err()
}

/// Returns the index just past the `]` closing the character class opened by
/// the `[` at `index`, or `None` if the class is unclosed. Mirrors the class
/// parsing in `glob_match_from`: an optional `^`/`!` prefix, then the first
/// character is a literal member (so a leading `]` does not close the class),
/// and `\` escapes the next character.
fn skip_class(glob: &[u8], index: usize) -> Option<usize> {
    let mut index = index + 1;
    if matches!(glob.get(index), Some(b'^' | b'!')) {
        index += 1;
    }

    let mut first = true;
    loop {
        match glob.get(index)? {
            b']' if !first => return Some(index + 1),
            b'\\' => index += 1,
            _ => {}
        }
        first = false;
        index += 1;
    }
}

/// Whether the plain character `c` of a glob matches `p`.
#[inline(always)]
fn is_same(c: u8, p: u8) -> bool {
    c == p || (c == b'/' && is_separator(p as char))
}

/// If nothing in the glob from `start` on can match a separator, returns the
/// [`SimpleTail`] of the glob. `None` if in doubt.
#[inline(always)]
fn find_tail_within_segment(glob: &[u8], start: usize) -> Option<SimpleTail> {
    let mut tail = SimpleTail { start, brace_groups: 0 };
    for (index, &c) in glob.iter().enumerate().skip(start) {
        match c {
            b'a'..=b'z' => {}
            b'/' | b'\\' => return None,
            b'*' if index > start && glob[index - 1] == b'*' => return None,
            b'*' | b'[' => tail = SimpleTail { start: index + 1, brace_groups: 0 },
            b'{' => tail.brace_groups += 1,
            _ => {}
        }
    }
    Some(tail)
}

/// Compares the plain text a glob ends with to the end of the path, and returns
/// `false` if the glob can't match because of it.
#[inline(always)]
fn ends_like(glob: &[u8], path: &[u8]) -> bool {
    let mut path_end = path.len();
    let mut index = glob.len();
    while index > 0 {
        index -= 1;
        let c = glob[index];
        if !c.is_ascii_lowercase()
            && matches!(c, b'*' | b'?' | b'[' | b']' | b'{' | b'}' | b',' | b'\\')
        {
            return true;
        }
        if path_end == 0 || !is_same(c, path[path_end - 1]) {
            // `**/` also matches nothing, and a character after `\` isn't plain.
            return index > 0
                && match glob[index - 1] {
                    b'\\' => true,
                    b'*' | b'}' => c == b'/',
                    _ => false,
                };
        }
        path_end -= 1;
    }
    true
}

#[inline(always)]
fn unescape(c: &mut u8, glob: &[u8], state: &mut State, invalid_pattern: &mut bool) -> bool {
    if *c == b'\\' {
        state.glob_index += 1;
        if state.glob_index >= glob.len() {
            // A trailing backslash has nothing to escape.
            *invalid_pattern = true;
            return false;
        }
        *c = match glob[state.glob_index] {
            b'a' => b'\x61',
            b'b' => b'\x08',
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            c => c,
        }
    }
    true
}

/// Returns the index of the next `,` of the brace group around `index`, or of
/// the `}` that closes it, or `None` if it is unclosed.
#[inline(always)]
fn find_branch_end(glob: &[u8], mut index: usize, stop_at_comma: bool) -> Option<usize> {
    let mut nested = 0;
    loop {
        match *glob.get(index)? {
            // Most characters, and not syntax: one comparison is enough.
            b'a'..=b'z' => {}
            b'{' => nested += 1,
            b'}' if nested == 0 => return Some(index),
            b'}' => nested -= 1,
            b',' if nested == 0 && stop_at_comma => return Some(index),
            b'[' => {
                index = skip_class(glob, index)?;
                continue;
            }
            b'\\' => index += 1,
            _ => {}
        }
        index += 1;
    }
}

impl Cursor {
    /// Matches the brace group at the cursor and everything after it.
    fn match_brace(
        self,
        glob: &[u8],
        path: &[u8],
        brace_stack: &mut BraceStack,
        invalid_pattern: &mut bool,
    ) -> bool {
        let mut matched = false;
        let mut branch = Self {
            glob_index: self.glob_index + 1,
            path_index: self.path_index,
            brace_depth: self.brace_depth + 1,
        };

        loop {
            let entry = (self.glob_index as u32, branch.glob_index as u32);
            if brace_stack.branches.try_push(entry).is_err() {
                *invalid_pattern = true;
                return false;
            }
            matched |= branch.match_branch(glob, path, brace_stack, invalid_pattern);
            brace_stack.branches.pop();

            match find_branch_end(glob, branch.glob_index, true) {
                Some(end) if glob[end] == b',' => branch.glob_index = end + 1,
                Some(_) => return matched,
                None => {
                    *invalid_pattern = true;
                    return false;
                }
            }
        }
    }

    /// Matches the brace branch that starts at the cursor and everything after
    /// its group. Most branches differ from the path before their first
    /// wildcard, so a [`State`] is only set up once there is one.
    #[inline]
    fn match_branch(
        mut self,
        glob: &[u8],
        path: &[u8],
        brace_stack: &mut BraceStack,
        invalid_pattern: &mut bool,
    ) -> bool {
        let match_start = self.glob_index;
        while let Some(&c) = glob.get(self.glob_index) {
            match c {
                b'{' => return self.match_brace(glob, path, brace_stack, invalid_pattern),
                b',' | b'}' if self.brace_depth > 0 => {
                    let Some(end) = find_branch_end(glob, self.glob_index, false) else {
                        return false;
                    };
                    self.glob_index = end;
                    self.brace_depth -= 1;
                }
                b'*' | b'[' | b'\\' => {
                    let state = State {
                        glob_index: self.glob_index,
                        path_index: self.path_index,
                        brace_depth: self.brace_depth,
                        ..State::default()
                    };
                    return state.match_branch(
                        glob,
                        path,
                        match_start,
                        brace_stack,
                        invalid_pattern,
                    );
                }
                _ => {
                    let Some(&p) = path.get(self.path_index) else { return false };
                    let is_match = match c {
                        b'?' => !is_separator(p as char),
                        b'/' => is_separator(p as char),
                        _ => p == c,
                    };
                    if !is_match {
                        return false;
                    }
                    self.path_index += 1;
                }
            }
            self.glob_index += 1;
        }
        self.path_index == path.len()
    }
}

impl State {
    /// Whether to match the brace group here, which follows a wildcard, with a
    /// [`Cursor`]: everything from here on has to be in the [`SimpleTail`].
    #[inline]
    fn can_match_with_cursor(&self, glob: &[u8], brace_stack: &mut BraceStack) -> bool {
        // Without a literal before the group, as in `*{a,b}`, it is entered at so
        // many path positions that reading its branches each time costs more.
        if matches!(glob[self.glob_index - 1], b'*' | b'?' | b'/' | b'}') {
            return false;
        }
        let tail = *brace_stack.simple_tail.get_or_insert_with(|| SimpleTail::find(glob));
        // Too many groups have to be reported as invalid, which a `State` does.
        self.glob_index >= tail.start
            && brace_stack.branches.len() + tail.brace_groups <= MAX_BRACE_GROUPS
    }

    /// Lets a `**/` match up to the last path segment.
    #[inline(always)]
    fn skip_to_last_segment(&mut self, path: &[u8]) {
        let rest = &path[self.path_index..];
        if let Some(separator) = rest.iter().rposition(|&p| is_separator(p as char)) {
            self.path_index += separator + 1;
            self.wildcard.path_index = self.path_index as u32 + 1;
        }
    }

    /// Lets a `**/` match up to the next path segment that starts with the plain
    /// character after it, or up to the end of the path if there is none.
    #[inline(always)]
    fn skip_to_next_segment(&mut self, glob: &[u8], path: &[u8]) {
        let next = match glob.get(self.glob_index) {
            None | Some(b'*' | b'?' | b'[' | b'{' | b'}' | b',' | b'\\' | b'/') => return,
            Some(&c) => c,
        };
        let mut start = self.path_index;
        while start < path.len() && path[start] != next {
            while start < path.len() && !is_separator(path[start] as char) {
                start += 1;
            }
            start += 1;
        }
        // If there is none, this is past the end.
        start = start.min(path.len());
        self.path_index = start;
        self.wildcard.path_index = start as u32 + 1;
    }

    /// Lets a `*` match up to where the plain character after it, or the end of
    /// the glob, can match. It can't go past a separator.
    #[inline(always)]
    fn skip_to_next_literal(&mut self, glob: &[u8], path: &[u8]) {
        let next = match glob.get(self.glob_index) {
            Some(b'*' | b'?' | b'[' | b'{' | b'}' | b',' | b'\\') => return,
            Some(&c) => c,
            None => b'/',
        };
        while let Some(&p) = path.get(self.path_index) {
            if p == next || is_separator(p as char) {
                break;
            }
            self.path_index += 1;
        }
        self.wildcard.path_index = self.path_index as u32 + 1;
    }

    #[inline(always)]
    fn backtrack(&mut self) {
        self.glob_index = self.wildcard.glob_index as usize;
        self.path_index = self.wildcard.path_index as usize;
        self.brace_depth = self.wildcard.brace_depth as usize;
    }

    #[inline(always)]
    fn skip_globstars(&mut self, glob: &[u8]) {
        let mut glob_index = self.glob_index + 2;

        while glob_index + 4 <= glob.len() && &glob[glob_index..glob_index + 4] == b"/**/" {
            glob_index += 3;
        }

        if &glob[glob_index..] == b"/**" {
            glob_index += 3;
        }

        self.glob_index = glob_index - 2;
    }

    #[inline(always)]
    fn skip_to_separator(&mut self, path: &[u8]) {
        if self.path_index == path.len() {
            self.wildcard.path_index += 1;
            return;
        }

        let mut path_index = self.path_index;
        while path_index < path.len() && !is_separator(path[path_index] as char) {
            path_index += 1;
        }

        self.wildcard.path_index = path_index as u32 + 1;
        self.globstar = self.wildcard;
    }

    #[inline(always)]
    fn skip_branch(&mut self, glob: &[u8]) {
        let end_brace_depth = self.brace_depth - 1;
        while self.glob_index < glob.len() {
            match glob[self.glob_index] {
                b'{' => self.brace_depth += 1,
                b'}' => {
                    self.brace_depth -= 1;
                    if self.brace_depth == end_brace_depth {
                        self.glob_index += 1;
                        return;
                    }
                }
                b'[' => {
                    // An unclosed class swallows the rest of the glob.
                    self.glob_index = skip_class(glob, self.glob_index).unwrap_or(glob.len());
                    continue;
                }
                b'\\' => self.glob_index += 1,
                _ => (),
            }
            self.glob_index += 1;
        }
    }

    #[inline(always)]
    fn skip_branch_ends(&mut self, glob: &[u8]) {
        while self.brace_depth > 0 && matches!(glob.get(self.glob_index), Some(b',' | b'}')) {
            self.skip_branch(glob);
        }
    }

    fn match_branch(
        mut self,
        glob: &[u8],
        path: &[u8],
        match_start: usize,
        brace_stack: &mut BraceStack,
        invalid_pattern: &mut bool,
    ) -> bool {
        self.glob_match_from(glob, path, match_start, brace_stack, invalid_pattern)
    }

    fn match_brace_branch(
        &self,
        glob: &[u8],
        path: &[u8],
        open_brace_index: usize,
        branch_index: usize,
        brace_stack: &mut BraceStack,
        invalid_pattern: &mut bool,
    ) -> bool {
        // Gracefully reject patterns with more groups than BraceStack capacity.
        if brace_stack.branches.try_push((open_brace_index as u32, branch_index as u32)).is_err() {
            *invalid_pattern = true;
            return false;
        }

        let mut branch_state = self.clone();
        branch_state.glob_index = branch_index;
        // The stack also contains choices for earlier sequential groups, so
        // derive syntactic nesting from the parent state instead of its length.
        branch_state.brace_depth = self.brace_depth + 1;

        let matched =
            branch_state.glob_match_from(glob, path, branch_index, brace_stack, invalid_pattern);

        brace_stack.branches.pop();

        matched
    }

    fn match_brace(
        &mut self,
        glob: &[u8],
        path: &[u8],
        brace_stack: &mut BraceStack,
        invalid_pattern: &mut bool,
    ) -> bool {
        let mut brace_depth = 0;
        let mut has_closing_brace = false;
        let mut matched = false;

        let open_brace_index = self.glob_index;

        let mut branch_index = 0;

        while self.glob_index < glob.len() {
            match glob[self.glob_index] {
                b'{' => {
                    brace_depth += 1;
                    if brace_depth == 1 {
                        branch_index = self.glob_index + 1;
                    }
                }
                b'}' => {
                    brace_depth -= 1;
                    if brace_depth == 0 {
                        has_closing_brace = true;
                        if self.match_brace_branch(
                            glob,
                            path,
                            open_brace_index,
                            branch_index,
                            brace_stack,
                            invalid_pattern,
                        ) {
                            matched = true;
                        }
                        break;
                    }
                }
                b',' if brace_depth == 1 => {
                    if self.match_brace_branch(
                        glob,
                        path,
                        open_brace_index,
                        branch_index,
                        brace_stack,
                        invalid_pattern,
                    ) {
                        matched = true;
                    }
                    branch_index = self.glob_index + 1;
                }
                b'[' => {
                    // An unclosed class swallows the rest of the glob,
                    // leaving the brace unclosed as well.
                    self.glob_index = skip_class(glob, self.glob_index).unwrap_or(glob.len());
                    continue;
                }
                b'\\' => self.glob_index += 1,
                _ => (),
            }
            self.glob_index += 1;
        }

        if !has_closing_brace {
            *invalid_pattern = true;
            return false;
        }

        matched
    }

    #[inline(always)]
    fn glob_match_from(
        &mut self,
        glob: &[u8],
        path: &[u8],
        match_start: usize,
        brace_stack: &mut BraceStack,
        invalid_pattern: &mut bool,
    ) -> bool {
        while self.glob_index < glob.len() || self.path_index < path.len() {
            if self.glob_index < glob.len() {
                match glob[self.glob_index] {
                    b'*' => {
                        let is_globstar =
                            self.glob_index + 1 < glob.len() && glob[self.glob_index + 1] == b'*';
                        if is_globstar {
                            self.skip_globstars(glob);
                        }

                        self.wildcard.glob_index = self.glob_index as u32;
                        self.wildcard.path_index = self.path_index as u32 + 1;
                        self.wildcard.brace_depth = self.brace_depth as u32;

                        let mut in_globstar = false;
                        if is_globstar {
                            self.glob_index += 2;

                            // A selected brace branch ends at `,` or `}`, but
                            // brace expansion makes the suffix after the group
                            // logically adjacent to this branch. Resolve those
                            // boundaries before deciding whether `**` occupies
                            // a complete path segment.
                            let mut after_globstar = self.clone();
                            after_globstar.skip_branch_ends(glob);

                            if (self.glob_index.saturating_sub(match_start) < 3
                                || glob[self.glob_index - 3] == b'/')
                                && (after_globstar.glob_index >= glob.len()
                                    || glob[after_globstar.glob_index] == b'/')
                            {
                                self.glob_index = after_globstar.glob_index;
                                self.brace_depth = after_globstar.brace_depth;
                                if self.glob_index >= glob.len() {
                                    // A `**` at the end matches everything.
                                    return true;
                                }
                                self.glob_index += 1;

                                // Only asked once: after going to the last segment, there is
                                // no coming back to the same `**`.
                                let is_first_visit = self.globstar.path_index == 0
                                    || self.globstar.glob_index != self.wildcard.glob_index;
                                let tail = if is_first_visit {
                                    find_tail_within_segment(glob, self.glob_index)
                                } else {
                                    None
                                };
                                if let Some(tail) = tail {
                                    brace_stack.simple_tail.get_or_insert(tail);
                                    self.skip_to_last_segment(path);
                                } else {
                                    self.skip_to_next_segment(glob, path);
                                }
                                self.skip_to_separator(path);
                                in_globstar = true;
                            } else {
                                // Going back to this `**` from a later brace branch can take it
                                // for a whole segment, so each branch has to go back by itself.
                                brace_stack.simple_tail = Some(SimpleTail::NONE);
                            }
                        } else {
                            self.glob_index += 1;
                            self.skip_to_next_literal(glob, path);
                        }

                        if !in_globstar
                            && self.path_index < path.len()
                            && is_separator(path[self.path_index] as char)
                        {
                            self.wildcard = self.globstar;
                        }

                        continue;
                    }
                    b'?' if self.path_index < path.len()
                        && !is_separator(path[self.path_index] as char) =>
                    {
                        self.glob_index += 1;
                        self.path_index += 1;
                        continue;
                    }
                    b'[' if self.path_index < path.len() => {
                        self.glob_index += 1;

                        let mut negated = false;
                        if self.glob_index < glob.len()
                            && matches!(glob[self.glob_index], b'^' | b'!')
                        {
                            negated = true;
                            self.glob_index += 1;
                        }

                        let mut first = true;
                        let mut is_match = false;
                        let c = path[self.path_index];
                        while self.glob_index < glob.len()
                            && (first || glob[self.glob_index] != b']')
                        {
                            let mut low = glob[self.glob_index];
                            if !unescape(&mut low, glob, self, invalid_pattern) {
                                return false;
                            }

                            self.glob_index += 1;

                            let high = if self.glob_index + 1 < glob.len()
                                && glob[self.glob_index] == b'-'
                                && glob[self.glob_index + 1] != b']'
                            {
                                self.glob_index += 1;

                                let mut high = glob[self.glob_index];
                                if !unescape(&mut high, glob, self, invalid_pattern) {
                                    return false;
                                }

                                self.glob_index += 1;
                                high
                            } else {
                                low
                            };

                            if low <= c && c <= high {
                                is_match = true;
                            }

                            first = false;
                        }

                        if self.glob_index >= glob.len() {
                            *invalid_pattern = true;
                            return false;
                        }

                        self.glob_index += 1;
                        if is_match != negated && !is_separator(c as char) {
                            self.path_index += 1;
                            continue;
                        }
                    }
                    b'{' => {
                        if let Some((_, branch_index)) =
                            brace_stack.branches.iter().find(|(open_brace_index, _)| {
                                *open_brace_index == self.glob_index as u32
                            })
                        {
                            self.glob_index = *branch_index as usize;
                            self.brace_depth += 1;
                            continue;
                        }

                        let has_wildcard = self.wildcard.path_index > 0;
                        if has_wildcard && !self.can_match_with_cursor(glob, brace_stack) {
                            return self.match_brace(glob, path, brace_stack, invalid_pattern);
                        }

                        let cursor = Cursor {
                            glob_index: self.glob_index,
                            path_index: self.path_index,
                            brace_depth: self.brace_depth,
                        };
                        if cursor.match_brace(glob, path, brace_stack, invalid_pattern) {
                            return true;
                        }
                        if !has_wildcard || *invalid_pattern {
                            return false;
                        }
                        // No branch matches here: backtrack once for all of them.
                    }
                    b',' | b'}' if self.brace_depth > 0 => {
                        self.skip_branch(glob);
                        continue;
                    }
                    mut c if self.path_index < path.len() => {
                        if !unescape(&mut c, glob, self, invalid_pattern) {
                            return false;
                        }

                        let is_match = if c == b'/' {
                            is_separator(path[self.path_index] as char)
                        } else {
                            path[self.path_index] == c
                        };

                        if is_match {
                            self.glob_index += 1;
                            self.path_index += 1;

                            if c == b'/' {
                                self.wildcard = self.globstar;
                            }

                            continue;
                        }
                    }
                    _ => {}
                }
            }

            if self.wildcard.path_index > 0 && self.wildcard.path_index <= path.len() as u32 {
                self.backtrack();
                continue;
            }

            return false;
        }

        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALPHABET: &[u8] = b"a/*[]{}\\,!-";

    fn for_each_pattern(len: usize, f: &mut impl FnMut(&[u8])) {
        let mut pattern = vec![0u8; len];
        for mut n in 0..ALPHABET.len().pow(len as u32) {
            for slot in &mut pattern {
                *slot = ALPHABET[n % ALPHABET.len()];
                n /= ALPHABET.len();
            }
            f(&pattern);
        }
    }

    /// `validate` and the matcher must agree on what is invalid:
    /// a pattern `validate` accepts is never flagged invalid by the matcher,
    /// and an invalid non-negated pattern never matches any path.
    /// Checked exhaustively over all short patterns built from the special characters.
    #[test]
    fn validate_agrees_with_matcher() {
        const PATHS: &[&str] = &["", "a", "aa", "a/a", "-", ",", "!"];

        for len in 0..=6 {
            for_each_pattern(len, &mut |pattern| {
                let valid = validate(pattern).is_ok();
                for path in PATHS {
                    let (matched, invalid) = glob_match_internal(pattern, path.as_bytes());
                    if valid {
                        assert!(
                            !invalid,
                            "matcher flagged {:?} as invalid on path {path:?} but validate accepted it",
                            String::from_utf8_lossy(pattern),
                        );
                    } else if pattern.first() == Some(&b'!') || !pattern.contains(&b'{') {
                        // A negated invalid pattern never matches (the negation flip is gated on validity),
                        // and neither does a brace-free one, since every part of its glob is processed directly.
                        // (A non-negated invalid construct in a non-taken brace branch may go unnoticed,
                        // that behavior is documented as unspecified.)
                        assert!(
                            !(matched && !invalid),
                            "invalid pattern {:?} matched path {path:?}",
                            String::from_utf8_lossy(pattern),
                        );
                    }
                }
            });
        }
    }
}
