//! realpath — print the resolved absolute file name.
#![forbid(unsafe_code)]

use std::sync::OnceLock;

/// -A (AIX compat) sets LC_COLLATE and LC_CTYPE to "C".  Observable
/// effect for us: quotearg's locale quoting falls back to ASCII
/// apostrophes because the codeset is no longer UTF-8.
static AIX_C_LOCALE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_aix_compat() {
    AIX_C_LOCALE.store(true, std::sync::atomic::Ordering::Relaxed);
}

pub fn is_utf8_locale() -> bool {
    if AIX_C_LOCALE.load(std::sync::atomic::Ordering::Relaxed) {
        return false;
    }
    static UTF8: OnceLock<bool> = OnceLock::new();
    *UTF8.get_or_init(|| {
        if let Ok(out) = std::process::Command::new("locale")
            .arg("charmap")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
        {
            if out.status.success() {
                let cs = String::from_utf8_lossy(&out.stdout).to_ascii_uppercase();
                let cs = cs.trim();
                if cs.contains("UTF-8") || cs.contains("UTF8") {
                    return true;
                }
                if !cs.is_empty() {
                    return false;
                }
            }
        }
        for var in ["LC_ALL", "LC_CTYPE", "LANG"] {
            if let Ok(v) = std::env::var(var) {
                if v.is_empty() {
                    continue;
                }
                let u = v.to_ascii_uppercase();
                return u.contains("UTF-8") || u.contains("UTF8");
            }
        }
        false
    })
}

fn unibyte_locale() -> bool {
    !is_utf8_locale()
}

// quotearg: faithful port of quotearg_buffer_restyled for the styles
// pathchk needs (shell_escape+colon, shell_escape_always, locale).
// ------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum QStyle {
    /// Resolved shell_always_quoting_style (all shell styles resolve
    /// to this inside quotearg_buffer_restyled).
    ShellAlways,
    /// c_quoting_style (single-quote restyle).
    CQuote,
    /// locale_quoting_style.
    Locale,
}

struct QState {
    out: Vec<u8>,
    elide: bool,
    style: QStyle,
    escaping: bool,
    pending_shell_escape_end: bool,
    encountered_single_quote: bool,
    all_compat: bool,
    unibyte: bool,
    qtt_colon: bool,
}

impl QState {
    #[inline]
    fn store(&mut self, c: u8) {
        self.out.push(c);
    }

    /// START_ESC — Err means C `goto force_outer_quoting_style`.
    fn start_esc(&mut self) -> Result<(), ()> {
        if self.elide {
            return Err(());
        }
        self.escaping = true;
        if self.style == QStyle::ShellAlways && !self.pending_shell_escape_end {
            self.store(b'\'');
            self.store(b'$');
            self.store(b'\'');
            self.pending_shell_escape_end = true;
        }
        self.store(b'\\');
        Ok(())
    }

    /// END_ESC — runs before every store_c.
    fn end_esc(&mut self) {
        if self.pending_shell_escape_end && !self.escaping {
            self.store(b'\'');
            self.store(b'\'');
            self.pending_shell_escape_end = false;
        }
    }
}

/// UTF-8 quote marks for locale_quoting_style (gettext_quote fallback).
fn locale_quotes() -> (&'static [u8], &'static [u8]) {
    if is_utf8_locale() {
        ("\u{2018}".as_bytes(), "\u{2019}".as_bytes())
    } else {
        (b"'", b"'")
    }
}

/// scan one char / multibyte sequence: (length, printable)
fn scan_mb(arg: &[u8], i: usize, unibyte: bool) -> (usize, bool) {
    if unibyte {
        let c = arg[i];
        return (1, (0x20..=0x7e).contains(&c));
    }
    let rest = &arg[i..];
    match std::str::from_utf8(rest) {
        Ok(s) => {
            let ch = s.chars().next().unwrap();
            (ch.len_utf8(), is_c32print(ch))
        }
        Err(e) => {
            let v = e.valid_up_to();
            if v > 0 {
                let ch = std::str::from_utf8(&rest[..v])
                    .unwrap()
                    .chars()
                    .next()
                    .unwrap();
                (ch.len_utf8(), is_c32print(ch))
            } else {
                (1, false)
            }
        }
    }
}

