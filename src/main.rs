//! realpath — print the resolved absolute file name (GNU realpath 9.4).
#![forbid(unsafe_code)]

use sigmaos_realpath::*;
use std::ffi::OsStr;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::sync::OnceLock;

const ENOTDIR: i32 = 20;

static PROG: OnceLock<Vec<u8>> = OnceLock::new();

fn prog() -> &'static [u8] {
    PROG.get().map(|v| v.as_slice()).unwrap_or(b"realpath")
}

/// Insert the --help translation-bugs note like emit_ancillary_info:
/// between the online-help line and "Full documentation", only when
/// LC_MESSAGES is not an English locale.
fn with_translation_note_bytes(mut out: Vec<u8>) -> Vec<u8> {
    if !lc_messages_is_en() {
        let marker = b"\nFull documentation";
        if let Some(i) = out.windows(marker.len()).position(|w| w == marker) {
            let tail = out.split_off(i + 1);
            out.extend_from_slice(
                b"Report any translation bugs to <https://translationproject.org/team/>\n",
            );
            out.extend_from_slice(&tail);
        }
    }
    out
}

const HELP: &str = r#"Usage: %s [OPTION]... FILE...
Print the resolved absolute file name;
all but the last component must exist

  -e, --canonicalize-existing  all components of the path must exist
  -m, --canonicalize-missing   no path components need exist or be a directory
  -L, --logical                resolve '..' components before symlinks
  -P, --physical               resolve symlinks as encountered (default)
  -q, --quiet                  suppress most error messages
      --relative-to=DIR        print the resolved path relative to DIR
      --relative-base=DIR      print absolute paths unless paths below DIR
  -s, --strip, --no-symlinks   don't expand symlinks
  -z, --zero                   end each output line with NUL, not newline
      --help        display this help and exit
      --version     output version information and exit

GNU coreutils online help: <https://www.gnu.org/software/coreutils/>
Full documentation <https://www.gnu.org/software/coreutils/realpath>
or available locally via: info '(coreutils) realpath invocation'
"#;

const VERSION: &str = "\
realpath (GNU coreutils) 9.4\n\
Copyright (C) 2023 Free Software Foundation, Inc.\n\
License GPLv3+: GNU GPL version 3 or later <https://gnu.org/licenses/gpl.html>.\n\
This is free software: you are free to change and redistribute it.\n\
There is NO WARRANTY, to the extent permitted by law.\n\
\n\
Written by Pádraig Brady.\n";

fn stderr_write(b: &[u8]) {
    let _ = std::io::stderr().write_all(b);
}

fn errno_text(e: &std::io::Error) -> Vec<u8> {
    let s = e.to_string();
    match s.rfind(" (os error") {
        Some(i) => s.as_bytes()[..i].to_vec(),
        None => s.into_bytes(),
    }
}

fn errno_of(code: i32) -> std::io::Error {
    std::io::Error::from_raw_os_error(code)
}

/// error(0, errno, "%s", quotef(fname))
fn diag_path_error(fname: &[u8], e: &std::io::Error) {
    let mut m = prog().to_vec();
    m.extend_from_slice(b": ");
    m.extend_from_slice(&quotef(fname));
    m.extend_from_slice(b": ");
    m.extend_from_slice(&errno_text(e));
    m.push(b'\n');
    stderr_write(&m);
}

/// error(EXIT_FAILURE, errno, fmt, ...) then exit(1)
fn fatal_error(msg: &[u8], err: i32) -> ! {
    let mut m = prog().to_vec();
    m.extend_from_slice(b": ");
    m.extend_from_slice(msg);
    m.extend_from_slice(b": ");
    m.extend_from_slice(&errno_text(&errno_of(err)));
    m.push(b'\n');
    stderr_write(&m);
    std::process::exit(1);
}

fn try_help() -> ! {
    let mut m = b"Try '".to_vec();
    m.extend_from_slice(prog());
    m.extend_from_slice(b" --help' for more information.\n");
    stderr_write(&m);
    std::process::exit(1);
}

