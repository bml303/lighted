//! Language packs to download: what there is, and one of them put where
//! `language_pack` reads them. `app::packs` offers them in the palette.
//!
//! They are built from Zed's language extensions by lighted's own
//! repository (`scripts/build-language-packs.sh`), the grammars compiled
//! already, and published there as the files of a release: `index.json`,
//! which lists them, and an archive of each. So getting a pack takes no
//! tools, where `scripts/language-pack.sh`, which makes one of any
//! extension, takes git, tree-sitter's and a compiler.

use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::language_pack;

/// The files of the release the packs are published as.
const ADDRESS: &str = "https://github.com/bml303/lighted/releases/download/language-packs";

/// The most that is read of the list, of an archive, and of what is in
/// one. (A grammar is up to some megabytes.)
const INDEX_LIMIT: u64 = 1 << 20;
const ARCHIVE_LIMIT: u64 = 64 << 20;
const UNPACKED_LIMIT: u64 = 256 << 20;

/// A pack that can be downloaded, as `index.json` lists it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Offer {
    /// The extension's name, and that of the pack's folder.
    pub(crate) id: String,
    /// The languages in it, in words.
    pub(crate) brings: String,
    pub(crate) version: String,
    pub(crate) file: String,
    /// Of the archive, in hexadecimal.
    sha256: String,
}

/// Where the packs are: at `$LIGHTED_PACKS_URL`, or where lighted's own
/// repository publishes them.
pub(crate) fn address() -> String {
    std::env::var("LIGHTED_PACKS_URL")
        .ok()
        .filter(|url| !url.is_empty())
        .unwrap_or_else(|| ADDRESS.to_string())
}

/// The packs there are at `address`.
pub(crate) fn offers(address: &str) -> Result<Vec<Offer>, String> {
    parse_index(&download(address, "index.json", INDEX_LIMIT)?)
}

/// Download the pack `offer` from `address` and install it in the folder
/// of packs `dir`, in place of the one that may be there.
pub(crate) fn get(address: &str, dir: &Path, offer: &Offer) -> Result<(), String> {
    let archive = download(address, &offer.file, ARCHIVE_LIMIT)?;
    install(dir, offer, &archive)
}

fn download(address: &str, file: &str, limit: u64) -> Result<Vec<u8>, String> {
    let url = format!("{}/{file}", address.trim_end_matches('/'));
    let agent = agent();
    let mut response = agent.get(&url).call().map_err(|err| err.to_string())?;
    let body = response.body_mut().with_config().limit(limit);
    body.read_to_vec().map_err(|err| err.to_string())
}

fn agent() -> ureq::Agent {
    use ureq::tls::TlsConfig;
    #[cfg(any(target_os = "macos", windows))]
    let tls = TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier);
    #[cfg(not(any(target_os = "macos", windows)))]
    let tls = TlsConfig::builder();
    ureq::Agent::config_builder()
        .tls_config(tls.build())
        .user_agent(concat!("lighted/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(180)))
        .build()
        .into()
}

/// A name that becomes part of a path and an address, and nothing but a
/// name.
fn is_name(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with(['.', '-'])
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

pub(crate) fn parse_index(json: &[u8]) -> Result<Vec<Offer>, String> {
    let index: serde_json::Value =
        serde_json::from_slice(json).map_err(|_| "the list of packs cannot be read")?;
    if index["format"] != 1 {
        return Err("the list of packs is for a newer lighted".to_string());
    }
    let packs = index["packs"].as_array().into_iter().flatten();
    Ok(packs
        .filter_map(|pack| {
            let text = |key: &str| Some(pack[key].as_str()?.to_string());
            let offer = Offer {
                id: text("id")?,
                brings: text("brings")?,
                version: text("version")?,
                file: text("file")?,
                sha256: text("sha256")?,
            };
            (is_name(&offer.id) && is_name(&offer.file)).then_some(offer)
        })
        .collect())
}

/// The version of the pack `id` in the folder of packs `dir`; `None` if
/// it is not there.
pub(crate) fn installed_version(dir: &Path, id: &str) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(id).join("extension.toml")).ok()?;
    let extension: toml_edit::DocumentMut = text.parse().ok()?;
    let version = extension.get("version").and_then(|v| v.as_str());
    Some(version.unwrap_or_default().to_string())
}

