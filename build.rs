// The manifest (modern Windows controls) and the zero-board icon go inside the exe.
fn main() {
    for f in ["app.rc", "app.manifest", "zero-board.ico"] { println!("cargo:rerun-if-changed={f}") }
    embed_resource::compile("app.rc", embed_resource::NONE).manifest_required().unwrap();
}
