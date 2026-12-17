//! Windows resources. Keep generated icons and scripts in Cargo's output tree.

#[cfg(windows)]
#[path = "windows/src/portrait.rs"]
mod portrait;

#[cfg(windows)]
fn main() {
    use image::ExtendedColorType::Rgba8;
    use image::codecs::ico::{IcoEncoder, IcoFrame};
    use std::fs::{self, File};
    use std::path::PathBuf;

    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    println!("cargo:rerun-if-changed=Cargo.toml");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let icon = out.join("pip.ico");
    let sizes = [16, 20, 24, 28, 32, 40, 48, 56, 64, 72, 80, 96, 112, 128, 160, 192, 224, 256];
    let frames = sizes.map(|size| {
        let rgba: Vec<_> = portrait::application(size).into_iter().flat_map(|p| p.rotate_left(8).to_be_bytes()).collect();
        IcoFrame::as_png(&rgba, size as u32, size as u32, Rgba8).unwrap()
    });
    IcoEncoder::new(File::create(&icon).unwrap()).encode_images(&frames).unwrap();

    let helper = env!("CARGO_PKG_NAME") == "sprites-thumbnails";
    let (bin, description) = if helper { ("sprites-shell", "Sprites Explorer settings") } else { ("sprites", "Sprites") };
    let version = env!("CARGO_PKG_VERSION");
    let number = [env!("CARGO_PKG_VERSION_MAJOR"), env!("CARGO_PKG_VERSION_MINOR"), env!("CARGO_PKG_VERSION_PATCH"), "0"].join(",");
    let resource = |name: &str, extension: &str, description: &str| {
        include_str!("windows/sprites.rc")
            .replace("@VERSION@", version)
            .replace("@NUMBER@", &number)
            .replace("@BIN@", name)
            .replace("@EXT@", extension)
            .replace("@TYPE@", if extension == "dll" { "2" } else { "1" })
            .replace("@DESCRIPTION@", description)
    };
    let mut script = resource(bin, "exe", description);
    script.push_str(&format!("\n1 ICON \"{}\"\n", icon.to_string_lossy().replace('\\', "/")));
    if helper {
        let dll = out.join("provider.rc");
        fs::write(&dll, resource("sprites_thumbnails", "dll", "Sprites Explorer previews")).unwrap();
        embed_resource::compile_for_cdylib(dll, embed_resource::NONE).manifest_required().unwrap();

        println!("cargo:rerun-if-changed=settings.manifest");
        script.push_str(include_str!("thumbnail/settings.rc"));
    } else {
        script.push_str(include_str!("windows/info.rc"));
    }
    let file = out.join("sprites.rc");
    fs::write(&file, script).unwrap();
    embed_resource::compile_for(file, [bin], embed_resource::NONE).manifest_required().unwrap();
}

#[cfg(not(windows))]
fn main() {}
