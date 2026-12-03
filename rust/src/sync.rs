//! Talks to the private saves repo. Same layout and password format as Isaac Sync 1.x (C#):
//! users/<name>/account.json {salt, hash}  (PBKDF2-SHA256, 200k rounds, 32 bytes, base64)
//! users/<name>/<folder>/<save>.dat        the save files
//! users/<name>/sessions.json              one entry per play session (new in 2.0)
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const REPO: &str = "bj4978693-sketch/isaac-saves";
const TOKEN: &str = env!("SYNC_TOKEN");

pub fn folders() -> Vec<(&'static str, PathBuf)> {
    let docs = std::env::var("USERPROFILE").map(PathBuf::from).unwrap_or_default().join("Documents");
    vec![
        ("onlinefix", PathBuf::from(r"C:\Users\Public\Documents\OnlineFix\250900\Saves")),
        ("mygames", docs.join("My Games").join("Binding of Isaac Repentance+")),
    ]
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct Session {
    pub time: String, // RFC 3339, UTC
    pub pc: String,
    pub minutes: u32,
    pub slots: Vec<SlotChange>,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct SlotChange {
    pub slot: u8,
    pub new_items: Vec<u16>,
    pub new_achievements: u32,
    /// a run was saved in this slot and is waiting to be continued
    #[serde(default)]
    pub run_saved: bool,
}

pub struct Client {
    pub user: String,
    /// parts not synced on this PC ("progress1", "run3", ...)
    pub skip: Vec<String>,
    agent: ureq::Agent,
}

/// Which part of which save slot a file is: "progress1" for (rep+)persistentgamedata1.dat,
/// "run1" for (rep+)gamestate1.dat. Anything else isn't a slot file.
pub fn part_of(name: &str) -> Option<String> {
    let base = name.trim_start_matches("rep+").strip_suffix(".dat")?;
    let (kind, slot) = if let Some(n) = base.strip_prefix("persistentgamedata") { ("progress", n) }
                       else if let Some(n) = base.strip_prefix("gamestate") { ("run", n) } else { return None };
    (slot.len() == 1 && slot.chars().all(|c| c.is_ascii_digit())).then(|| format!("{kind}{slot}"))
}

type R<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String { e.to_string() }

pub fn valid_name(u: &str) -> bool {
    (3..=20).contains(&u.len()) && u.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn hash(password: &str, salt: &[u8]) -> String {
    let mut out = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password.as_bytes(), salt, 200_000, &mut out);
    B64.encode(out)
}

pub fn blob_sha(data: &[u8]) -> String {
    let mut h = Sha1::new();
    h.update(format!("blob {}\0", data.len()).as_bytes());
    h.update(data);
    format!("{:x}", h.finalize())
}

pub fn pc_name() -> String { std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into()) }

impl Client {
    pub fn new(user: &str) -> Self {
        let agent = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(60)).user_agent("IsaacSync").build();
        Client { user: user.to_lowercase(), skip: vec![], agent }
    }

    fn skipped(&self, name: &str) -> bool { part_of(name).map(|p| self.skip.contains(&p)).unwrap_or(false) }

    fn url(&self, path: &str) -> String { format!("https://api.github.com/repos/{REPO}/{path}") }
    fn dir(&self, p: &str) -> String { format!("users/{}/{}", self.user, p) }

    fn get(&self, url: &str) -> R<Option<Value>> {
        match self.agent.get(url).set("Authorization", &format!("Bearer {TOKEN}")).set("Accept", "application/vnd.github+json").call() {
            Ok(r) => r.into_json().map(Some).map_err(err),
            Err(ureq::Error::Status(404, _)) => Ok(None),
            Err(ureq::Error::Status(401, _)) => Err("Isaac Sync's key was rejected. It may have expired: ask for a new version.".into()),
            Err(e) => Err(format!("Can't reach the server: {e}")),
        }
    }

    fn put(&self, path: &str, bytes: &[u8], message: &str, sha: Option<&str>) -> R<()> {
        let mut body = json!({ "message": message, "content": B64.encode(bytes) });
        if let Some(s) = sha { body["sha"] = json!(s); }
        self.agent.put(&self.url(&format!("contents/{path}"))).set("Authorization", &format!("Bearer {TOKEN}"))
            .send_json(body).map(|_| ()).map_err(|e| format!("Upload failed: {e}"))
    }

    fn file(&self, path: &str) -> R<Option<(Vec<u8>, String)>> {
        Ok(match self.get(&self.url(&format!("contents/{path}")))? {
            Some(v) => {
                let content = v["content"].as_str().unwrap_or("").replace('\n', "");
                Some((B64.decode(content).map_err(err)?, v["sha"].as_str().unwrap_or("").to_string()))
            }
            None => None,
        })
    }

    pub fn login(&self, password: &str, create: bool) -> R<()> {
        if !valid_name(&self.user) { return Err("Username: 3-20 letters, numbers, - or _.".into()); }
        if password.len() < 4 { return Err("Password: at least 4 characters.".into()); }
        let path = self.dir("account.json");
        let existing = self.file(&path)?;
        if create {
            if existing.is_some() { return Err("That username is taken. Pick another, or log in.".into()); }
            let mut salt = [0u8; 16];
            getrandom::getrandom(&mut salt).map_err(err)?;
            let acct = json!({ "salt": B64.encode(salt), "hash": hash(password, &salt) });
            return self.put(&path, acct.to_string().as_bytes(), &format!("new account {}", self.user), None);
        }
        let (bytes, _) = existing.ok_or("No account with that username. Press Create account.")?;
        let acct: Value = serde_json::from_slice(&bytes).map_err(err)?;
        let salt = B64.decode(acct["salt"].as_str().unwrap_or("")).map_err(err)?;
        if hash(password, &salt) != acct["hash"].as_str().unwrap_or("") { return Err("Wrong password.".into()); }
        Ok(())
    }

    fn remote(&self, folder: &str) -> R<HashMap<String, String>> {
        let list = self.get(&self.url(&format!("contents/{}", self.dir(folder))))?.unwrap_or(json!([]));
        Ok(list.as_array().into_iter().flatten()
            .filter(|f| f["type"] == "file")
            .map(|f| (f["name"].as_str().unwrap_or("").to_string(), f["sha"].as_str().unwrap_or("").to_string()))
            .collect())
    }

    /// Before playing: every save that differs from the cloud is replaced by it (old copy backed up).
    pub fn download(&self, status: &dyn Fn(String)) -> R<u32> {
        let mut changed = 0;
        for (folder, path) in folders() {
            status(format!("Checking {folder} saves..."));
            for (name, sha) in self.remote(folder)? {
                let local = path.join(&name);
                if !name.ends_with(".dat") || self.skipped(&name) || std::fs::read(&local).map(|b| blob_sha(&b) == sha).unwrap_or(false) { continue; }
                let (bytes, _) = self.file(&format!("{}/{}", self.dir(folder), name))?.ok_or("file vanished")?;
                std::fs::create_dir_all(&path).map_err(err)?;
                if local.exists() { backup(&local)?; }
                std::fs::write(&local, bytes).map_err(err)?;
                changed += 1;
            }
        }
        Ok(changed)
    }

    /// After playing: upload every save that changed on this PC.
    pub fn upload(&self, status: &dyn Fn(String)) -> R<u32> {
        let mut sent = 0;
        for (folder, path) in folders() {
            let Ok(entries) = std::fs::read_dir(&path) else { continue };
            status(format!("Uploading {folder} saves..."));
            let remote = self.remote(folder)?;
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if !name.ends_with(".dat") || self.skipped(&name) { continue; }
                let bytes = std::fs::read(e.path()).map_err(err)?;
                let rsha = remote.get(&name);
                if rsha.map(|s| *s == blob_sha(&bytes)).unwrap_or(false) { continue; }
                self.put(&format!("{}/{}", self.dir(folder), name), &bytes, &format!("{}: {folder}/{name}", pc_name()), rsha.map(|s| s.as_str()))?;
                sent += 1;
            }
        }
        Ok(sent)
    }

    pub fn sessions(&self) -> R<Vec<Session>> {
        Ok(match self.file(&self.dir("sessions.json"))? {
            Some((b, _)) => serde_json::from_slice(&b).unwrap_or_default(),
            None => vec![],
        })
    }

    pub fn add_session(&self, s: Session) -> R<()> {
        let path = self.dir("sessions.json");
        let (mut list, sha): (Vec<Session>, Option<String>) = match self.file(&path)? {
            Some((b, sha)) => (serde_json::from_slice(&b).unwrap_or_default(), Some(sha)),
            None => (vec![], None),
        };
        list.insert(0, s);
        list.truncate(100);
        self.put(&path, &serde_json::to_vec_pretty(&list).map_err(err)?, &format!("{}: session", pc_name()), sha.as_deref())
    }
}

