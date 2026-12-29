use std::{fs, path::Path};

fn main() {
    dotenvy::dotenv().ok();

    if let Ok(lr_shared_api_base) = std::env::var("LR_SHARED_API_BASE") {
        println!("cargo:rustc-env=LR_SHARED_API_BASE={}", lr_shared_api_base);
    }

    // Create frontend/dist directory if it doesn't exist
    let dist_path = Path::new("../../frontend/dist");
    if !dist_path.exists() {
        println!("cargo:warning=Creating dummy frontend/dist directory for compilation");
        fs::create_dir_all(dist_path).unwrap();

        // Create a dummy index.html
        let dummy_html = r#"<!DOCTYPE html>
<html><head><title>Build frontend first</title></head>
<body><h1>Please build the frontend</h1></body></html>"#;

        fs::write(dist_path.join("index.html"), dummy_html).unwrap();
    }
}
