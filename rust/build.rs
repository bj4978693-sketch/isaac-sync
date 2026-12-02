// Bakes the saves-only GitHub key from ../token.txt into the exe (the file is never committed).
fn main() {
    let token = std::fs::read_to_string("../token.txt").unwrap_or_default();
    println!("cargo:rustc-env=SYNC_TOKEN={}", token.trim());
    println!("cargo:rerun-if-changed=../token.txt");
    #[cfg(windows)]
    println!("cargo:rustc-link-arg-bins=/SUBSYSTEM:WINDOWS");
    #[cfg(windows)]
    println!("cargo:rustc-link-arg-bins=/ENTRY:mainCRTStartup");
}
