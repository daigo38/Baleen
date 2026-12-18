use std::borrow::Cow;
use std::env;
use std::path::{Path, PathBuf};
use strata_core::i18n;
use wry::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use wry::http::{Request, Response};

include!(concat!(env!("OUT_DIR"), "/assets.rs"));

const FILES: [(&str, &[u8], &str); 3] = [
    ("index.html", EMBEDDED_INDEX, "text/html; charset=utf-8"),
    ("main.js", EMBEDDED_MAIN, "text/javascript; charset=utf-8"),
    ("app.css", EMBEDDED_CSS, "text/css; charset=utf-8"),
];

#[derive(Clone)]
pub struct Assets {
    dir: Option<PathBuf>,
}

impl Assets {
    pub fn resolve() -> Result<Self, String> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(explicit) = env::var("STRATA_UI_DIR") {
            if !explicit.is_empty() {
                candidates.push(PathBuf::from(explicit));
            }
        }
        if let Ok(exe) = env::current_exe() {
            if let Some(dir) = exe.parent() {
                #[cfg(target_os = "macos")]
                {
                    candidates.push(dir.join("../Resources/UI"));
                    if let Some(contents) = dir.parent() {
                        candidates.push(contents.join("Resources/UI"));
                    }
                }
                candidates.push(dir.join("UI"));
                candidates.push(dir.join("Resources/UI"));
                candidates.push(dir.join("../dist"));
                candidates.push(dir.join("dist"));
            }
        }
        if let Ok(cwd) = env::current_dir() {
            candidates.push(cwd.join("dist"));
            candidates.push(cwd.join("UI"));
        }
        for dir in candidates {
            if has_all_assets(&dir) {
                return Ok(Self { dir: Some(dir) });
            }
        }
        if FILES.iter().all(|(_, bytes, _)| !bytes.is_empty()) {
            return Ok(Self { dir: None });
        }
        Err(i18n::pick(
            "Interface files are missing. Rebuild the app.",
            "缺少界面文件。请重新构建应用。",
            "画面のファイルがありません。アプリをビルドし直してください。",
        )
        .to_string())
    }

    pub fn fingerprint(&self) -> Option<u64> {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        use std::time::UNIX_EPOCH;
        let dir = self.dir.as_ref()?;
        let mut hasher = DefaultHasher::new();
        for (name, _, _) in FILES {
            let metadata = std::fs::metadata(dir.join(name)).ok()?;
            name.hash(&mut hasher);
            metadata.len().hash(&mut hasher);
            let modified = metadata.modified().ok()?;
            modified
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_nanos()
                .hash(&mut hasher);
        }
        Some(hasher.finish())
    }

    pub fn response(&self, request: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
        let path = request.uri().path();
        let name = match path.trim_start_matches('/') {
            "" => "index.html",
            other => other,
        };
        let Some((name, embedded, mime)) =
            FILES.iter().find(|(candidate, _, _)| *candidate == name)
        else {
            return text_response(
                404,
                "Not found".as_bytes().to_vec(),
                "text/plain; charset=utf-8",
            );
        };
        let content = match &self.dir {
            Some(dir) => match std::fs::read(dir.join(name)) {
                Ok(bytes) => bytes,
                Err(_) => {
                    return text_response(404, b"Not found".to_vec(), "text/plain; charset=utf-8");
                }
            },
            None => (*embedded).to_vec(),
        };
        text_response(200, content, mime)
    }
}

fn has_all_assets(dir: &Path) -> bool {
    FILES.iter().all(|(name, _, _)| dir.join(name).is_file())
}

fn text_response(status: u16, body: Vec<u8>, mime: &'static str) -> Response<Cow<'static, [u8]>> {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, mime)
        .header(CACHE_CONTROL, "no-store")
        .header("X-Content-Type-Options", "nosniff")
        .body(Cow::Owned(body))
        .unwrap_or_else(|_| {
            Response::builder()
                .status(500)
                .body(Cow::Borrowed(b"Internal error".as_slice()))
                .expect("static response")
        })
}
