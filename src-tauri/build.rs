use std::env;
use std::path::PathBuf;

fn main() {
    build_version();
    build_strtt();
    tauri_build::build()
}

/// Version shown in the GUI: the tag name for tag builds, otherwise `git describe` (or "dev"),
/// plus the short commit hash. GitHub Actions provides GITHUB_REF_TYPE/GITHUB_REF_NAME/GITHUB_SHA;
/// local builds ask git; builds without git show "dev" / "unknown".
fn build_version() {
    let git = |args: &[&str]| -> Option<String> {
        let out = std::process::Command::new("git").args(args).current_dir("..").output().ok()?;
        let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
        (out.status.success() && !s.is_empty()).then_some(s)
    };
    let version = if env::var("GITHUB_REF_TYPE").as_deref() == Ok("tag") {
        env::var("GITHUB_REF_NAME").unwrap_or_default()
    } else {
        git(&["describe", "--tags", "--dirty"]).unwrap_or_else(|| "dev".into())
    };
    let commit = env::var("GITHUB_SHA")
        .ok()
        .map(|s| s.chars().take(7).collect())
        .or_else(|| git(&["rev-parse", "--short=7", "HEAD"]))
        .unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=STRTT_GUI_VERSION={version}");
    println!("cargo:rustc-env=STRTT_GUI_COMMIT={commit}");
    for v in ["GITHUB_REF_TYPE", "GITHUB_REF_NAME", "GITHUB_SHA"] {
        println!("cargo:rerun-if-env-changed={v}");
    }
    // rebuild when HEAD moves or tags change
    for f in ["../.git/HEAD", "../.git/refs/tags", "../.git/refs/heads", "../.git/packed-refs"] {
        if std::path::Path::new(f).exists() {
            println!("cargo:rerun-if-changed={f}");
        }
    }
}

/// Builds the strtt core (OpenOCD ST-LINK driver + StRtt) and links libusb statically.
fn build_strtt() {
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    println!("cargo:rerun-if-changed=strtt");
    // libusb: LIBUSB_DIR_<target> or LIBUSB_DIR (with include/libusb-1.0 and lib/), otherwise pkg-config.
    // The per-target variable (e.g. LIBUSB_DIR_aarch64_linux_android) is for builds of several targets.
    let target_var = format!("LIBUSB_DIR_{}", env::var("TARGET").unwrap().replace('-', "_"));
    println!("cargo:rerun-if-env-changed=LIBUSB_DIR");
    println!("cargo:rerun-if-env-changed={target_var}");
    let mut usb_include: Vec<PathBuf> = vec![];
    let mut usb_static = false;
    if let Ok(dir) = env::var(&target_var).or_else(|_| env::var("LIBUSB_DIR")) {
        let dir = PathBuf::from(dir);
        usb_static = true;
        usb_include.push(dir.join("include").join("libusb-1.0"));
        println!("cargo:rustc-link-search=native={}", dir.join("lib").display());
    } else if target_os == "windows" || target_os == "android" {
        panic!("For {target_os}, set LIBUSB_DIR to a statically built libusb (see README and scripts/).");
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
        println!("cargo:rustc-link-lib=static:-bundle=stdc++");
    } else if target_os == "windows" {
        // MSVC: the C++ runtime is linked automatically
    } else if target_os == "android" {
        // NDK: static libc++, so the APK needs no libc++_shared.so (found by the NDK linker in its
        // sysroot, hence no "static=" kind); liblog for libusb's Android logging
        println!("cargo:rustc-link-lib=c++_static");
        println!("cargo:rustc-link-lib=c++abi");
        println!("cargo:rustc-link-lib=log");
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