/// Put the pack in `archive` into the folder of packs `dir`: whole or not
/// at all, so it is unpacked beside `dir` and then takes the old one's
/// place.
pub(crate) fn install(dir: &Path, offer: &Offer, archive: &[u8]) -> Result<(), String> {
    let sum: String = Sha256::digest(archive)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if sum != offer.sha256 {
        return Err("what was downloaded is not what is listed (its checksum differs)".into());
    }
    let pack = dir.join(&offer.id);
    if pack.exists() && !pack.join("extension.toml").exists() {
        return Err(format!(
            "{} is there already and was made by hand: move it away first",
            pack.display()
        ));
    }
    let beside = |what: &str| -> Result<PathBuf, String> {
        let name = format!(".language-pack-{}-{}{what}", offer.id, std::process::id());
        let path = dir.parent().ok_or("no folder for it")?.join(name);
        match std::fs::remove_dir_all(&path) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.to_string()),
            _ => Ok(path),
        }
    };
    let (new, old) = (beside("")?, beside("-old")?);
    let placed = (|| {
        std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
        unpack(archive, &new).map_err(|err| err.to_string())?;
        language_pack::check(&new)?;
        let replaces = pack.exists();
        if replaces {
            crate::platform::rename(&pack, &old).map_err(|err| err.to_string())?;
        }
        crate::platform::rename(&new, &pack).map_err(|err| {
            if replaces {
                let _ = crate::platform::rename(&old, &pack);
            }
            err.to_string()
        })
    })();
    let _ = std::fs::remove_dir_all(&new);
    if placed.is_ok() {
        let _ = std::fs::remove_dir_all(&old);
    }
    placed
}

/// Unpack `archive` into the folder `into`: the plain files in it, and
/// nothing that would be elsewhere.
fn unpack(archive: &[u8], into: &Path) -> std::io::Result<()> {
    let unzipped = flate2::read::GzDecoder::new(archive).take(UNPACKED_LIMIT);
    for entry in tar::Archive::new(unzipped).entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            continue;
        }
        let path = entry.path()?.into_owned();
        let inside = path.components().all(|c| matches!(c, Component::Normal(_)));
        if !kind.is_file() || !inside {
            let what = format!("{} does not belong in a pack", path.display());
            return Err(std::io::Error::other(what));
        }
        let path = into.join(path);
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::io::copy(&mut entry, &mut std::fs::File::create(path)?)?;
    }
    Ok(())
}

/// Packs to download, for the tests.
#[cfg(any(test, feature = "self-test"))]
pub(crate) mod toy {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    /// An archive of `files`.
    pub(crate) fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
        let zipped = flate2::write::GzEncoder::new(Vec::new(), Default::default());
        let mut tar = tar::Builder::new(zipped);
        for (path, bytes) in files {
            let mut header = tar::Header::new_ustar();
            // (Written as it is: `set_path` refuses a `..`.)
            header.as_old_mut().name[..path.len()].copy_from_slice(path.as_bytes());
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append(&header, *bytes).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap()
    }

    /// The offer of `archive` as the pack `id`.
    pub(crate) fn offer(id: &str, version: &str, archive: &[u8]) -> Offer {
        let sum = Sha256::digest(archive);
        Offer {
            id: id.to_string(),
            brings: id.to_uppercase(),
            version: version.to_string(),
            file: format!("{id}.tar.gz"),
            sha256: sum.iter().map(|byte| format!("{byte:02x}")).collect(),
        }
    }