/// gnulib c32isprint on glibc/Linux resolves to the system iswprint(3)
/// under the (already set) locale.
fn is_c32print(ch: char) -> bool {
    !ch.is_control()
}

/// Result of one quotearg_buffer_restyled pass: output bytes plus the
/// state variables that persist across C's `goto process_input`
/// re-run (pending_shell_escape_end, encountered_single_quote,
/// all_c_and_shell_quote_compat are declared before the label in
/// coreutils 9.4's quotearg.c and therefore carry over).
#[derive(Default)]
pub struct QResult {
    out: Vec<u8>,
    pending_end: bool,
    all_compat: bool,
    encountered_sq: bool,
}

/// One pass of quotearg_buffer_restyled.
/// `pending0` seeds pending_shell_escape_end (nonzero only on the
/// C-faithful re-run after the single-quote scan pass).
/// Err(()) == C `goto force_outer_quoting_style`.
fn quotearg_pass(
    arg: &[u8],
    elide: bool,
    style: QStyle,
    qtt_colon: bool,
    pending0: bool,
) -> Result<QResult, ()> {
    let n = arg.len();
    let (left_quote, right_quote) = if style == QStyle::Locale {
        locale_quotes()
    } else {
        (&b"'"[..], &b"'"[..])
    };
    // quote_string: c/shell styles use "'" (shell) or "\"" (c);
    // locale uses right_quote.
    let quote_string: &[u8] = match style {
        QStyle::CQuote => b"\"",
        QStyle::Locale => right_quote,
        _ => b"'",
    };
    // is_shell: C `quoting_style == shell_always_quoting_style` after
    // style resolution — true for both ShellAlways and CQuote? No:
    // CQuote is the literal c_quoting_style, not shell_always.
    let is_shell = style == QStyle::ShellAlways;

    let mut q = QState {
        out: Vec::new(),
        elide,
        style,
        escaping: false,
        pending_shell_escape_end: pending0,
        encountered_single_quote: false,
        all_compat: true,
        unibyte: unibyte_locale(),
        qtt_colon,
    };

    // ---- style-resolution switch ----
    match style {
        QStyle::CQuote => {
            if !elide {
                q.store(b'"');
            }
        }
        QStyle::Locale => {
            if !elide {
                for &b in left_quote {
                    q.store(b);
                }
            }
        }
        QStyle::ShellAlways => {
            if !elide {
                q.store(b'\'');
            }
        }
    }

    let mut i = 0usize;
    while i < n {
        q.escaping = false;
        let mut is_right_quote = false;
        // backslash_escapes && style != shell_always && quote_string_len
        // && memeq(arg+i, quote_string)
        if style != QStyle::ShellAlways
            && !quote_string.is_empty()
            && arg[i..].starts_with(quote_string)
        {
            if elide {
                return Err(());
            }
            is_right_quote = true;
        }

        let c = arg[i];
        let mut compat = false;
        let mut esc: Option<u8> = None;
        let mut mb: Option<(usize, bool)> = None;
        let mut pre: Option<&'static [u8]> = None;

        match c {
            0 => {
                q.start_esc()?;
                if style != QStyle::ShellAlways && i + 1 < n && arg[i + 1].is_ascii_digit() {
                    q.store(b'0');
                    q.store(b'0');
                }
                // c = '0' → store_c stores '0' after the escape prefix
                q.end_esc();
                q.store(b'0');
                if !compat {
                    q.all_compat = false;
                }
                i += 1;
                continue;
            }
            b'?' => {
                // trigraph split only for c_quoting_style with
                // QA_SPLIT_TRIGRAPHS — never set for our callers.
                if is_shell && elide {
                    return Err(());
                }
            }
            0x07 => esc = Some(b'a'),
            0x08 => esc = Some(b'b'),
            0x0c => esc = Some(b'f'),
            b'\n' => {
                if is_shell && elide {
                    return Err(());
                }
                esc = Some(b'n');
            }
            b'\r' => {
                if is_shell && elide {
                    return Err(());
                }
                esc = Some(b'r');
            }
            b'\t' => {
                if is_shell && elide {
                    return Err(());
                }
                esc = Some(b't');
            }
            0x0b => esc = Some(b'v'),
            b'\\' => {
                if is_shell {
                    if elide {
                        return Err(());
                    }
                    // goto store_c: raw backslash
                } else {
                    esc = Some(b'\\');
                }
            }
            b'{' | b'}' => {
                if n == 1 {
                    // isolated → falls into #/~ group → i==0 →
                    // space/special group
                    compat = true;
                    if is_shell && elide {
                        return Err(());
                    }
                }
            }
            b'#' | b'~' => {
                if i == 0 {
                    compat = true;
                    if is_shell && elide {
                        return Err(());
                    }
                }
            }
            b' ' => {
                compat = true;
                if is_shell && elide {
                    return Err(());
                }
            }
            b'!' | b'"' | b'$' | b'&' | b'(' | b')' | b'*' | b';' | b'<' | b'=' | b'>' | b'['
            | b'^' | b'`' | b'|' => {
                if is_shell && elide {
                    return Err(());
                }
            }
            b'\'' => {
                q.encountered_single_quote = true;
                compat = true;
                if is_shell {
                    if elide {
                        return Err(());
                    }
                    pre = Some(b"'\\'");
                    q.pending_shell_escape_end = false;
                }
            }
            b'%'
            | b'+'
            | b','
            | b'-'
            | b'.'
            | b'/'
            | b'0'..=b'9'
            | b'A'..=b'Z'
            | b']'
            | b'_'
            | b'a'..=b'z'
            | b':' => {
                compat = true;
            }
            _ => {
                mb = Some(scan_mb(arg, i, q.unibyte));
            }
        }

        if let Some((m, printable)) = mb {
            compat = printable;
            if 1 < m || (!printable) {
                // multibyte sequence or unprintable unibyte char
                let ilim = i + m;
                let mut j = i;
                let mut cc = arg[j];
                loop {
                    if !printable {
                        q.start_esc()?;
                        q.store(b'0' + (cc >> 6));
                        q.store(b'0' + ((cc >> 3) & 7));
                        cc = b'0' + (cc & 7);
                    } else if is_right_quote {
                        q.store(b'\\');
                        is_right_quote = false;
                    }
                    if ilim <= j + 1 {
                        break;
                    }
                    q.end_esc();
                    q.store(cc);
                    j += 1;
                    cc = arg[j];
                }
                q.end_esc();
                q.store(cc);
                if !compat {
                    q.all_compat = false;
                }
                i = j + 1;
                continue;
            }
        }

        // quote_these_too escape: consulted when
        // ((backslash_escapes && style != shell_always) || elide)
        // && quote_these_too && bit(c).  backslash_escapes and
        // quote_string_len are always true for our styles; only ':'
        // is ever flagged.
        if !is_right_quote && (!is_shell || elide) && q.qtt_colon && c == b':' {
            q.start_esc()?;
            q.end_esc();
            q.store(b':');
            if !compat {
                q.all_compat = false;
            }
            i += 1;
            continue;
        }

        if let Some(p) = pre {
            for &b in p {
                q.store(b);
            }
        }
        if esc.is_some() {
            q.start_esc()?;
        }
        q.end_esc();
        q.store(esc.unwrap_or(c));
        if !compat {
            q.all_compat = false;
        }
        i += 1;
    }

    if q.out.is_empty() && is_shell && elide {
        return Err(());
    }

    // closing quote_string
    if !elide {
        for &b in quote_string {
            q.store(b);
        }
    }
    Ok(QResult {
        out: q.out,
        pending_end: q.pending_shell_escape_end,
        all_compat: q.all_compat,
        encountered_sq: q.encountered_single_quote,
    })
}

