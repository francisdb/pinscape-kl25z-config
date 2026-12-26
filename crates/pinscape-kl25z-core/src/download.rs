//! The latest firmware from the Pinscape site. The site has no HTTPS, so
//! what arrives is only trusted as far as `Image` can check it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::firmware::Image;
use crate::say;
use crate::text::Text;

const URL: &str = "http://www.mjrnet.org/pinscape/downloads/Pinscape_Controller_KL25Z.bin";

pub fn latest(folder: &Path) -> Result<PathBuf, Text> {
    fetch(URL, folder)
}

fn fetch(url: &str, folder: &Path) -> Result<PathBuf, Text> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into();
    let mut response = agent
        .get(url)
        .call()
        .map_err(|e| say!("can't download the firmware: {why}", why = e))?;
    let bytes = response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_vec()
        .map_err(|e| say!("the download broke off: {why}", why = e))?;
    let image = Image::parse(bytes)?;
    let build = image
        .build
        .clone()
        .unwrap_or_else(|| "unknown build".into());
    let path = folder.join(format!("Pinscape Controller {build}.bin"));
    std::fs::create_dir_all(folder)
        .and_then(|()| std::fs::write(&path, image.bytes()))
        .map_err(|e| say!("can't write {path}: {why}", path = path.display(), why = e))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// Answers one request with `body`.
    fn serve(status: &'static str, body: Vec<u8>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0; 2048]);
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        });
        format!("http://{address}/firmware.bin")
    }

    #[test]
    fn firmware_is_saved_under_its_build() {
        let folder = tempfile::tempdir().unwrap();
        let url = serve("200 OK", crate::firmware::sample(64));
        let path = fetch(&url, &folder.path().join("new")).unwrap();
        assert!(
            path.ends_with("Pinscape Controller 2021-03-06 0905.bin"),
            "{path:?}"
        );
        assert!(Image::load(&path).is_ok());
    }

    #[test]
    #[ignore = "needs the Internet"]
    fn the_real_firmware_is_accepted() {
        let folder = tempfile::tempdir().unwrap();
        let image = Image::load(&latest(folder.path()).unwrap()).unwrap();
        assert!(image.build.is_some());
        println!("build {:?}", image.build);
    }

    #[test]
    fn anything_else_is_not_saved() {
        let folder = tempfile::tempdir().unwrap();
        for url in [
            serve("200 OK", b"<html>moved</html>".to_vec()),
            serve("404 Not Found", vec![]),
        ] {
            assert!(fetch(&url, folder.path()).is_err());
        }
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    }
}
