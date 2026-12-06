//! Windows only: embeds the icon (assets/icon.ico) and the file properties
//! (company, product, version, copyright) into the .exe. Other targets get nothing extra.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon.ico")
        .set("CompanyName", "JCV Softwares")
        .set("ProductName", "TCP Serial Modbus Gateway")
        .set(
            "FileDescription",
            "TCP Serial Modbus Gateway: Modbus TCP <-> RTU and serial bridge",
        )
        .set(
            "LegalCopyright",
            "Copyright (c) 2026 JCV Softwares. MIT License.",
        )
        .set("OriginalFilename", "tcp-serial-modbus-gateway.exe");
    res.compile()
        .expect("embedding the Windows icon and file properties");
}