/// Non-elide shell_always pass with the C-faithful single-quote
/// handling: a scan pass detects whether every character is compatible
/// with both C and shell quoting; if so the result is restyled to
/// c_quoting_style, otherwise the pass re-runs with
/// pending_shell_escape_end carried over from the scan.
fn quotearg_shell_full(arg: &[u8], qtt_colon: bool) -> Vec<u8> {
    let r = quotearg_pass(arg, false, QStyle::ShellAlways, qtt_colon, false).unwrap_or_default();
    if !r.encountered_sq {
        return r.out;
    }
    if r.all_compat {
        return quotearg_pass(arg, false, QStyle::CQuote, qtt_colon, false)
            .map(|x| x.out)
            .unwrap_or_default();
    }
    quotearg_pass(arg, false, QStyle::ShellAlways, qtt_colon, r.pending_end)
        .map(|x| x.out)
        .unwrap_or_default()
}

/// quotef(): shell-escape quoting with ':' in quote_these_too.
/// Used for file-name diagnostics (coreutils quotef).
pub fn quotef(name: &[u8]) -> Vec<u8> {
    match quotearg_pass(name, true, QStyle::ShellAlways, true, false) {
        Ok(v) => v.out,
        Err(()) => quotearg_shell_full(name, false),
    }
}

