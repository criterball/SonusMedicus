// Windows: the icon and version information inside SonusMedicus.exe.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets");
    // Recording the computer's own sound needs macOS 14; on older ones the program must still start.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-Wl,-weak_framework,CoreAudio");
        // LAME asks which processor it is; the answer lies in the compiler's own small library.
        let o = std::process::Command::new("cc").arg("-print-runtime-dir").output().expect("the command line tools of Apple are needed");
        println!("cargo:rustc-link-arg={}/libclang_rt.osx.a", String::from_utf8_lossy(&o.stdout).trim());
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") || !cfg!(windows) || !std::path::Path::new("assets/app.ico").is_file() {
        return;
    }
    let version = env!("CARGO_PKG_VERSION");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("app.rc");
    let ico = std::fs::canonicalize("assets/app.ico").unwrap();
    let ico = ico.to_string_lossy().trim_start_matches(r"\\?\").replace('\\', "\\\\");
    let rc = std::fs::read_to_string("assets/app.rc").unwrap()
        .replace("\"app.ico\"", &format!("\"{ico}\""))
        .replace("SM_VERSION_STR", &format!("\"{version}\""))
        .replace("SM_VERSION_NUM", &format!("{},0", version.replace('.', ",")));
    std::fs::write(&out, rc).unwrap();
    embed_resource::compile(&out, embed_resource::NONE).manifest_optional().unwrap();
}
