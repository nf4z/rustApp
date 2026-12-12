use reqwest::blocking::Client;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf, sync::mpsc::{self, Receiver, Sender}, thread, time::Duration};

const RELEASE_API: &str = "https://api.github.com/repos/nf4z/rustApp/releases/latest";
pub enum UpdateMessage { Status(String), Ready(PathBuf) }

pub fn start() -> Receiver<UpdateMessage> {
    let (tx, rx) = mpsc::channel();
    thread::Builder::new().name("release-updater".into()).spawn(move || loop {
        match Client::builder().connect_timeout(Duration::from_secs(8)).timeout(Duration::from_secs(120))
            .user_agent(concat!("RobloxArchiveDashboard/", env!("CARGO_PKG_VERSION"))).build() {
            Ok(client) => match check(&client) {
                Ok(Some(path)) => { let _ = tx.send(UpdateMessage::Ready(path)); return; }
                Ok(None) => { let _ = tx.send(UpdateMessage::Status("Up to date".into())); }
                Err(e) => { let _ = tx.send(UpdateMessage::Status(format!("Update check failed: {e}"))); }
            },
            Err(e) => { let _ = tx.send(UpdateMessage::Status(format!("Updater unavailable: {e}"))); }
        }
        thread::sleep(Duration::from_secs(300));
    }).expect("updater thread");
    rx
}

fn check(client: &Client) -> Result<Option<PathBuf>, String> {
    let release: Value = client.get(RELEASE_API).header("Accept","application/vnd.github+json")
        .send().map_err(|e|e.to_string())?.error_for_status().map_err(|e|e.to_string())?
        .json().map_err(|e|e.to_string())?;
    let tag = release["tag_name"].as_str().ok_or("Release tag missing")?.trim_start_matches('v');
    let latest = semver::Version::parse(tag).map_err(|e|e.to_string())?;
    let current = semver::Version::parse(env!("CARGO_PKG_VERSION")).map_err(|e|e.to_string())?;
    if latest <= current { return Ok(None); }
    let assets = release["assets"].as_array().ok_or("Release assets missing")?;
    let url_for = |name: &str| -> Result<String,String> {
        assets.iter().find(|a|a["name"].as_str()==Some(name))
            .and_then(|a|a["browser_download_url"].as_str()).map(str::to_owned)
            .ok_or_else(||format!("Release asset missing: {name}"))
    };
    let get = |url: &str| -> Result<Vec<u8>,String> {
        Ok(client.get(url).send().map_err(|e|e.to_string())?.error_for_status().map_err(|e|e.to_string())?
            .bytes().map_err(|e|e.to_string())?.to_vec())
    };
    let sums = String::from_utf8(get(&url_for("SHA256SUMS.txt")?)?).map_err(|e|e.to_string())?;
    let expected = sums.lines().find_map(|line| {
        let mut p=line.split_whitespace(); let hash=p.next()?; let name=p.next()?.trim_start_matches('*');
        (name=="roblox-archive-dashboard.exe").then(||hash.to_ascii_lowercase())
    }).ok_or("Executable checksum not found")?;
    let bytes = get(&url_for("roblox-archive-dashboard.exe")?)?;
    let actual = format!("{:x}",Sha256::digest(&bytes));
    if actual != expected { return Err("SHA-256 verification failed".into()); }
    let path = std::env::temp_dir().join(format!("roblox-archive-update-{tag}.exe"));
    fs::write(&path,bytes).map_err(|e|e.to_string())?;
    Ok(Some(path))
}

#[cfg(windows)]
pub fn install_and_restart(new_exe: PathBuf) -> Result<(),String> {
    use std::{os::windows::process::CommandExt, process::Command};
    let current = std::env::current_exe().map_err(|e|e.to_string())?;
    let pid = std::process::id();
    let ps = std::env::temp_dir().join(format!("roblox-archive-updater-{pid}.ps1"));
    let q = |p:&std::path::Path| p.to_string_lossy().replace('\'',"''");
    let script = format!(r#"$ErrorActionPreference='Stop'
Wait-Process -Id {pid} -ErrorAction SilentlyContinue
$current='{current}'
$new='{new}'
$backup="$current.previous"
try {{
  Copy-Item -LiteralPath $current -Destination $backup -Force
  Copy-Item -LiteralPath $new -Destination $current -Force
  Start-Process -FilePath $current
  Remove-Item -LiteralPath $new -Force -ErrorAction SilentlyContinue
  Remove-Item -LiteralPath $backup -Force -ErrorAction SilentlyContinue
}} catch {{
  if (Test-Path -LiteralPath $backup) {{ Copy-Item -LiteralPath $backup -Destination $current -Force; Start-Process -FilePath $current }}
}}
Remove-Item -LiteralPath $PSCommandPath -Force -ErrorAction SilentlyContinue
"#, current=q(&current), new=q(&new_exe), pid=pid);
    fs::write(&ps,script).map_err(|e|e.to_string())?;
    Command::new("powershell.exe").args(["-NoProfile","-NonInteractive","-ExecutionPolicy","Bypass","-WindowStyle","Hidden","-File"])
        .arg(ps).creation_flags(0x08000000).spawn().map_err(|e|e.to_string())?;
    Ok(())
}
#[cfg(not(windows))]
pub fn install_and_restart(_:PathBuf)->Result<(),String>{Err("Windows only".into())}
