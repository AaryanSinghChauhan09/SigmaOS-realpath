#![forbid(unsafe_code)]
use sigmaos_realpath::realpath;
use std::env;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "--version") {
        println!("Usage: realpath [OPTION]... FILE...\n\nPrint the resolved absolute file name; all but the last\ncomponent must exist.\n\n  -e, --canonicalize-existing  all components of the path must exist\n  -m, --canonicalize-missing  no path components need exist\n  -L, --logical               resolve '..' components before symlinks\n  -P, --physical              resolve symlinks as encountered (default)\n  -q, --quiet                 suppress most error messages\n  -s, --strip                 don't expand symlinks\n  -z, --zero                  end each output line with NUL, not newline\n      --help        display this help and exit\n      --version     output version information and exit");
        return ExitCode::SUCCESS;
    }
    let mut missing_ok = false;
    let mut quiet = false;
    let mut zero = false;
    let mut files: Vec<String> = Vec::new();
    for a in &args {
        match a.as_str() {
            "-e" | "--canonicalize-existing" => missing_ok = false,
            "-m" | "--canonicalize-missing" => missing_ok = true,
            "-q" | "--quiet" => quiet = true,
            "-z" | "--zero" => zero = true,
            "-L" | "--logical" | "-P" | "--physical" | "-s" | "--strip" => {}
            s if s.starts_with('-') && s.len() > 1 => {
                let mut ok = true;
                for c in s[1..].chars() {
                    match c {
                        'e' => missing_ok = false,
                        'm' => missing_ok = true,
                        'q' => quiet = true,
                        'z' => zero = true,
                        'L' | 'P' | 's' => {}
                        _ => ok = false,
                    }
                }
                if !ok {
                    eprintln!("realpath: invalid option -- '{}'", &s[1..2]);
                    eprintln!("Try 'realpath --help' for more information.");
                    return ExitCode::from(1);
                }
            }
            _ => files.push(a.clone()),
        }
    }
    if files.is_empty() {
        eprintln!("realpath: missing operand");
        eprintln!("Try 'realpath --help' for more information.");
        return ExitCode::from(1);
    }
    let mut status = ExitCode::SUCCESS;
    for f in &files {
        match realpath(f, missing_ok) {
            Ok(p) => {
                if zero {
                    print!("{p}\0");
                } else {
                    println!("{p}");
                }
            }
            Err(e) => {
                if !quiet {
                    eprintln!("realpath: {f}: {e}");
                }
                status = ExitCode::from(1);
            }
        }
    }
    status
}
