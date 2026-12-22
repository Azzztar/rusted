fn main() {
    println!("cargo:rerun-if-changed=assets/rusted.rc");
    println!("cargo:rerun-if-changed=assets/rusted.manifest");
    println!("cargo:rerun-if-changed=assets/rusted.ico");
    embed_resource::compile("assets/rusted.rc", embed_resource::NONE).manifest_required().unwrap();
}
