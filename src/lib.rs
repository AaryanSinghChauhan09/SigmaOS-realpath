//! realpath — print the resolved absolute file name.
#![forbid(unsafe_code)]

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

/// Resolve `path` to an absolute canonical path, resolving symlinks.
/// Missing components are tolerated when `missing_ok`.
pub fn realpath(path: &str, missing_ok: bool) -> io::Result<String> {
    let p = Path::new(path);
    if p.is_absolute() {
        resolve_components(p, missing_ok)
    } else {
        let cwd = std::env::current_dir()?;
        resolve_components(&cwd.join(p), missing_ok)
    }
}

fn resolve_components(path: &Path, missing_ok: bool) -> io::Result<String> {
    // iterative symlink resolution
    let mut cur = PathBuf::new();
    let mut stack: Vec<std::ffi::OsString> = Vec::new();
    for c in path.components() {
        match c {
            Component::RootDir => cur.push("/"),
            Component::CurDir => {}
            Component::ParentDir => {
                // Lexically cancel the previous unresolved component;
                // only pop the resolved prefix when stack is empty.
                if stack.pop().is_none() {
                    cur.pop();
                }
            }
            Component::Normal(s) => stack.push(s.to_os_string()),
            Component::Prefix(_) => {}
        }
    }
    let mut idx = 0usize;
    let mut hops = 0usize;
    while idx < stack.len() {
        hops += 1;
        if hops > 40 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "too many levels of symbolic links",
            ));
        }
        let name = stack[idx].clone();
        let candidate = cur.join(&name);
        match fs::symlink_metadata(&candidate) {
            Ok(md) => {
                if md.file_type().is_symlink() {
                    let target = fs::read_link(&candidate)?;
                    // rebuild stack: target components + remaining
                    let mut newstack: Vec<std::ffi::OsString> = Vec::new();
                    if target.is_absolute() {
                        cur = PathBuf::from("/");
                        for c in target.components() {
                            if let Component::Normal(s) = c {
                                newstack.push(s.to_os_string());
                            }
                        }
                    } else {
                        for c in target.components() {
                            match c {
                                Component::Normal(s) => newstack.push(s.to_os_string()),
                                Component::ParentDir => {
                                    // pop last pushed or cur
                                    if let Some(last) = newstack.pop() {
                                        let _ = last;
                                    } else {
                                        cur.pop();
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    newstack.extend(stack[idx + 1..].iter().cloned());
                    stack = newstack;
                    idx = 0;
                    continue;
                }
                cur.push(&name);
                idx += 1;
            }
            Err(e) => {
                if missing_ok {
                    cur.push(&name);
                    idx += 1;
                } else {
                    return Err(e);
                }
            }
        }
    }
    Ok(cur.to_string_lossy().into_owned())
}
