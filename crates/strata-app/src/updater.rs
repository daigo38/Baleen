use crate::app::{App, UserEvent};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub(crate) const BUNDLE_ID: &str = "jp.co.ai-zen.Strata";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Manifest {
    pub version: String,
    #[serde(default)]
    pub build: u64,
    #[serde(default)]
    pub pub_date: String,
    #[serde(default)]
    pub notes: String,
    pub url: String,
    pub sha256: String,
    pub signature: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum UpdateStatus {
    Idle,
    Unconfigured,
    Checking,
    UpToDate,
    Available,
    Downloading,
    Error,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateState {
    pub status: UpdateStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl UpdateState {
    pub(crate) fn idle() -> Self {
        Self::message(UpdateStatus::Idle, "まだ確認していません。")
    }

    pub(crate) fn unconfigured() -> Self {
        Self::message(UpdateStatus::Unconfigured, "配布元 URL が未設定です")
    }

    pub(crate) fn checking() -> Self {
        Self::message(UpdateStatus::Checking, "アップデートを確認しています…")
    }

    pub(crate) fn up_to_date() -> Self {
        Self::message(UpdateStatus::UpToDate, "最新版です。")
    }

    pub(crate) fn available(manifest: &Manifest) -> Self {
        Self {
            status: UpdateStatus::Available,
            version: Some(manifest.version.clone()),
            build: Some(manifest.build),
            notes: (!manifest.notes.trim().is_empty()).then(|| manifest.notes.clone()),
            message: Some(format!(
                "新しいバージョン v{} を利用できます。",
                manifest.version
            )),
        }
    }

    pub(crate) fn downloading(manifest: &Manifest) -> Self {
        Self {
            status: UpdateStatus::Downloading,
            version: Some(manifest.version.clone()),
            build: Some(manifest.build),
            notes: None,
            message: Some("アップデートをダウンロードしています…".to_string()),
        }
    }

    pub(crate) fn error(message: impl Into<String>) -> Self {
        Self::message(UpdateStatus::Error, message)
    }

    fn message(status: UpdateStatus, message: impl Into<String>) -> Self {
        Self {
            status,
            version: None,
            build: None,
            notes: None,
            message: Some(message.into()),
        }
    }
}

pub(crate) enum UpdateEvent {
    Checked {
        result: Result<CheckedUpdate, String>,
    },
    InstallFinished(Result<(), String>),
}

pub(crate) struct CheckedUpdate {
    pub manifest: Option<Manifest>,
    pub state: UpdateState,
}

pub(crate) fn compare_versions(a: &str, b: &str) -> Ordering {
    fn parts(value: &str) -> [u64; 3] {
        let value = value.trim();
        let value = value
            .strip_prefix('v')
            .or_else(|| value.strip_prefix('V'))
            .unwrap_or(value);
        let core = value.split(['-', '+']).next().unwrap_or(value);
        let mut out = [0u64; 3];
        for (slot, part) in out.iter_mut().zip(core.split('.')) {
            *slot = part.trim().parse::<u64>().unwrap_or(0);
        }
        out
    }
    parts(a).cmp(&parts(b))
}

pub(crate) fn is_newer(manifest: &Manifest, current_version: &str, current_build: u64) -> bool {
    match compare_versions(&manifest.version, current_version) {
        Ordering::Greater => true,
        Ordering::Equal => manifest.build > current_build,
        Ordering::Less => false,
    }
}

pub(crate) fn signed_payload(manifest: &Manifest) -> String {
    format!(
        "strata-update-v1\n{}\n{}\n{}",
        manifest.version,
        manifest.sha256.to_lowercase(),
        manifest.url
    )
}

pub(crate) fn verify_signature(manifest: &Manifest, public_key: &str) -> Result<(), String> {
    let key_bytes = STANDARD
        .decode(public_key.trim())
        .map_err(|_| "更新公開鍵を読み取れません。".to_string())?;
    let key_array: [u8; 32] = key_bytes
        .try_into()
        .map_err(|_| "更新公開鍵の形式が正しくありません。".to_string())?;
    let key = VerifyingKey::from_bytes(&key_array)
        .map_err(|_| "更新公開鍵の形式が正しくありません。".to_string())?;
    let signature_bytes = STANDARD
        .decode(manifest.signature.trim())
        .map_err(|_| "更新署名を読み取れません。".to_string())?;
    let signature_array: [u8; 64] = signature_bytes
        .try_into()
        .map_err(|_| "更新署名の形式が正しくありません。".to_string())?;
    let signature = Signature::from_bytes(&signature_array);
    key.verify_strict(signed_payload(manifest).as_bytes(), &signature)
        .map_err(|_| "更新署名を確認できませんでした。".to_string())
}

pub(crate) fn validate_manifest(manifest: &Manifest) -> Result<(), String> {
    if manifest.version.trim().is_empty() {
        return Err("更新情報のバージョンを確認できません。".to_string());
    }
    let sha = manifest.sha256.trim();
    if sha.len() != 64 || !sha.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("更新情報のハッシュを確認できません。".to_string());
    }
    if manifest.url.trim().is_empty() {
        return Err("更新ファイルの URL を確認できません。".to_string());
    }
    Ok(())
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub(crate) fn verify_sha256(bytes: &[u8], expected: &str) -> Result<(), String> {
    if sha256_hex(bytes).eq_ignore_ascii_case(expected.trim()) {
        Ok(())
    } else {
        Err("更新ファイルの検証に失敗しました。".to_string())
    }
}

pub(crate) fn dev_config_allowed() -> bool {
    cfg!(any(debug_assertions, test))
}

pub(crate) fn url_allowed(url: &str, allow_local: bool) -> bool {
    if url.starts_with("https://") {
        return true;
    }
    if allow_local {
        return url.starts_with("http://127.0.0.1:")
            || url.starts_with("http://localhost:")
            || url.starts_with("file://");
    }
    false
}

fn bundle_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    for ancestor in exe.ancestors() {
        if ancestor.extension().and_then(|ext| ext.to_str()) == Some("app") && ancestor.is_dir() {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

fn bundle_plist_path() -> Option<PathBuf> {
    Some(bundle_root()?.join("Contents").join("Info.plist"))
}

fn plist_string_at(path: &Path, key: &str) -> Option<String> {
    let value = plist::Value::from_file(path).ok()?;
    let dictionary = value.into_dictionary()?;
    let text = dictionary.get(key)?.as_string()?.trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn plist_string(key: &str) -> Option<String> {
    plist_string_at(&bundle_plist_path()?, key)
}

fn plist_value(key: &str) -> Option<plist::Value> {
    let value = plist::Value::from_file(bundle_plist_path()?).ok()?;
    let dictionary = value.into_dictionary()?;
    dictionary.get(key).cloned()
}

pub(crate) fn public_key() -> Option<String> {
    if dev_config_allowed() {
        if let Ok(value) = std::env::var("STRATA_UPDATE_PUBKEY") {
            let value = value.trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    plist_string("StrataUpdatePublicKey")
}

pub(crate) fn feed_url() -> Option<String> {
    if let Ok(value) = std::env::var("STRATA_UPDATE_URL") {
        let value = value.trim();
        if !value.is_empty() {
            return Some(value.to_string());
        }
    }
    plist_string("StrataUpdateFeedURL")
}

pub(crate) fn current_version() -> (String, u64) {
    let version = plist_string("CFBundleShortVersionString")
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
    let build = plist_value("CFBundleVersion")
        .and_then(|value| {
            value
                .as_unsigned_integer()
                .or_else(|| {
                    value
                        .as_signed_integer()
                        .and_then(|number| u64::try_from(number).ok())
                })
                .or_else(|| value.as_string().and_then(|text| text.trim().parse().ok()))
        })
        .unwrap_or(0);
    (version, build)
}

fn curl_command() -> &'static str {
    if cfg!(target_os = "macos") {
        "/usr/bin/curl"
    } else {
        "curl"
    }
}

fn run_curl(args: &[&str], error: &str) -> Result<Vec<u8>, String> {
    let output = Command::new(curl_command())
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|_| error.to_string())?;
    if !output.status.success() {
        return Err(error.to_string());
    }
    Ok(output.stdout)
}

pub(crate) fn check_for_update(
    feed: &str,
    public_key: &str,
    current_version: &str,
    current_build: u64,
) -> Result<CheckedUpdate, String> {
    let body = run_curl(
        &["-fsSL", "--max-time", "20", feed],
        "更新情報を取得できませんでした。",
    )?;
    let manifest: Manifest = serde_json::from_slice(&body)
        .map_err(|_| "更新情報を読み取れませんでした。".to_string())?;
    validate_manifest(&manifest)?;
    verify_signature(&manifest, public_key)?;
    if !url_allowed(&manifest.url, dev_config_allowed()) {
        return Err("更新ファイルの URL を確認できません。".to_string());
    }
    if is_newer(&manifest, current_version, current_build) {
        Ok(CheckedUpdate {
            state: UpdateState::available(&manifest),
            manifest: Some(manifest),
        })
    } else {
        Ok(CheckedUpdate {
            manifest: None,
            state: UpdateState::up_to_date(),
        })
    }
}

#[cfg(target_os = "macos")]
struct StageGuard {
    path: PathBuf,
    armed: bool,
}

#[cfg(target_os = "macos")]
impl StageGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

#[cfg(target_os = "macos")]
impl Drop for StageGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

#[cfg(target_os = "macos")]
fn dir_writable(path: &Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    unsafe { libc::access(c_path.as_ptr(), libc::W_OK) == 0 }
}

#[cfg(target_os = "macos")]
fn create_stage_dir(parent: &Path) -> Result<PathBuf, String> {
    use std::os::unix::fs::DirBuilderExt;
    use std::time::{SystemTime, UNIX_EPOCH};
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    for attempt in 0..20 {
        let path = parent.join(format!(
            ".strata-update-{}-{}-{}",
            std::process::id(),
            stamp,
            attempt
        ));
        match std::fs::DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => {
                return Err(
                    "アップデート用の一時フォルダを作成できませんでした。".to_string(),
                )
            }
        }
    }
    Err("アップデート用の一時フォルダを作成できませんでした。".to_string())
}

pub(crate) fn install_update(manifest: &Manifest, public_key: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        install_update_macos(manifest, public_key)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (manifest, public_key);
        Err("この環境ではアプリ内アップデートを利用できません。".to_string())
    }
}

#[cfg(target_os = "macos")]
fn install_update_macos(manifest: &Manifest, public_key: &str) -> Result<(), String> {
    validate_manifest(manifest)?;
    if !url_allowed(&manifest.url, dev_config_allowed()) {
        return Err("更新ファイルの URL を確認できません。".to_string());
    }
    verify_signature(manifest, public_key)?;

    let exe = std::env::current_exe()
        .map_err(|_| "実行中の場所を確認できませんでした。".to_string())?;
    let target_app = bundle_root().ok_or_else(|| {
        "インストール済みの Strata.app から実行していないため、アプリ内ではアップデートできません。"
            .to_string()
    })?;
    if !exe.starts_with(&target_app) {
        return Err(
            "インストール済みの Strata.app から実行していないため、アプリ内ではアップデートできません。"
                .to_string(),
        );
    }
    if target_app.file_name().and_then(|name| name.to_str()) != Some("Strata.app") {
        return Err("Strata.app の保存場所を確認できませんでした。".to_string());
    }
    let parent = target_app
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .ok_or_else(|| "Strata.app の保存場所を確認できませんでした。".to_string())?;
    if !dir_writable(parent) {
        return Err(
            "Strata.app の保存場所に書き込めないため、アップデートできません。Applications フォルダなど書き込める場所にあることを確認してください。"
                .to_string(),
        );
    }

    let stage = create_stage_dir(parent)?;
    let mut guard = StageGuard::new(stage.clone());

    let zip_path = stage.join("update.zip");
    let zip_text = zip_path
        .to_str()
        .ok_or_else(|| "アップデート用の一時フォルダを作成できませんでした。".to_string())?;
    run_curl(
        &[
            "-fsSL",
            "--max-time",
            "300",
            "-o",
            zip_text,
            manifest.url.trim(),
        ],
        "更新ファイルをダウンロードできませんでした。",
    )?;
    let bytes = std::fs::read(&zip_path)
        .map_err(|_| "更新ファイルを読み込めませんでした。".to_string())?;
    verify_sha256(&bytes, &manifest.sha256)?;
    drop(bytes);

    let extract = stage.join("extract");
    std::fs::create_dir_all(&extract)
        .map_err(|_| "アップデート用の一時フォルダを作成できませんでした。".to_string())?;
    let extracted = Command::new("/usr/bin/ditto")
        .arg("-x")
        .arg("-k")
        .arg(&zip_path)
        .arg(&extract)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    if !extracted {
        return Err("アップデートファイルを展開できませんでした。".to_string());
    }
    let staged_app = extract.join("Strata.app");
    if !staged_app.is_dir() {
        return Err("アップデートファイルの構成が正しくありません。".to_string());
    }

    let staged_bundle_id =
        plist_string_at(&staged_app.join("Contents").join("Info.plist"), "CFBundleIdentifier");
    if staged_bundle_id.as_deref() != Some(BUNDLE_ID) {
        return Err("アップデート先のアプリを確認できませんでした。".to_string());
    }
    let signed = Command::new("/usr/bin/codesign")
        .arg("--verify")
        .arg("--strict")
        .arg("--deep")
        .arg(&staged_app)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    if !signed {
        return Err("アップデートアプリの署名を確認できませんでした。".to_string());
    }
    let self_test = Command::new(staged_app.join("Contents").join("MacOS").join("Strata"))
        .arg("--self-test")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    if !self_test {
        return Err("アップデートアプリの起動確認に失敗しました。".to_string());
    }

    let script_path = stage.join("update.sh");
    std::fs::write(&script_path, UPDATE_SCRIPT)
        .map_err(|_| "アップデートの準備を開始できませんでした。".to_string())?;
    let mut command = Command::new("/bin/sh");
    command
        .arg(&script_path)
        .arg(&stage)
        .arg(&staged_app)
        .arg(&target_app)
        .arg(std::process::id().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    match command.spawn() {
        Ok(_) => {
            guard.disarm();
            Ok(())
        }
        Err(_) => Err("アップデートの準備を開始できませんでした。".to_string()),
    }
}

#[cfg(target_os = "macos")]
const UPDATE_SCRIPT: &str = r#"#!/bin/sh
set -u
STAGE="$1"
STAGED="$2"
TARGET="$3"
OLD_PID="$4"

i=0
while kill -0 "$OLD_PID" 2>/dev/null; do
  i=$((i + 1))
  if [ "$i" -ge 150 ]; then break; fi
  /bin/sleep 0.1
done

/usr/bin/pkill -TERM -x strata-agent 2>/dev/null || true
i=0
while /usr/bin/pgrep -x strata-agent >/dev/null 2>&1; do
  i=$((i + 1))
  if [ "$i" -ge 50 ]; then
    /usr/bin/pkill -KILL -x strata-agent 2>/dev/null || true
    break
  fi
  /bin/sleep 0.1
done

exchange() {
  /usr/bin/python3 - "$STAGED" "$TARGET" <<'PY'
import ctypes, os, sys
libc = ctypes.CDLL(None, use_errno=True)
renamex = libc.renamex_np
renamex.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint32]
renamex.restype = ctypes.c_int
if renamex(sys.argv[1].encode(), sys.argv[2].encode(), 0x2) != 0:
    err = ctypes.get_errno()
    print(f"Strata update: {os.strerror(err)}", file=sys.stderr)
    sys.exit(1)
PY
}

if ! exchange; then
  /bin/rm -rf -- "$STAGE"
  exit 1
fi
if ! /usr/bin/codesign --verify --strict --deep "$TARGET"; then
  exchange || true
  /bin/rm -rf -- "$STAGE"
  exit 3
fi
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$TARGET" >/dev/null 2>&1 || true
/usr/bin/open -n "$TARGET"
/bin/rm -rf -- "$STAGE"
"#;

impl App {
    pub(crate) fn start_update_check(&mut self) {
        if self.update_busy {
            return;
        }
        let Some(feed) = feed_url() else {
            self.update_manifest = None;
            self.set_update_state(UpdateState::unconfigured());
            return;
        };
        if !url_allowed(&feed, dev_config_allowed()) {
            self.update_manifest = None;
            self.set_update_state(UpdateState::error("更新元の URL を確認できません。"));
            return;
        }
        let Some(key) = public_key() else {
            self.update_manifest = None;
            self.set_update_state(UpdateState::error("更新公開鍵が設定されていません。"));
            return;
        };
        self.update_busy = true;
        self.update_manifest = None;
        self.set_update_state(UpdateState::checking());
        let current_version = self.app_version.clone();
        let current_build = self.app_build;
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let result = check_for_update(&feed, &key, &current_version, current_build);
            let _ = proxy.send_event(UserEvent::Update(UpdateEvent::Checked { result }));
        });
    }

    pub(crate) fn start_update_install(&mut self) {
        if self.update_busy {
            return;
        }
        if self.acting {
            self.emit("message", "別の処理が完了してからお試しください。");
            return;
        }
        if self.testing {
            self.set_update_state(UpdateState::error("この環境ではアップデートを実行できません。"));
            return;
        }
        let Some(manifest) = self.update_manifest.clone() else {
            self.set_update_state(UpdateState::error(
                "確認済みのアップデートがありません。アップデートを確認してください。",
            ));
            return;
        };
        let Some(key) = public_key() else {
            self.set_update_state(UpdateState::error("更新公開鍵が設定されていません。"));
            return;
        };
        self.update_busy = true;
        self.set_update_state(UpdateState::downloading(&manifest));
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let result = install_update(&manifest, &key);
            let _ = proxy.send_event(UserEvent::Update(UpdateEvent::InstallFinished(result)));
        });
    }

    pub(crate) fn handle_update_event(&mut self, event: UpdateEvent) {
        match event {
            UpdateEvent::Checked { result } => {
                self.update_busy = false;
                match result {
                    Ok(checked) => {
                        self.update_manifest = checked.manifest;
                        self.set_update_state(checked.state);
                    }
                    Err(message) => {
                        self.update_manifest = None;
                        self.set_update_state(UpdateState::error(message));
                    }
                }
            }
            UpdateEvent::InstallFinished(result) => {
                self.update_busy = false;
                match result {
                    Ok(()) => {
                        self.update_manifest = None;
                        self.store
                            .log("Update staged for restart", "info", serde_json::Map::new());
                        self.request_quit();
                    }
                    Err(message) => {
                        self.update_manifest = None;
                        self.set_update_state(UpdateState::error(message));
                    }
                }
            }
        }
    }

    fn set_update_state(&mut self, state: UpdateState) {
        self.update = state;
        self.emit("update", self.update.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::{
        compare_versions, is_newer, sha256_hex, signed_payload, url_allowed, verify_sha256,
        verify_signature, Manifest,
    };
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine;
    use ed25519_dalek::{Signer, SigningKey};
    use std::cmp::Ordering;

    fn manifest() -> Manifest {
        Manifest {
            version: "1.2.3".to_string(),
            build: 7,
            pub_date: "2026-12-18T00:00:00Z".to_string(),
            notes: "Release notes".to_string(),
            url: "https://example.com/Strata-1.2.3-macos.zip".to_string(),
            sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
                .to_string(),
            signature: String::new(),
        }
    }

    fn signing_key() -> SigningKey {
        SigningKey::from_bytes(&[7u8; 32])
    }

    fn public_key(signing_key: &SigningKey) -> String {
        STANDARD.encode(signing_key.verifying_key().to_bytes())
    }

    fn signed(mut manifest: Manifest, signing_key: &SigningKey) -> Manifest {
        let signature = signing_key.sign(signed_payload(&manifest).as_bytes());
        manifest.signature = STANDARD.encode(signature.to_bytes());
        manifest
    }

    #[test]
    fn compare_versions_handles_components_prefix_and_builds() {
        assert_eq!(compare_versions("1.2.3", "1.2.2"), Ordering::Greater);
        assert_eq!(compare_versions("1.3.0", "1.2.9"), Ordering::Greater);
        assert_eq!(compare_versions("2.0.0", "1.9.9"), Ordering::Greater);
        assert_eq!(compare_versions("1.2.2", "1.2.3"), Ordering::Less);
        assert_eq!(compare_versions("v1.2.3", "1.2.3"), Ordering::Equal);
        assert_eq!(compare_versions("V1.2.3", "1.2.3"), Ordering::Equal);
        assert_eq!(compare_versions("1.2", "1.2.0"), Ordering::Equal);

        let same_version = manifest();
        assert!(is_newer(&same_version, "1.2.2", 0));
        assert!(is_newer(&same_version, "1.2.3", 6));
        assert!(!is_newer(&same_version, "1.2.3", 7));
        assert!(!is_newer(&same_version, "1.2.4", 0));
    }

    #[test]
    fn ed25519_signature_verification_rejects_tampering() {
        let key = signing_key();
        let public = public_key(&key);
        let signed_manifest = signed(manifest(), &key);
        assert!(verify_signature(&signed_manifest, &public).is_ok());

        let mut tampered_version = signed_manifest.clone();
        tampered_version.version = "9.9.9".to_string();
        assert!(verify_signature(&tampered_version, &public).is_err());

        let mut tampered_sha = signed_manifest.clone();
        tampered_sha.sha256 = "ff".repeat(32);
        assert!(verify_signature(&tampered_sha, &public).is_err());

        let mut tampered_url = signed_manifest.clone();
        tampered_url.url = "https://evil.example/Strata.zip".to_string();
        assert!(verify_signature(&tampered_url, &public).is_err());

        let mut tampered_signature = signed_manifest.clone();
        let mut bytes = STANDARD.decode(&tampered_signature.signature).unwrap();
        bytes[0] ^= 0xff;
        tampered_signature.signature = STANDARD.encode(bytes);
        assert!(verify_signature(&tampered_signature, &public).is_err());

        let other = SigningKey::from_bytes(&[9u8; 32]);
        assert!(verify_signature(&signed_manifest, &public_key(&other)).is_err());
    }

    #[test]
    fn manifest_parsing_payload_and_sha256_verification() {
        let json = r#"{
            "version": "1.2.3",
            "build": 7,
            "pub_date": "2026-12-18T00:00:00Z",
            "notes": "Release notes",
            "url": "https://example.com/Strata-1.2.3-macos.zip",
            "sha256": "2CF24DBA5FB0A30E26E83B2AC5B9E29E1B161E5C1FA7425E73043362938B9824",
            "signature": "AAAA"
        }"#;
        let parsed: Manifest = serde_json::from_str(json).expect("manifest parses");
        assert_eq!(parsed.version, "1.2.3");
        assert_eq!(parsed.build, 7);
        assert_eq!(parsed.notes, "Release notes");
        assert_eq!(
            signed_payload(&parsed),
            "strata-update-v1\n1.2.3\n2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824\nhttps://example.com/Strata-1.2.3-macos.zip"
        );

        let digest = sha256_hex(b"hello");
        assert_eq!(
            digest,
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
        assert!(verify_sha256(b"hello", &digest).is_ok());
        assert!(verify_sha256(b"hello", &digest.to_uppercase()).is_ok());
        assert!(verify_sha256(b"hello!", &digest).is_err());
    }

    #[test]
    fn update_urls_require_https_except_in_development() {
        assert!(url_allowed("https://example.com/latest.json", false));
        assert!(!url_allowed("http://example.com/latest.json", false));
        assert!(!url_allowed("file:///tmp/latest.json", false));
        assert!(url_allowed("http://127.0.0.1:8080/latest.json", true));
        assert!(url_allowed("http://localhost:8080/latest.json", true));
        assert!(url_allowed("file:///tmp/latest.json", true));
    }
}
