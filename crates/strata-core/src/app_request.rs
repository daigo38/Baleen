use crate::actions::Limit;
use crate::analysis::PlanMetric;
use crate::live::LiveSample;
#[cfg(not(target_os = "windows"))]
use crate::local::{home, leaf};
use ahash::AHashMap;
use strata_platform::{running_apps, RunningAppInfo};

pub fn is_user_app_path(path: &str) -> bool {
    #[cfg(target_os = "windows")]
    {
        !path.is_empty()
    }
    #[cfg(not(target_os = "windows"))]
    {
        (path.starts_with("/Applications/")
            || path.starts_with(&format!("{}/Applications/", home()))
            || path.starts_with("/System/Applications/"))
            && leaf(path) != "Strata.app"
    }
}

pub fn is_terminable_app(app: &RunningAppInfo) -> bool {
    !app.terminated
        && matches!(app.activation_policy, 0 | 1)
        && app.pid != std::process::id() as i32
        && !matches!(
            app.bundle_id.as_deref(),
            Some("jp.co.ai-zen.Strata" | "local.strata.Strata")
        )
        && app.path.as_deref().map(is_user_app_path).unwrap_or(false)
}

// URL requests may only navigate to already-known objects. There are no URL actions for mutations.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AppRequest {
    Review(Vec<String>),
    Item(String),
    Plan(PlanMetric),
    Process(i32, u64),
}

impl AppRequest {
    pub fn valid_id(value: &str) -> bool {
        value.len() == 20
            && value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    }

    pub fn url(&self) -> Option<String> {
        let route = match self {
            AppRequest::Plan(metric) => format!("plan/{}", metric.as_str()),
            AppRequest::Item(id) => format!("item/{id}"),
            AppRequest::Review(ids) => format!("review/{}", ids.join(",")),
            AppRequest::Process(pid, start) => format!("process/{pid}/{start}"),
        };
        let url = format!("strata-local://{route}");
        if Self::parse(&url).as_ref() == Some(self) {
            Some(url)
        } else {
            None
        }
    }

    pub fn from_url(url: &str) -> Option<AppRequest> {
        Self::parse(url)
    }

    pub fn new(url: &str) -> Option<AppRequest> {
        Self::parse(url)
    }

    pub fn parse(url: &str) -> Option<AppRequest> {
        let prefix = "strata-local://";
        let remainder = url.strip_prefix(prefix)?;
        if remainder.contains('?') || remainder.contains('#') {
            return None;
        }
        let slash = remainder.find('/')?;
        let host = &remainder[..slash];
        let path = &remainder[slash..];
        if host.is_empty() || host.contains('@') || host.contains(':') {
            return None;
        }
        if !path.starts_with('/') {
            return None;
        }
        let rest = &path[1..];
        match host {
            "plan" => {
                let metric = PlanMetric::from_raw(rest)?;
                Some(AppRequest::Plan(metric))
            }
            "review" => {
                let ids: Vec<String> = rest.split(',').map(|value| value.to_string()).collect();
                if ids.is_empty() || !ids.iter().all(|id| Self::valid_id(id)) {
                    return None;
                }
                let unique: ahash::AHashSet<&String> = ids.iter().collect();
                if unique.len() != ids.len() {
                    return None;
                }
                Some(AppRequest::Review(ids))
            }
            "item" => {
                if !Self::valid_id(rest) {
                    return None;
                }
                Some(AppRequest::Item(rest.to_string()))
            }
            "process" => {
                let mut parts = rest.split('/');
                let pid_raw = parts.next()?;
                let start_raw = parts.next()?;
                if parts.next().is_some() {
                    return None;
                }
                if !pid_raw.bytes().all(|byte| byte.is_ascii_digit()) || pid_raw.is_empty() {
                    return None;
                }
                if !start_raw.bytes().all(|byte| byte.is_ascii_digit())
                    || start_raw.is_empty()
                {
                    return None;
                }
                let pid = pid_raw.parse::<i32>().ok()?;
                let start = start_raw.parse::<u64>().ok()?;
                if pid <= 1 || start == 0 {
                    return None;
                }
                Some(AppRequest::Process(pid, start))
            }
            _ => None,
        }
    }
}

impl std::str::FromStr for AppRequest {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        AppRequest::parse(value).ok_or(())
    }
}

impl LiveSample {
    pub fn identify_apps(&mut self, limits: &[Limit]) {
        let applications = running_apps();
        let mut paths: AHashMap<i32, String> = AHashMap::new();
        for app in applications {
            if !is_terminable_app(&app) {
                continue;
            }
            let Some(path) = app.path else {
                continue;
            };
            paths.entry(app.pid).or_insert(path);
        }
        for row in self.rows.iter_mut() {
            let pid = row.pid;
            if let Some(bundle) = paths.get(&pid) {
                row.app_path = Some(bundle.clone());
                row.terminable = true;
            }
            row.limited = limits
                .iter()
                .any(|limit| limit.pid == pid && limit.start == row.start);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_os = "windows"))]
    fn app(policy: i32, path: &str) -> RunningAppInfo {
        RunningAppInfo {
            pid: 4242,
            name: "Test".to_string(),
            bundle_id: Some("com.example.Test".to_string()),
            path: Some(path.to_string()),
            activation_policy: policy,
            terminated: false,
            foreground: false,
        }
    }

    #[test]
    #[cfg(not(target_os = "windows"))]
    fn user_app_path_accepts_user_and_system_applications() {
        assert!(is_user_app_path("/Applications/Foo.app"));
        assert!(is_user_app_path(&format!(
            "{}/Applications/Foo.app",
            home()
        )));
        assert!(is_user_app_path("/System/Applications/Safari.app"));
        assert!(!is_user_app_path(
            "/System/Library/CoreServices/Finder.app"
        ));
        assert!(!is_user_app_path("/Applications/Strata.app"));
    }

    #[test]
    #[cfg(not(target_os = "windows"))]
    fn terminable_app_accepts_regular_and_accessory_user_apps() {
        assert!(is_terminable_app(&app(0, "/Applications/Foo.app")));
        assert!(is_terminable_app(&app(1, "/Applications/Raycast.app")));
        assert!(is_terminable_app(&app(
            1,
            "/System/Applications/Safari.app"
        )));
    }

    #[test]
    #[cfg(not(target_os = "windows"))]
    fn terminable_app_rejects_ineligible_apps() {
        assert!(!is_terminable_app(&RunningAppInfo {
            activation_policy: 2,
            ..app(1, "/Applications/Foo.app")
        }));
        assert!(!is_terminable_app(&RunningAppInfo {
            terminated: true,
            ..app(0, "/Applications/Foo.app")
        }));
        for bundle_id in ["jp.co.ai-zen.Strata", "local.strata.Strata"] {
            assert!(!is_terminable_app(&RunningAppInfo {
                bundle_id: Some(bundle_id.to_string()),
                ..app(0, "/Applications/Strata.app")
            }));
        }
        assert!(!is_terminable_app(&RunningAppInfo {
            bundle_id: Some("jp.co.ai-zen.Strata".to_string()),
            ..app(0, "/Applications/Foo.app")
        }));
        assert!(!is_terminable_app(&app(
            0,
            "/System/Library/CoreServices/Finder.app"
        )));
        assert!(!is_terminable_app(&RunningAppInfo {
            path: None,
            ..app(0, "/Applications/Foo.app")
        }));
    }
}