fn backup(file: &Path) -> R<()> {
    let dir = crate::config::dir().join("backups").join(chrono::Local::now().format("%Y%m%d-%H%M%S").to_string());
    std::fs::create_dir_all(&dir).map_err(err)?;
    let parent = file.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    std::fs::copy(file, dir.join(format!("{parent}_{}", file.file_name().unwrap().to_string_lossy()))).map_err(err)?;
    Ok(())
}

// ---------------------------------------------------------------- what a session changed

/// (achievements unlocked, items seen) in a persistentgamedata save, read from its section table.
pub fn progress(d: &[u8]) -> Option<(Vec<bool>, Vec<bool>)> {
    if d.len() < 0x40 || &d[..11] != b"ISAACNGSAVE" { return None; }
    let lens = [1usize, 4, 4, 1, 1, 1, 1, 4, 4, 1];
    let (mut ofs, mut secs) = (0x14usize, vec![]);
    for l in lens {
        let n = u32::from_le_bytes(d.get(ofs + 8..ofs + 12)?.try_into().ok()?) as usize;
        ofs += 12;
        secs.push((ofs, n));
        ofs += n * l;
        if ofs > d.len() { return None; }
    }
    let flags = |(o, n): (usize, usize)| (0..n).map(|i| d[o + i] != 0).collect::<Vec<_>>();
    Some((flags(secs[0]), flags(secs[3])))
}

