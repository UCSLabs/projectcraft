//! Windows only: the app icon and version details in `projectcraft.exe`, and libraries loaded from
//! System32 alone, never from the program's own folder: a linker flag for what it imports, and
//! the manifest (`packaging/windows/projectcraft.manifest`) for what is loaded while it runs.
//!
//! A missing resource compiler is a warning, so a build without one still works, unless
//! `PROJECTCRAFT_REQUIRE_WINRES` is set (release builds).

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../assets/app-icon/projectcraft.ico");
    println!("cargo:rerun-if-changed=../../packaging/windows/projectcraft.manifest");
    println!("cargo:rerun-if-env-changed=PROJECTCRAFT_REQUIRE_WINRES");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        // LOAD_LIBRARY_SEARCH_SYSTEM32
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("../../assets/app-icon/projectcraft.ico")
        .set_manifest_file("../../packaging/windows/projectcraft.manifest")
        .set("ProductName", "ProjectCraft")
        .set("FileDescription", "ProjectCraft project scheduling")
        .set("CompanyName", "ProjectCraft contributors")
        .set("LegalCopyright", "Copyright (c) the ProjectCraft contributors. MIT OR Apache-2.0.")
        .set("OriginalFilename", "projectcraft.exe")
        .set("InternalName", "projectcraft");
    if let Err(e) = res.compile() {
        if std::env::var_os("PROJECTCRAFT_REQUIRE_WINRES").is_some() {
            eprintln!("embedding Windows resources failed: {e}");
            std::process::exit(1);
        }
        println!("cargo:warning=projectcraft.exe built without its icon and version details: {e}");
    }
}
