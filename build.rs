fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("resources/saver95.rc", embed_resource::NONE)
            .manifest_required()
            .unwrap();
    }
}