    /// A server on this machine that has the pack `archive`, listed as
    /// `offer`; its address.
    pub(crate) fn serve(offer: &Offer, archive: Vec<u8>) -> String {
        let index = serde_json::json!({"format": 1, "packs": [{
            "id": offer.id, "brings": offer.brings, "version": offer.version,
            "file": offer.file, "sha256": offer.sha256,
        }]});
        let files = [
            ("/index.json".to_string(), index.to_string().into_bytes()),
            (format!("/{}", offer.file), archive),
        ];
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut lines = BufReader::new(&stream).lines().map_while(Result::ok);
                let request = lines.next().unwrap_or_default();
                lines.take_while(|line| !line.is_empty()).for_each(drop);
                let asked = request.split(' ').nth(1).unwrap_or_default();
                let found = files.iter().find(|(path, _)| path == asked);
                let (status, body) = match found {
                    Some((_, body)) => ("200 OK", body.as_slice()),
                    None => ("404 Not Found", &b""[..]),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let mut stream = &stream;
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(body);
            }
        });
        address
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A config folder, gone when dropped.
    struct Config(PathBuf);

    impl Config {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("lighted-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        /// What is in the config folder, hidden folders too.
        fn names(&self) -> Vec<String> {
            let entries = std::fs::read_dir(&self.0).unwrap().flatten();
            entries
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        }
    }

    impl Drop for Config {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A pack of JSON, whose grammar lighted has.
    fn json_pack(version: &str) -> Vec<u8> {
        toy::archive(&[
            (
                "extension.toml",
                format!("version = \"{version}\"").as_bytes(),
            ),
            ("languages/json/config.toml", b"grammar = \"json\""),
        ])
    }

    #[test]
    fn a_pack_is_installed_and_takes_the_place_of_the_old_one() {
        let config = Config::new("get-pack");
        let packs = config.0.join("languages");
        assert_eq!(installed_version(&packs, "x"), None);
        for version in ["1.0", "1.1"] {
            let archive = json_pack(version);
            install(&packs, &toy::offer("x", version, &archive), &archive).unwrap();
            assert_eq!(installed_version(&packs, "x").as_deref(), Some(version));
            assert_eq!(config.names(), ["languages"]);
        }
    }

    #[test]
    fn what_is_not_a_pack_leaves_the_old_one() {
        let config = Config::new("get-pack-bad");
        let packs = config.0.join("languages");
        let good = json_pack("1.0");
        install(&packs, &toy::offer("x", "1.0", &good), &good).unwrap();

        let bad: [&[(&str, &[u8])]; 4] = [
            &[("../out", b"")],
            &[("/out", b"")],
            &[("extension.toml", b"")],
            &[("languages/y/config.toml", b"grammar = \"y\"")],
        ];
        for files in bad {
            let archive = toy::archive(files);
            let installed = install(&packs, &toy::offer("x", "2", &archive), &archive);
            assert!(installed.is_err(), "{}", files[0].0);
        }
        // Not what is listed, and cut off.
        let other = toy::offer("x", "2", b"other");
        assert!(
            install(&packs, &other, &good)
                .unwrap_err()
                .contains("checksum")
        );
        let cut = &good[..good.len() / 2];
        assert!(install(&packs, &toy::offer("x", "2", cut), cut).is_err());

        assert_eq!(installed_version(&packs, "x").as_deref(), Some("1.0"));
        assert_eq!(config.names(), ["languages"]);
    }

    #[test]
    fn a_pack_made_by_hand_is_not_replaced() {
        let config = Config::new("get-pack-own");
        let packs = config.0.join("languages");
        std::fs::create_dir_all(packs.join("x/languages/mine")).unwrap();
        let archive = json_pack("1.0");
        let installed = install(&packs, &toy::offer("x", "1.0", &archive), &archive);
        assert!(installed.unwrap_err().contains("made by hand"));
        assert!(packs.join("x/languages/mine").is_dir());
    }

    #[test]
    fn the_list_is_read_without_names_that_are_paths() {
        let index = |id: &str, file: &str| {
            let pack = serde_json::json!({
                "id": id, "brings": "X", "version": "1", "file": file, "sha256": "0"
            });
            let index = serde_json::json!({"format": 1, "packs": [pack, {"id": "half"}]});
            parse_index(index.to_string().as_bytes()).unwrap().len()
        };
        assert_eq!(index("x", "x-1.tar.gz"), 1);
        assert_eq!(index("../x", "x"), 0);
        assert_eq!(index("x", "a/x"), 0);
        assert!(parse_index(b"{\"format\": 2}").is_err());
        assert!(parse_index(b"<html>").is_err());
    }

    #[test]
    fn a_pack_that_is_not_there_is_an_error() {
        let archive = json_pack("1.0");
        let mut offer = toy::offer("x", "1.0", &archive);
        let address = toy::serve(&offer, archive);
        assert_eq!(offers(&address).unwrap(), [offer.clone()]);
        offer.file = "gone.tar.gz".to_string();
        let got = get(&address, Path::new("/nowhere/languages"), &offer);
        assert!(got.unwrap_err().contains("404"));
    }
}
