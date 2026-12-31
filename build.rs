fn main() {
    println!("cargo:rerun-if-changed=docs\\images\\icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    let name = "Webcam";
    println!("cargo:rerun-if-env-changed=WINDOWS_RELEASE_VERSION");
    let mut resource = winresource::WindowsResource::new();
    if let Ok(version) = std::env::var("WINDOWS_RELEASE_VERSION") {
        let parts: Vec<u16> = version.split('.').map(|s| s.parse().unwrap()).collect();
        assert_eq!(parts.len(), 3, "Expected major.minor.patch");
        let number = parts
            .into_iter()
            .fold(0u64, |n, v| (n << 16) | u64::from(v))
            << 16;
        resource
            .set("FileVersion", &version)
            .set("ProductVersion", &version)
            .set_version_info(winresource::VersionInfo::FILEVERSION, number)
            .set_version_info(winresource::VersionInfo::PRODUCTVERSION, number);
    }
    resource
        .set_icon("docs\\images\\icon.ico")
        .set("ProductName", name)
        .set("FileDescription", "Rusty Webcam")
        .set("OriginalFilename", &format!("{name}.exe"))
        .compile()
        .expect("Install the Windows SDK resource compiler");
}
