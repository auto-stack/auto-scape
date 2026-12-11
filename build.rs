fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // The desktop client runs ACE on the main thread, as does auto-ui-tool.
    const STACK_SIZE: usize = 64 * 1024 * 1024;
    match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
        Ok("msvc") => println!("cargo:rustc-link-arg-bin=auto-scape=/STACK:{STACK_SIZE}"),
        Ok("gnu") => println!("cargo:rustc-link-arg-bin=auto-scape=-Wl,--stack,{STACK_SIZE}"),
        _ => {}
    }
}
