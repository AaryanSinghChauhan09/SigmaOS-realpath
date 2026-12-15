use pretty_assertions::assert_eq;
use sigmaos_realpath::*;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn tmpdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sigrp-{}-{}", std::process::id(), tag));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn canonicalize_basic() {
    let r = canonicalize(b"/tmp/../etc/hostname", CAN_ALL_BUT_LAST).unwrap();
    assert_eq!(r, b"/etc/hostname");
    let r = canonicalize(b"//tmp//x/./y/..", CAN_MISSING).unwrap();
    assert_eq!(r, b"/tmp/x");
}

#[test]
fn canonicalize_modes() {
    assert!(canonicalize(b"/definitely/missing/x", CAN_ALL_BUT_LAST).is_err());
    assert!(canonicalize(b"/definitely-missing-xyz", CAN_ALL_BUT_LAST).is_ok());
    assert!(canonicalize(b"/definitely/missing/x", CAN_MISSING).is_ok());
    assert!(canonicalize(b"/definitely-missing-xyz", CAN_EXISTING).is_err());
    assert!(canonicalize(b"/etc/hostname/x", CAN_ALL_BUT_LAST).is_err()); // ENOTDIR
}

#[test]
fn canonicalize_symlinks() {
    let d = tmpdir("sym");
    let t = d.join("t");
    let l = d.join("l");
    fs::write(&t, b"x").unwrap();
    std::os::unix::fs::symlink(&t, &l).unwrap();
    let r = canonicalize(l.as_os_str().as_bytes(), CAN_ALL_BUT_LAST).unwrap();
    assert!(r.ends_with(b"/t"));
    // NOLINKS keeps the link literal
    let r = canonicalize(l.as_os_str().as_bytes(), CAN_ALL_BUT_LAST | CAN_NOLINKS).unwrap();
    assert!(r.ends_with(b"/l"));
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn canonicalize_dotdot_through_symlink() {
    let d = tmpdir("dd");
    fs::create_dir_all(d.join("x/y")).unwrap();
    std::os::unix::fs::symlink(d.join("x/y"), d.join("link")).unwrap();
    let p = format!("{}/link/../z", d.display());
    let r = canonicalize(p.as_bytes(), CAN_ALL_BUT_LAST).unwrap();
    // physical: link -> x/y, .. -> x, z last-missing ok
    assert!(
        r.ends_with(b"/x/z"),
        "got {:?}",
        String::from_utf8_lossy(&r)
    );
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn relpath_and_prefix() {
    assert_eq!(relpath(b"/tmp/x", b"/tmp").unwrap(), b"x");
    assert_eq!(relpath(b"/tmp", b"/tmp").unwrap(), b".");
    assert_eq!(
        relpath(b"/etc/hostname", b"/tmp").unwrap(),
        b"../etc/hostname"
    );
    assert_eq!(relpath(b"/a/b/c", b"/a/x/y").unwrap(), b"../../b/c");
    assert!(path_prefix(b"/tmp", b"/tmp/x"));
    assert!(path_prefix(b"/tmp", b"/tmp"));
    assert!(!path_prefix(b"/tmp", b"/tmpfoo"));
    assert!(!path_prefix(b"/var", b"/tmp/x"));
}

// ---------------------------------------------------------------------------
// Binary differential vs /usr/bin/realpath (GNU 9.4), argv[0]-normalized.
// ---------------------------------------------------------------------------

fn shim_dir(bin: &PathBuf, which: &str) -> PathBuf {
    // unique per test to avoid races
    let d = std::env::temp_dir().join(format!(
        "sigrp-shim-{}-{}-{}",
        std::process::id(),
        which,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&d).unwrap();
    if which == "gnu" {
        std::os::unix::fs::symlink("/usr/bin/realpath", d.join("realpath")).unwrap();
    } else {
        fs::copy(bin, d.join("realpath")).unwrap();
    }
    // keep system tools reachable for `locale` etc.
    d
}

fn run_shim(shim: &Path, args: &[&str], cwd: &PathBuf) -> (Vec<u8>, Vec<u8>, i32) {
    let out = Command::new("env")
        .arg("PATH")
        .arg(format!("{}:/usr/bin:/bin", shim.display()))
        .arg("realpath")
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    let code = out.status.code().unwrap_or(-1);
    (out.stdout, out.stderr, code)
}

#[test]
fn differential_matrix() {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_realpath"));
    let work = tmpdir("diff");
    fs::create_dir_all(work.join("x/y")).unwrap();
    fs::write(work.join("f"), b"hi").unwrap();
    std::os::unix::fs::symlink(work.join("x/y"), work.join("link")).unwrap();
    std::os::unix::fs::symlink("loop", work.join("loop")).unwrap();
    std::os::unix::fs::symlink("f", work.join("flink")).unwrap();

    let gshim = shim_dir(&bin, "gnu");
    let oshim = shim_dir(&bin, "our");
    // shim_dir names contain pid+nanos; rename approach won't match norm();
    // instead invoke via env PATH and normalize by regex-free replace of
    // the two shim dirs.
    let gdir = gshim.display().to_string();
    let odir = oshim.display().to_string();

    let cases: Vec<Vec<&str>> = vec![
        vec!["x"],
        vec!["x/y"],
        vec!["link"],
        vec!["link/../y"],
        vec!["."],
        vec![".."],
        vec!["/"],
        vec!["/tmp"],
        vec!["f"],
        vec!["flink"],
        vec!["nope"],
        vec!["nope/x"],
        vec!["nope/../x"],
        vec!["x/../nope"],
        vec!["f/x"],
        vec!["x/"],
        vec!["f/"],
        vec!["nope/"],
        vec!["/etc/hostname/"],
        vec!["-e", "x"],
        vec!["-e", "nope"],
        vec!["-e", "nope/x"],
        vec!["-m", "nope/x"],
        vec!["-m", "nope/../x"],
        vec!["-s", "x"],
        vec!["-s", "nope/x"],
        vec!["-s", "nope/../x"],
        vec!["-s", "link"],
        vec!["-L", "link/../y"],
        vec!["-P", "link/../y"],
        vec!["-L", "-P", "link"],
        vec!["-P", "-L", "link"],
        vec!["-s", "-L", "link/../y"],
        vec!["-L", "-s", "link/../y"],
        vec!["-q", "nope"],
        vec!["-q", "-e", "nope", "x"],
        vec!["-z", "x", "y"],
        vec!["--help"],
        vec!["--version"],
        vec!["--rel"],
        vec!["--canonicalize-e", "x"],
        vec!["--no-symlinks", "x"],
        vec!["--strip", "x"],
        vec!["--phys", "x"],
        vec!["--log", "x"],
        vec!["--xyz"],
        vec!["-Q"],
        vec!["--relative-to"],
        vec!["--relative-base="],
        vec!["-"],
        vec!["--", "-e"],
        vec!["--", "x"],
        vec!["x", "--", "-e"],
        vec!["-es", "x"],
        vec!["-em", "x"],
        vec!["-Lm", "link"],
        vec!["loop"],
        vec!["-m", "loop"],
        vec!["-e", "loop"],
        vec!["--relative-to=/tmp", "x"],
        vec!["--relative-to=/", "/tmp/x"],
        vec!["--relative-to=/etc", "x"],
        vec!["--relative-base=/var", "x"],
        vec!["--relative-base=/tmp", "x"],
        vec!["--relative-to=/tmp", "--relative-base=/tmp", "/tmp/x"],
        vec!["--relative-to=/tmp", "--relative-base=/var", "/tmp/x"],
        vec!["-e", "--relative-to=/etc/hostname", "x"],
        vec!["--relative-to=/nonexistent", "x"],
        vec!["--relative-to=", "x"],
        vec!["x", "--relative-to=/tmp"],
        vec![],
        vec!["-P"],
        vec!["-e", "-m"],
        vec!["-m", "-e", "nope"],
    ];

    let mut fails = 0;
    for args in &cases {
        let argrefs: Vec<&str> = args.to_vec();
        let (gs, ge, gr) = run_shim(&gshim, &argrefs, &work);
        let (os_, oe, or) = run_shim(&oshim, &argrefs, &work);
        let ge = String::from_utf8_lossy(&ge)
            .replace(&gdir, "SHIM")
            .into_bytes();
        let oe = String::from_utf8_lossy(&oe)
            .replace(&odir, "SHIM")
            .into_bytes();
        // --help embeds argv[0] in Usage line too — covered by replace above
        // since stdout also carries it; normalize stdout as well.
        let gs2 = String::from_utf8_lossy(&gs)
            .replace(&gdir, "SHIM")
            .into_bytes();
        let os2 = String::from_utf8_lossy(&os_)
            .replace(&odir, "SHIM")
            .into_bytes();
        if gs2 != os2 || ge != oe || gr != or {
            fails += 1;
            eprintln!(
                "DIFF {:?}\n g: rc={} out={:?} err={:?}\n o: rc={} out={:?} err={:?}",
                args,
                gr,
                &gs2[..gs2.len().min(120)],
                &ge[..ge.len().min(120)],
                or,
                &os2[..os2.len().min(120)],
                &oe[..oe.len().min(120)]
            );
        }
    }
    assert_eq!(fails, 0, "{} differential failures", fails);
    let _ = fs::remove_dir_all(&work);
}
