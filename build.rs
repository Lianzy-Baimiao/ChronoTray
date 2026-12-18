fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/litetray.ico")
            .set_icon_with_id("assets/projects/fluentcal.ico", "2")
            .set_icon_with_id("assets/projects/liteview.ico", "3")
            .set_icon_with_id("assets/projects/airplay3.ico", "4")
            .set("ProductName", "LiteTray")
            .set(
                "FileDescription",
                "LiteTray — native Windows tray and calendar",
            )
            .set_manifest(include_str!("assets/app.manifest"))
            .compile_for("LiteTray")
            .expect("Windows resources could not be compiled");
    }
    println!("cargo:rerun-if-changed=assets/app.manifest");
    println!("cargo:rerun-if-changed=assets/litetray.ico");
    println!("cargo:rerun-if-changed=assets/projects");
}
