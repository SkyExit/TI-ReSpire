fn main() {
    #[cfg(windows)]
    embed_icon();
}

#[cfg(windows)]
fn embed_icon() {
    use std::{env, path::PathBuf};

    let target = env::var("TARGET").expect("Cargo target");
    if !target.ends_with("-windows-msvc") {
        return;
    }
    println!("cargo:rerun-if-changed=assets/ti-respire.rc");
    println!("cargo:rerun-if-changed=assets/ti-respire.ico");

    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"))
        .join("ti-respire.res");
    let host = env::var("HOST").expect("Cargo host");
    let status = cc::windows_registry::find(&host, "rc.exe")
        .expect("Windows SDK resource compiler (rc.exe)")
        .current_dir("assets")
        .args(["/nologo", "/fo"])
        .arg(&output)
        .arg("ti-respire.rc")
        .status()
        .expect("start Windows resource compiler");
    assert!(status.success(), "compile TI-ReSpire icon");
    println!("cargo:rustc-link-arg-bin=ti-respire={}", output.display());
}
