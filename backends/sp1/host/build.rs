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
    sp1_build::build_program_with_args(
        "../guest",
        sp1_build::BuildArgs {
            locked: true,
            ..Default::default()
        },
    );
}