/// quoteaf(): shell_escape_always_quoting_style — always '…' quoted,
/// restyled to "…" when a single quote is the only problem.
pub fn quoteaf(name: &[u8]) -> Vec<u8> {
    quotearg_shell_full(name, false)
}

/// quote(): locale_quoting_style — always quoted, C-style escapes.
pub fn quote_locale(name: &[u8]) -> Vec<u8> {
    quotearg_pass(name, false, QStyle::Locale, false, false)
        .map(|x| x.out)
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// canonicalize_filename_mode — faithful port of gnulib lib/canonicalize.c
// (coreutils 9.4).  Linux: FILE_SYSTEM_PREFIX_LEN == 0 and
// DOUBLE_SLASH_IS_DISTINCT_ROOT == false.
// ---------------------------------------------------------------------------

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;

pub const CAN_EXISTING: u8 = 0;
pub const CAN_ALL_BUT_LAST: u8 = 1;
pub const CAN_MISSING: u8 = 2;
pub const CAN_NOLINKS: u8 = 4;
pub const CAN_MODE_MASK: u8 = CAN_EXISTING | CAN_ALL_BUT_LAST | CAN_MISSING;

const EINVAL: i32 = 22;
const ENOENT: i32 = 2;
const ELOOP: i32 = 40;

fn os(b: &[u8]) -> &OsStr {
    OsStr::from_bytes(b)
}

/// file_accessible: faccessat(F_OK, AT_EACCESS) — follows symlinks.
/// Returns Err(errno) on failure like the C errno side effect.
fn accessible_errno(path: &[u8]) -> Result<(), i32> {
    match std::fs::metadata(os(path)) {
        Ok(_) => Ok(()),
        Err(e) => Err(e.raw_os_error().unwrap_or(1)),
    }
}

/// suffix_requires_dir_check: END is the remainder of input after the
/// current component (starts at '/' or is empty).
fn suffix_requires_dir_check(end: &[u8]) -> bool {
    let mut i = 0;
    while i < end.len() && end[i] == b'/' {
        while i < end.len() && end[i] == b'/' {
            i += 1;
        }
        if i >= end.len() {
            return true; // trailing "/"
        }
        if end[i] == b'.' {
            i += 1;
            if i >= end.len() {
                return true; // trailing "/."
            }
            if end[i] == b'.' && (i + 1 >= end.len() || end[i + 1] == b'/') {
                return true; // "/.." component
            }
        } else {
            return false;
        }
    }
    false
}

/// dir_check: append "/." and test accessibility — fails ENOTDIR on files.
fn dir_check_errno(rname: &[u8]) -> Result<(), i32> {
    let mut p = rname.to_vec();
    p.extend_from_slice(b"/.");
    accessible_errno(&p)
}

/// (dev, ino) of the parent directory for loop detection.
fn parent_stat(rname: &[u8], comp_len: usize) -> Option<(u64, u64)> {
    let parent = &rname[..rname.len() - comp_len];
    let parent = if parent.is_empty() {
        b".".as_slice()
    } else {
        parent
    };
    std::fs::metadata(os(parent))
        .ok()
        .map(|m| (m.dev(), m.ino()))
}

/// Port of canonicalize_filename_mode_stk.
pub fn canonicalize(name: &[u8], can_mode: u8) -> std::io::Result<Vec<u8>> {
    let can_exist = can_mode & CAN_MODE_MASK;
    // C names this `logical`; it is true when CAN_NOLINKS is set.
    let logical = can_mode & CAN_NOLINKS != 0;

    if name.is_empty() {
        return Err(std::io::Error::from_raw_os_error(ENOENT));
    }

    // rname: resolved prefix (dest == rname.len()); rest: unparsed input.
    let mut rname: Vec<u8>;
    let mut rest: Vec<u8>;
    let prefix_len = 0usize; // FILE_SYSTEM_PREFIX_LEN == 0 on Linux

    if name[0] == b'/' {
        rname = vec![b'/'];
        rest = name.to_vec();
    } else {
        let cwd = std::env::current_dir()
            .map_err(|e| std::io::Error::from_raw_os_error(e.raw_os_error().unwrap_or(1)))?;
        rname = cwd.as_os_str().as_bytes().to_vec();
        rest = name.to_vec();
    }

    let mut num_links = 0u32;
    let mut seen: std::collections::HashSet<(Vec<u8>, u64, u64)> = std::collections::HashSet::new();

    loop {
        // skip separators
        let mut s = 0;
        while s < rest.len() && rest[s] == b'/' {
            s += 1;
        }
        if s >= rest.len() {
            break;
        }
        rest.drain(..s);
        // find end of component
        let mut e = 0;
        while e < rest.len() && rest[e] != b'/' {
            e += 1;
        }
        let comp = rest[..e].to_vec();
        let after = rest[e..].to_vec(); // C's `end`
        let startlen = comp.len();

        if startlen == 0 {
            break;
        } else if comp == b"." {
            rest.drain(..e);
        } else if comp == b".." {
            if rname.len() > prefix_len + 1 {
                let mut d = rname.len() - 1;
                while d > 0 && rname[d - 1] != b'/' {
                    d -= 1;
                }
                rname.truncate(d);
            }
            rest.drain(..e);
        } else {
            // append component
            if !rname.ends_with(b"/") {
                rname.push(b'/');
            }
            rname.extend_from_slice(&comp);

            // readlink unless NOLINKS; Err(errno) mirrors C's n < 0.
            let link_result: Result<Vec<u8>, i32> = if !logical {
                match std::fs::read_link(os(&rname)) {
                    Ok(t) => Ok(t.as_os_str().as_bytes().to_vec()),
                    Err(err) => Err(err.raw_os_error().unwrap_or(0)),
                }
            } else {
                Err(0) // n stays -1; errno value unused on this path
            };

            match link_result {
                Ok(target) => {
                    if num_links < 20 {
                        num_links += 1;
                    } else if let Some((dev, ino)) = parent_stat(&rname, startlen) {
                        if !seen.insert((rest.clone(), dev, ino)) {
                            if can_exist == CAN_MISSING {
                                rest.drain(..e);
                                continue;
                            }
                            return Err(std::io::Error::from_raw_os_error(ELOOP));
                        }
                    }
                    // splice target ++ after into rest
                    let mut newrest = target;
                    newrest.extend_from_slice(&after);
                    rest = newrest;
                    if rest.first() == Some(&b'/') {
                        // absolute symlink target
                        rname.clear();
                        rname.push(b'/');
                    } else {
                        // relative: back up to previous component
                        if rname.len() > prefix_len + 1 {
                            let mut d = rname.len() - 1;
                            while d > 0 && rname[d - 1] != b'/' {
                                d -= 1;
                            }
                            rname.truncate(d);
                        }
                    }
                }
                Err(mut errno) => {
                    // Existence check — mirrors C lines 417-426, where the
                    // middle operand mutates errno before the tail test.
                    let mid = if can_exist == CAN_MISSING {
                        true
                    } else if suffix_requires_dir_check(&after) {
                        match dir_check_errno(&rname) {
                            Ok(()) => true,
                            Err(e) => {
                                errno = e;
                                false
                            }
                        }
                    } else if !logical {
                        errno == EINVAL
                    } else if !after.is_empty() {
                        true // *end != 0
                    } else {
                        match accessible_errno(&rname) {
                            Ok(()) => true,
                            Err(e) => {
                                errno = e;
                                false
                            }
                        }
                    };
                    let tail = can_exist == CAN_ALL_BUT_LAST
                        && errno == ENOENT
                        && after.iter().find(|&&b| b != b'/').is_none();
                    if !(can_exist == CAN_MISSING || mid || tail) {
                        return Err(std::io::Error::from_raw_os_error(if errno != 0 {
                            errno
                        } else {
                            ENOENT
                        }));
                    }
                    rest.drain(..e);
                }
            }
        }
    }

    if rname.len() > prefix_len + 1 && rname.last() == Some(&b'/') {
        rname.pop();
    }
    Ok(rname)
}

// ---------------------------------------------------------------------------
// realpath_canon / path_prefix / relpath — ports of src/realpath.c helpers
// ---------------------------------------------------------------------------

/// In -L (logical) mode canonicalize twice; second pass resolves links.
pub fn realpath_canon(fname: &[u8], can_mode: u8, logical: bool) -> std::io::Result<Vec<u8>> {
    let r = canonicalize(fname, can_mode)?;
    if logical {
        return canonicalize(&r, can_mode & !CAN_NOLINKS);
    }
    Ok(r)
}

/// path_prefix: is canonical `prefix` a parent-or-equal of `path`?
pub fn path_prefix(prefix: &[u8], path: &[u8]) -> bool {
    let p = if prefix.is_empty() {
        prefix
    } else {
        &prefix[1..]
    };
    let q = if path.is_empty() { path } else { &path[1..] };
    if p.is_empty() {
        return q.first() != Some(&b'/');
    }
    if p.len() == 1 && p[0] == b'/' {
        return q.first() == Some(&b'/');
    }
    let mut i = 0;
    while i < p.len() && i < q.len() && p[i] == q[i] {
        i += 1;
    }
    i == p.len() && (i == q.len() || q[i] == b'/')
}

/// path_common_prefix: length of longest common prefix matching whole
/// components.  Returns 0 on no match.
fn path_common_prefix(path1: &[u8], path2: &[u8]) -> usize {
    if (path1.get(1) == Some(&b'/')) != (path2.get(1) == Some(&b'/')) {
        return 0;
    }
    let mut i = 0;
    let mut ret = 0;
    while i < path1.len() && i < path2.len() && path1[i] == path2[i] {
        if path1[i] == b'/' {
            ret = i + 1;
        }
        i += 1;
    }
    if (i == path1.len() && i == path2.len())
        || (i == path1.len() && path2.get(i) == Some(&b'/'))
        || (i == path2.len() && path1.get(i) == Some(&b'/'))
    {
        ret = i;
    }
    ret
}

/// relpath: express canonical `fname` relative to canonical `reldir`.
/// None when there is no common prefix (C: relpath returns false).
pub fn relpath(can_fname: &[u8], can_reldir: &[u8]) -> Option<Vec<u8>> {
    let common = path_common_prefix(can_reldir, can_fname);
    if common == 0 {
        return None;
    }
    let mut relto = &can_reldir[common..];
    let mut fname = &can_fname[common..];
    if relto.first() == Some(&b'/') {
        relto = &relto[1..];
    }
    if fname.first() == Some(&b'/') {
        fname = &fname[1..];
    }
    let mut out = Vec::new();
    if !relto.is_empty() {
        out.extend_from_slice(b"..");
        for &b in relto {
            if b == b'/' {
                out.extend_from_slice(b"/..");
            }
        }
        if !fname.is_empty() {
            out.push(b'/');
            out.extend_from_slice(fname);
        }
    } else if fname.is_empty() {
        out.push(b'.');
    } else {
        out.extend_from_slice(fname);
    }
    Some(out)
}

/// Whether LC_MESSAGES resolves to an English locale. GNU suppresses
/// the --help "Report any translation bugs" line for en_* locales only.
/// Uses `locale` so invalid locale names fall back to "C" exactly like
/// setlocale(LC_ALL, "").
pub fn lc_messages_is_en() -> bool {
    use std::sync::OnceLock;
    static EN: OnceLock<bool> = OnceLock::new();
    *EN.get_or_init(|| {
        let Ok(out) = std::process::Command::new("locale")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
        else {
            return false;
        };
        if !out.status.success() {
            return false;
        }
        let s = String::from_utf8_lossy(&out.stdout);
        s.lines().any(|l| {
            l.strip_prefix("LC_MESSAGES=")
                .map(|v| v.trim().trim_matches('"').starts_with("en_"))
                .unwrap_or(false)
        })
    })
}
