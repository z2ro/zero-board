// Modern Windows controls need this manifest inside the exe.
fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") { return }
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{dir}\\app.manifest");
        return;
    }
    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("manifest.o");
    let rc = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("manifest.rc");
    std::fs::write(&rc, "1 24 \"app.manifest\"\n").unwrap();
    let ok = ["x86_64-w64-mingw32-windres", "windres"].iter().any(|w| std::process::Command::new(w)
        .args(["-I", &dir, "-O", "coff", "-i"]).arg(&rc).arg("-o").arg(&out).status().is_ok_and(|s| s.success()));
    assert!(ok, "windres not found");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}