/// Save slots as they are now: slot number -> file bytes (the onlinefix folder is what this Isaac uses).
/// Save slots as they are now: slot -> (progress file, saved-run file; empty if no run is saved).
pub fn snapshot() -> HashMap<u8, (Vec<u8>, Vec<u8>)> {
    let (_, path) = folders().remove(0);
    (1..=3u8).filter_map(|s| {
        let persist = std::fs::read(path.join(format!("rep+persistentgamedata{s}.dat"))).ok()?;
        Some((s, (persist, std::fs::read(path.join(format!("rep+gamestate{s}.dat"))).unwrap_or_default())))
    }).collect()
}

pub fn changes(before: &HashMap<u8, (Vec<u8>, Vec<u8>)>, after: &HashMap<u8, (Vec<u8>, Vec<u8>)>) -> Vec<SlotChange> {
    let mut out = vec![];
    for (slot, (now, run)) in after {
        let Some((ach1, items1)) = progress(now) else { continue };
        let (ach0, items0) = before.get(slot).and_then(|b| progress(&b.0)).unwrap_or_default();
        let was = |v: &Vec<bool>, i: usize| v.get(i).copied().unwrap_or(false);
        let new_items: Vec<u16> = (1..items1.len()).filter(|&i| items1[i] && !was(&items0, i)).map(|i| i as u16).collect();
        let new_achievements = (1..ach1.len()).filter(|&i| ach1[i] && !was(&ach0, i)).count() as u32;
        let touched = before.get(slot).map(|b| (&b.0, &b.1)) != Some((now, run));
        if !new_items.is_empty() || new_achievements > 0 || touched {
            out.push(SlotChange { slot: *slot, new_items, new_achievements, run_saved: !run.is_empty() });
        }
    }
    out.sort_by_key(|c| c.slot);
    out
}

