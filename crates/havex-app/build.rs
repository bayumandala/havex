//! Build script for `havex-app`: embeds the Windows `.ico` resource into `havex-app.exe`
//! so desktop shortcuts, File Explorer, and pinned taskbar entries display the Havex icon.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/icons/havex.ico");
    println!("cargo:rerun-if-changed=build.rs");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    if let Err(err) = embed_windows_icon() {
        println!("cargo:warning=Could not embed Windows exe icon: {err}");
    }
}

fn embed_windows_icon() -> Result<(), String> {
    let manifest_dir = PathBuf::from(
        env::var("CARGO_MANIFEST_DIR").map_err(|e| format!("CARGO_MANIFEST_DIR: {e}"))?,
    );
    let out_dir = PathBuf::from(env::var("OUT_DIR").map_err(|e| format!("OUT_DIR: {e}"))?);
    let ico_path = manifest_dir.join("assets").join("icons").join("havex.ico");
    if !ico_path.is_file() {
        return Err(format!("icon not found at {}", ico_path.display()));
    }

    let rc_exe =
        find_rc_exe().ok_or_else(|| "rc.exe not found in PATH or Windows Kits".to_string())?;
    let rc_file = out_dir.join("havex_icon.rc");
    let res_file = out_dir.join("havex_icon.res");

    // Resource scripts expect doubled backslashes or forward slashes in quoted paths.
    let ico_escaped = ico_path.to_string_lossy().replace('\\', "/");
    let rc_contents = format!("1 ICON \"{ico_escaped}\"\n");
    fs::write(&rc_file, rc_contents).map_err(|e| format!("write .rc: {e}"))?;

    let status = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_file)
        .arg(&rc_file)
        .status()
        .map_err(|e| format!("spawn {}: {e}", rc_exe.display()))?;

    if !status.success() {
        return Err(format!("rc.exe exited with {status}"));
    }

    println!("cargo:rustc-link-arg-bin=havex-app={}", res_file.display());
    Ok(())
}

fn find_rc_exe() -> Option<PathBuf> {
    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc.exe"));
    }

    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86") => "x86",
        Ok("aarch64") => "arm64",
        _ => "x64",
    };

    let kits_bin = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = fs::read_dir(kits_bin)
        .ok()?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.is_dir())
        .collect();
    versions.sort();

    versions
        .into_iter()
        .rev()
        .map(|ver| ver.join(arch).join("rc.exe"))
        .find(|candidate| candidate.is_file())
}
