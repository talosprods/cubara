//! Throwaway, never for the repository: puts one set of variant files in place before a picture.
fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut args = std::env::args().skip(1);
    let set = args.next().expect("a set");
    let swamp = args.next().is_some();
    let from = root.join(".zz").join(set);
    for entry in std::fs::read_dir(&from).expect("the set") {
        let path = entry.expect("a file").path();
        let name = path
            .file_name()
            .expect("a name")
            .to_string_lossy()
            .into_owned();
        let to = match name.as_str() {
            "swamp.ron" if swamp => continue,
            "swamp_900.ron" if !swamp => continue,
            "swamp.ron" | "swamp_900.ron" => root.join("assets/biomes/swamp.ron"),
            "tundra.ron" => root.join("assets/biomes/tundra.ron"),
            _ => root.join("assets/textures").join(&name),
        };
        std::fs::copy(&path, to).expect("copied");
    }
}