pub fn item_name(id: u16) -> String {
    static TABLE: std::sync::OnceLock<HashMap<u16, &'static str>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| include_str!("items.tsv").lines().filter_map(|l| {
        let (a, b) = l.split_once('\t')?;
        Some((a.parse().ok()?, b))
    }).collect()).get(&id).map(|s| s.to_string()).unwrap_or_else(|| format!("Item #{id}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blob_sha_matches_git() { assert_eq!(blob_sha(b"hello\n"), "ce013625030ba8dba906f756967f9e9ca394464a"); }
    #[test]
    fn hash_matches_dotnet_pbkdf2() {
        // same inputs give the same 32-byte PBKDF2-SHA256 as .NET's Rfc2898DeriveBytes.Pbkdf2 (checked by the 1.x test account)
        assert_eq!(hash("hunter22", &[0u8; 16]), "cKJqY/kuNPjRfzLvUd/vAl7TxtB3U1ocNh1Z+HVgk6o=");
    }
    /// a fake save with 5 achievements and 5 items, the given ones set
    fn save(ach: &[usize], items: &[usize]) -> Vec<u8> {
        let mut d = b"ISAACNGSAVE09R  ".to_vec();
        d.resize(0x14, 0);
        for (i, len) in [1usize, 4, 4, 1, 1, 1, 1, 4, 4, 1].iter().enumerate() {
            let n = 5usize;
            d.extend([0u8; 8]);
            d.extend((n as u32).to_le_bytes());
            let start = d.len();
            d.resize(start + n * len, 0);
            let set = if i == 0 { ach } else if i == 3 { items } else { &[] };
            for &k in set { d[start + k] = 1; }
        }
        d.resize(d.len() + 4, 0);
        d
    }

    #[test]
    fn session_changes() {
        let before = HashMap::from([(1u8, (save(&[1], &[1]), vec![]))]);
        let after = HashMap::from([(1u8, (save(&[1, 2], &[1, 3]), vec![7u8]))]);
        let c = changes(&before, &after);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].new_items, vec![3]);
        assert_eq!(c[0].new_achievements, 1);
        assert!(c[0].run_saved);
        // nothing changed, no run: slot not listed
        let same = HashMap::from([(1u8, (save(&[1], &[1]), vec![]))]);
        assert!(changes(&same, &same).is_empty());
    }

    #[test]
    fn parts() {
        assert_eq!(part_of("rep+persistentgamedata2.dat").as_deref(), Some("progress2"));
        assert_eq!(part_of("gamestate3.dat").as_deref(), Some("run3"));
        assert_eq!(part_of("rep+rerunstate1.dat"), None);
        let mut c = Client::new("x");
        c.skip = vec!["run2".into()];
        assert!(c.skipped("rep+gamestate2.dat") && !c.skipped("rep+gamestate1.dat") && !c.skipped("rep+persistentgamedata2.dat"));
    }

    #[test]
    fn names() { assert_eq!(item_name(1), "Sad Onion"); assert_eq!(item_name(9999), "Item #9999"); }
}

#[cfg(test)]
mod live {
    use super::*;
    // cargo test --release -- --ignored live_account   (needs network and the built-in key)
    #[test]
    #[ignore]
    fn live_account() {
        let c = Client::new("zz_rusttest");
        c.login("hunter22", true).unwrap();
        assert!(c.login("hunter22", true).unwrap_err().contains("taken"));
        assert!(c.login("nope1", false).unwrap_err().contains("Wrong"));
        c.login("hunter22", false).unwrap();
        assert!(c.sessions().unwrap().is_empty());
        c.add_session(Session { time: "2026-12-02T09:00:00Z".into(), pc: "TEST".into(), minutes: 5,
                                slots: vec![SlotChange { slot: 1, new_items: vec![1, 118], new_achievements: 1, run_saved: true }] }).unwrap();
        let s = c.sessions().unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].slots[0].new_items, vec![1, 118]);
    }
}
