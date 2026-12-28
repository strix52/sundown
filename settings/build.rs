fn main() {
    println!("cargo:rerun-if-changed=sundown-settings.rc");
    println!("cargo:rerun-if-changed=sundown-settings.manifest");
    println!("cargo:rerun-if-changed=../app/assets/sundown.ico");
    embed_resource::compile("sundown-settings.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