fn usage_success() -> ! {
    let mut m = HELP.as_bytes().to_vec();
    // substitute %s with argv[0]
    let mut out = Vec::with_capacity(m.len() + prog().len());
    if let Some(i) = m.windows(2).position(|w| w == b"%s") {
        out.extend_from_slice(&m[..i]);
        out.extend_from_slice(prog());
        out.extend_from_slice(&m[i + 2..]);
    } else {
        out.append(&mut m);
    }
    let out = with_translation_note_bytes(out);
    let _ = std::io::stdout().write_all(&out);
    std::process::exit(0);
}

struct Opts {
    can_mode: u8,
    logical: bool,
    verbose: bool,
    use_nuls: bool,
    relative_to: Option<Vec<u8>>,
    relative_base: Option<Vec<u8>>,
    files: Vec<Vec<u8>>,
}

struct LongOpt {
    name: &'static [u8],
    has_arg: bool,
    /// short char, or special codes
    code: i32,
}

const RELATIVE_TO_OPT: i32 = 1000;
const RELATIVE_BASE_OPT: i32 = 1001;

const LONGOPTS: &[LongOpt] = &[
    LongOpt {
        name: b"canonicalize-existing",
        has_arg: false,
        code: b'e' as i32,
    },
    LongOpt {
        name: b"canonicalize-missing",
        has_arg: false,
        code: b'm' as i32,
    },
    LongOpt {
        name: b"relative-to",
        has_arg: true,
        code: RELATIVE_TO_OPT,
    },
    LongOpt {
        name: b"relative-base",
        has_arg: true,
        code: RELATIVE_BASE_OPT,
    },
    LongOpt {
        name: b"quiet",
        has_arg: false,
        code: b'q' as i32,
    },
    LongOpt {
        name: b"strip",
        has_arg: false,
        code: b's' as i32,
    },
    LongOpt {
        name: b"no-symlinks",
        has_arg: false,
        code: b's' as i32,
    },
    LongOpt {
        name: b"zero",
        has_arg: false,
        code: b'z' as i32,
    },
    LongOpt {
        name: b"logical",
        has_arg: false,
        code: b'L' as i32,
    },
    LongOpt {
        name: b"physical",
        has_arg: false,
        code: b'P' as i32,
    },
    LongOpt {
        name: b"help",
        has_arg: false,
        code: -2,
    },
    LongOpt {
        name: b"version",
        has_arg: false,
        code: -3,
    },
];

fn getopt_error(msg: &[u8]) -> ! {
    let mut m = prog().to_vec();
    m.extend_from_slice(b": ");
    m.extend_from_slice(msg);
    m.push(b'\n');
    stderr_write(&m);
    try_help();
}

fn apply_code(opts: &mut Opts, code: i32, arg: Option<Vec<u8>>) {
    match code {
        c if c == b'e' as i32 => {
            opts.can_mode &= !CAN_MODE_MASK;
            opts.can_mode |= CAN_EXISTING;
        }
        c if c == b'm' as i32 => {
            opts.can_mode &= !CAN_MODE_MASK;
            opts.can_mode |= CAN_MISSING;
        }
        c if c == b'L' as i32 => {
            opts.can_mode |= CAN_NOLINKS;
            opts.logical = true;
        }
        c if c == b's' as i32 => {
            opts.can_mode |= CAN_NOLINKS;
            opts.logical = false;
        }
        c if c == b'P' as i32 => {
            opts.can_mode &= !CAN_NOLINKS;
            opts.logical = false;
        }
        c if c == b'q' as i32 => opts.verbose = false,
        c if c == b'z' as i32 => opts.use_nuls = true,
        RELATIVE_TO_OPT => opts.relative_to = arg,
        RELATIVE_BASE_OPT => opts.relative_base = arg,
        -2 => usage_success(),
        -3 => {
            let _ = std::io::stdout().write_all(VERSION.as_bytes());
            std::process::exit(0);
        }
        _ => unreachable!(),
    }
}

