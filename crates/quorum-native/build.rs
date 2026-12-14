// The standalone server can be built without Node. Embed the same locked
// Markdown renderer as the web app when npm dependencies are installed.
fn main() {
    let markdown = "../../node_modules/markdown-it/dist/browser/markdown-it.esm.min.mjs";
    println!("cargo:rustc-check-cfg=cfg(bundled_markdown)");
    println!("cargo:rerun-if-changed={markdown}");
    if std::path::Path::new(markdown).is_file() {
        println!("cargo:rustc-cfg=bundled_markdown");
    }
}
