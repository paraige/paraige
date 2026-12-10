//! On Windows, embeds the app icon in paraige.exe (assets/icon/paraige.rc). GPUI embeds its
//! own manifest; without this icon, the windows and the executable have the generic one.

fn main() {
    println!("cargo:rerun-if-changed=assets/icon/paraige.rc");
    println!("cargo:rerun-if-changed=assets/icon/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/icon/paraige.rc", embed_resource::NONE)
            .manifest_optional()
            .unwrap();
    }
}