fn parse_args(args: &[Vec<u8>]) -> Opts {
    let mut opts = Opts {
        can_mode: CAN_ALL_BUT_LAST,
        logical: false,
        verbose: true,
        use_nuls: false,
        relative_to: None,
        relative_base: None,
        files: Vec::new(),
    };
    let mut i = 0;
    let mut options = true;
    while i < args.len() {
        let a = &args[i];
        if options && a.as_slice() == b"--" {
            options = false;
        } else if options && a.len() > 2 && a[0] == b'-' && a[1] == b'-' {
            // long option
            let body = &a[2..];
            let eq = body.iter().position(|&b| b == b'=');
            let (name, inline_arg) = match eq {
                Some(p) => (&body[..p], Some(body[p + 1..].to_vec())),
                None => (body, None),
            };
            if name.is_empty() {
                let msg = b"unrecognized option '--'".to_vec();
                getopt_error(&msg);
            }
            // exact match first
            let mut found: Option<&LongOpt> = LONGOPTS.iter().find(|o| o.name == name);
            if found.is_none() {
                // unique prefix
                let matches: Vec<&LongOpt> = LONGOPTS
                    .iter()
                    .filter(|o| o.name.len() > name.len() && o.name.starts_with(name))
                    .collect();
                if matches.len() == 1 {
                    found = Some(matches[0]);
                } else if matches.len() > 1 {
                    let mut msg = b"option '--".to_vec();
                    msg.extend_from_slice(name);
                    msg.extend_from_slice(b"' is ambiguous; possibilities:");
                    for m in &matches {
                        msg.extend_from_slice(b" '--");
                        msg.extend_from_slice(m.name);
                        msg.push(b'\'');
                    }
                    getopt_error(&msg);
                }
            }
            match found {
                None => {
                    let mut msg = b"unrecognized option '--".to_vec();
                    msg.extend_from_slice(name);
                    msg.push(b'\'');
                    getopt_error(&msg);
                }
                Some(o) => {
                    let arg = if o.has_arg {
                        match inline_arg {
                            Some(v) => Some(v),
                            None => {
                                i += 1;
                                if i >= args.len() {
                                    let mut msg = b"option '--".to_vec();
                                    msg.extend_from_slice(o.name);
                                    msg.extend_from_slice(b"' requires an argument");
                                    getopt_error(&msg);
                                }
                                Some(args[i].clone())
                            }
                        }
                    } else {
                        if inline_arg.is_some() {
                            // getopt: "option '--quiet' doesn't allow an argument"
                            let mut msg = b"option '--".to_vec();
                            msg.extend_from_slice(o.name);
                            msg.extend_from_slice(b"' doesn't allow an argument");
                            getopt_error(&msg);
                        }
                        None
                    };
                    apply_code(&mut opts, o.code, arg);
                }
            }
        } else if options && a.len() > 1 && a[0] == b'-' {
            // short option cluster
            for &c in &a[1..] {
                match c {
                    b'e' | b'm' | b'L' | b'P' | b'q' | b's' | b'z' => {
                        apply_code(&mut opts, c as i32, None)
                    }
                    _ => {
                        let mut msg = b"invalid option -- '".to_vec();
                        msg.push(c);
                        msg.push(b'\'');
                        getopt_error(&msg);
                    }
                }
            }
        } else {
            opts.files.push(a.clone());
        }
        i += 1;
    }
    opts
}

/// isdir(): stat + S_ISDIR; on stat error, fatal "cannot stat %s".
fn isdir(path: &[u8]) -> bool {
    match std::fs::metadata(OsStr::from_bytes(path)) {
        Ok(md) => md.is_dir(),
        Err(e) => {
            let mut m = prog().to_vec();
            m.extend_from_slice(b": cannot stat ");
            m.extend_from_slice(&quoteaf(path));
            m.extend_from_slice(b": ");
            m.extend_from_slice(&errno_text(&e));
            m.push(b'\n');
            stderr_write(&m);
            std::process::exit(1);
        }
    }
}

