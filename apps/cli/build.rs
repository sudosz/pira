fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        // Reserve, rather than commit, enough address space for debug Clap
        // command construction on the Windows main thread. Use this for the
        // shipped CLI too; do not hide startup failures with CI-only flags.
        println!("cargo::rustc-link-arg-bin=pira=/STACK:8388608");
    }
}
