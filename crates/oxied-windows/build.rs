//! Embeds `ox.exe.manifest` (common controls v6, per-monitor v2 DPI awareness,
//! long paths) and the icon into the executable.
//!
//! The MSVC linker embeds it directly. Other toolchains (such as GNU, used only
//! as a temporary development fallback) get no manifest; `main` then falls back
//! to setting DPI awareness at runtime and warns that common controls v6 is
//! missing.

use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=ox.exe.manifest");
    println!("cargo:rerun-if-changed=assets/ox.ico");
    println!("cargo:rerun-if-changed=build.rs");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    if target_env == "msvc" {
        let manifest =
            PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("ox.exe.manifest");
        let icon = fs::read("assets/ox.ico").expect("assets/ox.ico");
        let resources = PathBuf::from(env::var("OUT_DIR").unwrap()).join("icon.res");
        fs::write(&resources, icon_resources(&icon)).expect("icon.res");
        println!("cargo:rustc-link-arg-bins={}", resources.display());
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
            manifest.display()
        );
        // Our manifest already declares trustInfo; stop the linker adding a second one.
        println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO");
    } else {
        println!(
            "cargo:warning=No application manifest embedded for target_env={target_env}; \
             use the MSVC toolchain for release builds."
        );
    }
}

/// The compiled resource file (.res) that `rc.exe` would make of
/// `1 ICON "ox.ico"`; the linker reads it as it is, so the build needs no
/// resource compiler.
fn icon_resources(ico: &[u8]) -> Vec<u8> {
    const RT_ICON: u16 = 3;
    const RT_GROUP_ICON: u16 = 14;
    let number = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().unwrap()) as usize;
    let count = u16::from_le_bytes([ico[4], ico[5]]);

    // The file starts with an empty entry.
    let mut res = Vec::new();
    push_resource(&mut res, 0, 0, &[]);
    // The group is the icon's directory, with resource numbers for offsets.
    let mut group = ico[..6].to_vec();
    for id in 1..=count {
        let entry = 6 + 16 * (usize::from(id) - 1);
        let (size, offset) = (number(entry + 8), number(entry + 12));
        push_resource(&mut res, RT_ICON, id, &ico[offset..offset + size]);
        group.extend_from_slice(&ico[entry..entry + 12]);
        group.extend_from_slice(&id.to_le_bytes());
    }
    push_resource(&mut res, RT_GROUP_ICON, 1, &group);
    res
}

fn push_resource(res: &mut Vec<u8>, kind: u16, name: u16, data: &[u8]) {
    res.extend_from_slice(&(data.len() as u32).to_le_bytes());
    res.extend_from_slice(&32u32.to_le_bytes()); // size of this header
    for ordinal in [kind, name] {
        res.extend_from_slice(&0xFFFFu16.to_le_bytes());
        res.extend_from_slice(&ordinal.to_le_bytes());
    }
    // Versions, flags, language and characteristics: none.
    res.extend_from_slice(&[0; 16]);
    res.extend_from_slice(data);
    res.resize(res.len().next_multiple_of(4), 0);
}
