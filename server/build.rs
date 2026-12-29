fn main() {
    std::fs::create_dir_all("../client/dist").unwrap();
    println!("cargo:rerun-if-changed=../client/dist");
    println!("cargo:rerun-if-changed=icon.ico");
    println!("cargo:rerun-if-changed=migrations");
    println!("cargo:rerun-if-env-changed=GPT_API_MSI_VERSION");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::path::Path::new("icon.ico").exists()
    {
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("icon.ico")
            .set("ProductName", "GPT-API")
            .set("FileDescription", "GPT-API");
        if std::env::var_os("CARGO_FEATURE_TEAM_DESKTOP").is_some() {
            resource.set("FileDescription", "GPT-API Engine");
            if let Ok(version) = std::env::var("GPT_API_MSI_VERSION") {
                let parts = version
                    .split('.')
                    .map(|v| v.parse::<u16>().expect("Invalid GPT_API_MSI_VERSION"))
                    .collect::<Vec<_>>();
                assert_eq!(parts.len(), 3, "Expected MSI version major.minor.build");
                assert!(parts[0] <= 255 && parts[1] <= 255, "Invalid MSI version");
                let packed = parts.into_iter().fold(0u64, |a, v| (a << 16) | v as u64) << 16;
                let value = format!("{version}.0");
                resource
                    .set("FileVersion", &value)
                    .set("ProductVersion", &value)
                    .set_version_info(winresource::VersionInfo::FILEVERSION, packed)
                    .set_version_info(winresource::VersionInfo::PRODUCTVERSION, packed);
            }
        }
        resource.compile().unwrap();
    }
}
