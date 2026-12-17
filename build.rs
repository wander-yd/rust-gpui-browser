fn main() {
    // cef-dll-sys copies libcef.so and its resources next to the executable; make the
    // executable look for libcef.so there instead of needing LD_LIBRARY_PATH.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo::rustc-link-arg-bins=-Wl,-rpath,$ORIGIN");
    }
}
