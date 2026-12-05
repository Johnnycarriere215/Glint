fn main() {
    // The exe's embedded icon (Start menu, search, taskbar) comes from
    // icons/icon.ico: rebuild the resources whenever it changes.
    println!("cargo:rerun-if-changed=icons/icon.ico");
    tauri_build::build()
}
