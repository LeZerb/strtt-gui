use std::env;
use std::path::PathBuf;

fn main() {
    build_strtt();
    tauri_build::build()
}

/// Builds the strtt core (OpenOCD ST-LINK driver + StRtt) and links libusb statically.
fn build_strtt() {
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    println!("cargo:rerun-if-changed=strtt");
    println!("cargo:rerun-if-env-changed=LIBUSB_DIR");

    // libusb: LIBUSB_DIR (with include/libusb-1.0 and lib/), otherwise pkg-config
    let mut usb_include: Vec<PathBuf> = vec![];
    let mut usb_static = false;
    if let Ok(dir) = env::var("LIBUSB_DIR") {
        let dir = PathBuf::from(dir);
        usb_static = true;
        usb_include.push(dir.join("include").join("libusb-1.0"));
        println!("cargo:rustc-link-search=native={}", dir.join("lib").display());
    } else if target_os == "windows" {
        panic!("For Windows, set LIBUSB_DIR to a statically built libusb (see README).");
    } else {
        let lib = pkg_config::Config::new().cargo_metadata(true).probe("libusb-1.0").expect("libusb-1.0 not found");
        usb_include.extend(lib.include_paths);
    }

    let src = PathBuf::from("strtt");
    let ocd = src.join("openocd");

    let mut c = cc::Build::new();
    c.include(&ocd).includes(&usb_include).warnings(false).flag_if_supported("-std=gnu99");
    for f in ["log.c", "stlink.c", "helper_time_support.c", "adapter.c", "libusb_helper.c", "helper_replacement.c"] {
        c.file(ocd.join(f));
    }
    c.cargo_metadata(false).compile("strtt_ocd");

    let mut cpp = cc::Build::new();
    cpp.cpp(true)
        .include(&ocd)
        .include(&src)
        .includes(&usb_include)
        .warnings(false)
        .flag_if_supported("-std=c++17")
        .flag_if_supported("/std:c++17")
        .file(src.join("strtt.cpp"))
        .file(src.join("strtt_ffi.cpp"));
    cpp.cargo_metadata(false).compile("strtt_core");

    // Order matters for static linking: core -> driver -> libusb -> C++ runtime
    println!("cargo:rustc-link-search=native={}", env::var("OUT_DIR").unwrap());
    println!("cargo:rustc-link-lib=static=strtt_core");
    println!("cargo:rustc-link-lib=static=strtt_ocd");
    if usb_static {
        println!("cargo:rustc-link-lib=static=usb-1.0");
    }
    if target_os == "windows" && target_env == "gnu" {
        // libstdc++ statically, so the exe needs no MinGW DLLs
        println!("cargo:rustc-link-lib=static=stdc++");
    } else if target_os == "windows" {
        // MSVC: the C++ runtime is linked automatically
    } else if target_os == "macos" {
        println!("cargo:rustc-link-lib=c++");
    } else {
        println!("cargo:rustc-link-lib=stdc++");
    }

    if target_os == "windows" {
        println!("cargo:rustc-link-lib=ws2_32");
        println!("cargo:rustc-link-lib=advapi32");
        println!("cargo:rustc-link-lib=ole32");
        println!("cargo:rustc-link-lib=setupapi");
    }
}