fn process_path(
    fname: &[u8],
    opts: &Opts,
    can_relative_to: &Option<Vec<u8>>,
    can_relative_base: &Option<Vec<u8>>,
) -> bool {
    match realpath_canon(fname, opts.can_mode, opts.logical) {
        Err(e) => {
            if opts.verbose {
                diag_path_error(fname, &e);
            }
            false
        }
        Ok(can) => {
            let mut out;
            if can_relative_to.is_none()
                || (can_relative_base.is_some()
                    && !path_prefix(can_relative_base.as_ref().unwrap(), &can))
            {
                out = can;
            } else {
                match relpath(&can, can_relative_to.as_ref().unwrap()) {
                    Some(r) => out = r,
                    None => out = can,
                }
            }
            out.push(if opts.use_nuls { 0 } else { b'\n' });
            let mut stdout = std::io::stdout().lock();
            if let Err(e) = stdout.write_all(&out) {
                let mut m = prog().to_vec();
                m.extend_from_slice(b": write error: ");
                m.extend_from_slice(&errno_text(&e));
                m.push(b'\n');
                stderr_write(&m);
                std::process::exit(1);
            }
            true
        }
    }
}

fn main() {
    let argv: Vec<Vec<u8>> = std::env::args_os()
        .map(|a| a.as_os_str().as_bytes().to_vec())
        .collect();
    let _ = PROG.set(if argv.is_empty() {
        b"realpath".to_vec()
    } else {
        argv[0].clone()
    });
    let args: Vec<Vec<u8>> = argv.iter().skip(1).cloned().collect();
    let opts = parse_args(&args);

    if opts.files.is_empty() {
        let mut m = prog().to_vec();
        m.extend_from_slice(b": missing operand\n");
        stderr_write(&m);
        try_help();
    }

    // --relative-base implies --relative-to
    let mut relative_to = opts.relative_to.clone();
    let relative_base = opts.relative_base.clone();
    let to_from_base = relative_to.is_none() && relative_base.is_some();
    if to_from_base {
        relative_to = relative_base.clone();
    }

    let need_dir = (opts.can_mode & CAN_MODE_MASK) == CAN_EXISTING;

    let mut can_relative_to: Option<Vec<u8>> = None;
    if let Some(rt) = &relative_to {
        match realpath_canon(rt, opts.can_mode, opts.logical) {
            Err(e) => {
                let mut m = prog().to_vec();
                m.extend_from_slice(b": ");
                m.extend_from_slice(&quotef(rt));
                m.extend_from_slice(b": ");
                m.extend_from_slice(&errno_text(&e));
                m.push(b'\n');
                stderr_write(&m);
                std::process::exit(1);
            }
            Ok(c) => {
                if need_dir && !isdir(&c) {
                    fatal_error(&quotef(rt), ENOTDIR);
                }
                can_relative_to = Some(c);
            }
        }
    }

    let mut can_relative_base: Option<Vec<u8>> = None;
    if to_from_base {
        can_relative_base = can_relative_to.clone();
    } else if let Some(rb) = &relative_base {
        match realpath_canon(rb, opts.can_mode, opts.logical) {
            Err(e) => {
                let mut m = prog().to_vec();
                m.extend_from_slice(b": ");
                m.extend_from_slice(&quotef(rb));
                m.extend_from_slice(b": ");
                m.extend_from_slice(&errno_text(&e));
                m.push(b'\n');
                stderr_write(&m);
                std::process::exit(1);
            }
            Ok(base) => {
                if need_dir && !isdir(&base) {
                    fatal_error(&quotef(rb), ENOTDIR);
                }
                // --relative-to is a no-op if it does not have
                // --relative-base as a prefix
                if path_prefix(&base, can_relative_to.as_ref().unwrap()) {
                    can_relative_base = Some(base);
                } else {
                    can_relative_base = can_relative_to.clone();
                    can_relative_to = None;
                }
            }
        }
    }

    let mut ok = true;
    for f in &opts.files {
        ok &= process_path(f, &opts, &can_relative_to, &can_relative_base);
    }
    std::process::exit(if ok { 0 } else { 1 });
}
