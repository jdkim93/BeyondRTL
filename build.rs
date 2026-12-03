fn main() {
    println!("cargo:rerun-if-changed=assets/icon");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/icon/siliconworks.rc", embed_resource::NONE)
            .manifest_required()
            .expect("could not embed the SiliconWorks application icon");
    }
}
