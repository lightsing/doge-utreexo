fn main() {
    for path in [
        "../../../src",
        "../../../Cargo.toml",
        "../guest/src",
        "../guest/Cargo.toml",
        "../guest/Cargo.lock",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    risc0_build::embed_methods();
}
