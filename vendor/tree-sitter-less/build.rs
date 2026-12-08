use std::path::PathBuf;

fn main() {
    let dir: PathBuf = ["src"].iter().collect();

    cc::Build::new()
        .std("c11")
        .include(&dir)
        .file(dir.join("parser.c"))
        .file(dir.join("scanner.c"))
        .compile("tree-sitter-less");

    println!("cargo:rerun-if-changed=src/parser.c");
    println!("cargo:rerun-if-changed=src/scanner.c");
}
