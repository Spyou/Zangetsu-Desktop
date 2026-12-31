fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return Ok(());
    }
    let source = "src/playback/renderer/macos/scaler.m";
    println!("cargo:rerun-if-changed={source}");
    println!("cargo:rerun-if-changed=src/playback/interpolation/apple.m");
    let mut build = cc::Build::new();
    build
        .file("src/playback/interpolation/apple.m")
        .file(source)
        .flag("-fobjc-arc")
        .compile("giligili_scaler");
    #[cfg(target_os = "macos")]
    {
        let output = build
            .get_compiler()
            .to_command()
            .arg("-print-file-name=libclang_rt.osx.a")
            .output()?;
        let runtime = String::from_utf8(output.stdout)?;
        let directory = std::path::Path::new(runtime.trim())
            .parent()
            .ok_or("Clang runtime path has no parent directory")?;
        println!("cargo:rustc-link-search=native={}", directory.display());
        println!("cargo:rustc-link-lib=static=clang_rt.osx");
    }
    for framework in ["VideoToolbox", "CoreMedia", "CoreVideo", "Foundation"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
    Ok(())
}
