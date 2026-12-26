//! Puts the icon in the program for Windows. Elsewhere it is a file of
//! the package, and the window has its own.

fn main() -> std::io::Result<()> {
    println!("cargo::rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .compile()?;
    Ok(())
}
