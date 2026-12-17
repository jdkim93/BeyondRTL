fn main() {
    println!("cargo:rerun-if-changed=assets/icon");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
        let header = format!(
            "#define APP_VERSION_NUM {},{},{},0\n#define APP_VERSION_STR \"{}\"\n",
            env!("CARGO_PKG_VERSION_MAJOR"),
            env!("CARGO_PKG_VERSION_MINOR"),
            env!("CARGO_PKG_VERSION_PATCH"),
            env!("CARGO_PKG_VERSION"),
        );
        std::fs::write(out.join("brand_version.h"), header).expect("write Windows version header");
        embed_resource::compile(
            "assets/icon/beyondrtl.rc",
            embed_resource::ParamsIncludeDirs([out]),
        )
        .manifest_required()
        .expect("could not embed the BeyondRTL application icon");
    }
}
