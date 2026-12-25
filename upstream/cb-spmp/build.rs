//! Tells the crate whether it is optimised: the four-voice engine has to be inlined into one function
//! to be fast, and without optimisation that only makes a huge stack frame.
//!
//! With `--features faust-compare`, compiles the Faust-generated oscillators in `faust/gen/`
//! (C++ from `faust/dsp/*.dsp` and the Faust standard library, see `faust/gen.sh`).
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo::rustc-check-cfg=cfg(optimised)");
    if std::env::var("OPT_LEVEL").is_ok_and(|level| level != "0") {
        println!("cargo::rustc-cfg=optimised");
    }
    #[cfg(feature = "faust-compare")]
    {
        println!("cargo:rerun-if-changed=faust/gen");
        let mut b = cc::Build::new();
        b.cpp(true).opt_level(3).flag_if_supported("-std=c++17").warnings(false);
        for e in std::fs::read_dir("faust/gen").expect("faust/gen") {
            let p = e.unwrap().path();
            if p.extension().is_some_and(|x| x == "cpp") {
                b.file(p);
            }
        }
        b.compile("faust_engines");
    }
}
