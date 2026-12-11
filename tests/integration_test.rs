use pretty_assertions::assert_eq;
use sigmaos_realpath::realpath;
use std::fs;

#[test]
fn resolves_dotdot() {
    let p = realpath("/tmp/../etc/hostname", false).unwrap();
    assert_eq!(p, "/etc/hostname");
}

#[test]
fn resolves_symlink() {
    let dir = std::env::temp_dir().join(format!("sigrp-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let t = dir.join("t");
    let l = dir.join("l");
    fs::write(&t, b"x").unwrap();
    std::os::unix::fs::symlink(&t, &l).unwrap();
    let r = realpath(l.to_str().unwrap(), false).unwrap();
    assert!(r.ends_with("/t"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn missing_ok_allows_missing() {
    assert!(realpath("/tmp/sig-absent-xyz/file", true).is_ok());
    assert!(realpath("/tmp/sig-absent-xyz/file", false).is_err());
}
