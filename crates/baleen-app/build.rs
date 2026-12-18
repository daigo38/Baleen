use std::env;
use std::fs;
use std::path::Path;

fn main() {
    let manifest = env::var("CARGO_MANIFEST_DIR").unwrap();
    let root = Path::new(&manifest).join("../..");
    let dist = root.join("dist");
    let files = ["index.html", "main.js", "app.css"];
    let mut out = String::new();
    for name in files {
        let path = dist.join(name);
        println!("cargo:rerun-if-changed={}", path.display());
        if path.is_file() {
            out.push_str(&format!(
                "pub static {}: &[u8] = include_bytes!({:?});\n",
                const_name(name),
                path.to_string_lossy()
            ));
        } else {
            out.push_str(&format!(
                "pub static {}: &[u8] = b\"\";\n",
                const_name(name)
            ));
        }
    }
    let dest = Path::new(&env::var("OUT_DIR").unwrap()).join("assets.rs");
    fs::write(dest, out).unwrap();
}

fn const_name(name: &str) -> &'static str {
    match name {
        "index.html" => "EMBEDDED_INDEX",
        "main.js" => "EMBEDDED_MAIN",
        "app.css" => "EMBEDDED_CSS",
        _ => unreachable!(),
    }
}
