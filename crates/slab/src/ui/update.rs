//! Asks GitHub for a newer version when the window opens, and installs it when the user says so.
use super::kit::*;
use super::*;
use formats::json::Value;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};

pub const SOURCE: &str = "https://github.com/floopcsbusiness/slab";
const LATEST: &str = "https://api.github.com/repos/floopcsbusiness/slab/releases/latest";
const FILE: &str = "SlabSetup.exe";
/// Several times what a setup file needs.
const MOST: usize = 100 << 20;

#[derive(Clone, Debug, PartialEq)]
struct Release {
    version: String,
    url: String,
    /// SHA-256 of the file, in small hex letters.
    digest: String,
}

enum Tell {
    New(Release),
    Failed(String),
}

#[derive(Default)]
pub struct State {
    line: Option<(Sender<Tell>, Receiver<Tell>)>,
    new: Option<Release>,
    /// Not now. It comes back the next time the window opens.
    later: bool,
    loading: bool,
}

/// `v1.10.0` as numbers. Anything else is no version.
pub fn version(s: &str) -> Option<[u32; 3]> {
    let parts: Option<Vec<u32>> = s.strip_prefix('v').unwrap_or(s).split('.').map(|n| n.parse().ok()).collect();
    parts?.try_into().ok()
}

/// The release in GitHub's answer, if it is newer than `own` and its file can be checked.
fn newer(answer: &[u8], own: &str) -> Option<Release> {
    let v: Value = serde_json::from_slice(answer).ok()?;
    let tag = v["tag_name"].as_str()?;
    if version(tag)? <= version(own)? {
        return None;
    }
    let file = v["assets"].as_array()?.iter().find(|a| a["name"] == FILE)?;
    let url = file["browser_download_url"].as_str().filter(|u| u.strip_prefix(SOURCE).is_some_and(|r| r.starts_with("/releases/download/")))?;
    let digest = file["digest"].as_str()?.strip_prefix("sha256:").filter(|d| d.len() == 64)?;
    Some(Release { version: tag.trim_start_matches('v').to_owned(), url: url.to_owned(), digest: digest.to_lowercase() })
}

fn sha256(b: &[u8]) -> Result<String> {
    let mut out = [0; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, b, &mut out) }.ok().map_err(|e| e.message())?;
    Ok(out.iter().map(|b| format!("{b:02x}")).collect())
}

fn setup_file() -> PathBuf {
    settings::cache().join(FILE)
}

/// Downloads the setup file and starts it. It closes this window, replaces the program and opens it again.
fn install(r: &Release) -> Result<()> {
    let all = web::get(&r.url, MOST, |_| None)?;
    if sha256(&all)? != r.digest {
        return Err("the file is not the one that was published".into());
    }
    let to = setup_file();
    std::fs::create_dir_all(settings::cache()).and_then(|_| std::fs::write(&to, all)).map_err(|e| format!("{}: {e}", to.display()))?;
    std::process::Command::new(&to).arg("--update").spawn().map(|_| ()).map_err(|e| e.to_string())
}

impl App {
    /// A line above the page when there is a newer version.
    pub fn update_line(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if self.set.general.updates && self.update.line.is_none() {
            let (tell, told) = channel();
            self.update.line = Some((tell.clone(), told));
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                // From the last update.
                let _ = std::fs::remove_file(setup_file());
                // Without a connection there is nothing to tell.
                let Some(r) = web::get(LATEST, 1 << 20, |_| None).ok().and_then(|a| newer(&a, env!("CARGO_PKG_VERSION"))) else { return };
                let _ = tell.send(Tell::New(r));
                ctx.request_repaint();
            });
        }
        while let Some(t) = self.update.line.as_ref().and_then(|l| l.1.try_recv().ok()) {
            match t {
                Tell::New(r) => self.update.new = Some(r),
                Tell::Failed(why) => {
                    self.update.loading = false;
                    crate::log(&format!("update: {why}"));
                    self.say(format!("SLAB was not updated: {why}"), true);
                }
            }
        }
        let Some(r) = self.update.new.clone() else { return };
        let there = self.set.general.updates && !self.update.later;
        start::notice(ui, "update", there, &format!("SLAB {} is out. You have {}.", r.version, env!("CARGO_PKG_VERSION")), |ui| {
            if self.update.loading {
                text(ui, "Downloading. SLAB closes and opens again.", 13.0, pal().on);
                return;
            }
            if Push::icon(CLOSE).small().named(ui, "Not now").clicked() {
                self.update.later = true;
            }
            if ui.add(Push::new("Update").small()).clicked() {
                let Some((tell, _)) = &self.update.line else { return };
                self.update.loading = true;
                let tell = tell.clone();
                std::thread::spawn(move || {
                    if let Err(why) = install(&r) {
                        let _ = tell.send(Tell::Failed(why));
                        ctx.request_repaint();
                    }
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_numbers() {
        assert!(version("1.10.0") > version("v1.9.0"));
        assert!(version("v2.0.0") > version("1.99.99"));
        assert_eq!(version("v1.2.3"), Some([1, 2, 3]));
        for bad in ["", "v", "1.2", "1.2.3.4", "1.2.x", "1.2.3-beta", "latest", "1.2.99999999999"] {
            assert_eq!(version(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_newer_releases_that_can_be_checked() {
        let digest = format!("sha256:{}", "A".repeat(64));
        let good = format!("{SOURCE}/releases/download/v1.10.0/{FILE}");
        let answer = |tag: &str, url: &str, digest: &str| {
            let other = serde_json::json!({ "name": "other.zip" });
            serde_json::json!({ "tag_name": tag, "assets": [other, { "name": FILE, "browser_download_url": url, "digest": digest }] }).to_string().into_bytes()
        };
        let r = newer(&answer("v1.10.0", &good, &digest), "1.9.0").expect("newer");
        assert_eq!((r.version.as_str(), r.url.as_str(), r.digest.as_str()), ("1.10.0", good.as_str(), "a".repeat(64).as_str()));
        assert_eq!(newer(&answer("v1.10.0", &good, &digest), "1.10.0"), None);
        assert_eq!(newer(&answer("v1.10.0", &good, &digest), "1.11.0"), None);
        assert_eq!(newer(&answer("newest", &good, &digest), "1.9.0"), None);
        assert_eq!(newer(&answer("v1.10.0", &good, ""), "1.9.0"), None);
        assert_eq!(newer(&answer("v1.10.0", "https://example.com/SlabSetup.exe", &digest), "1.9.0"), None);
        assert_eq!(newer(&answer("v1.10.0", &good.replace("https", "http"), &digest), "1.9.0"), None);
        assert_eq!(newer(br#"{"tag_name":"v1.10.0"}"#, "1.9.0"), None);
        assert_eq!(newer(br#"{"message":"Not Found"}"#, "1.9.0"), None);
        assert_eq!(newer(b"<html>", "1.9.0"), None);
    }

    #[test]
    fn digest() {
        assert_eq!(sha256(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
