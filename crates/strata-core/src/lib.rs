pub mod actions;
pub mod analysis;
pub mod app_request;
pub mod catalog;
pub mod classification;
pub mod detection;
pub mod dimensions;
pub mod directory;
pub mod discovery;
pub mod file_kinds;
pub mod live;
pub mod local;
pub mod playbooks;
pub mod report;
pub mod runtime_index;
pub mod scanner;
pub mod storage;

pub use actions::{
    delete_simulator, erase_simulator, evict_cloud_path, list_simulators, new_uuid,
    parse_simctl_devices, run_automation_script, valid_simulator_udid, Activity, CleanupService,
    DeleteAction, DeleteOutcome, FinderTrash, Limit, OffloadOutcome, OffloadService,
    ProcessPolicy, Recycler, Review, ReviewLine, SimulatorDevice, TrashAction, TrashOutcome,
    TrashRecord,
};
pub use analysis::{
    evidence_for, initial_last_for_schedule, Advice, AdviceAction, EvidenceRange, PlanMetric,
    PressureEvidence, PressureGroup, Rule, RuleAction, RuleEvaluator, RuleTrigger, ScheduleKind,
    SuggestedRule,
};
pub use app_request::{is_terminable_app, is_user_app_path, AppRequest};
pub use catalog::{Catalog, Partition, Tool};
pub use classification::{Classification, Confidence, Entity, LabelSource, Labels, NodeDependencies, ProjectContext};
pub use detection::{
    auto_scan_trigger, AutoScanTrigger, CapacityCell, CapacityDay, CapacityGrowth, CapacityHistory,
};
pub use dimensions::{
    GroupedProcesses, GroupedStorage, ProcessDimension, ProcessIntersection, ReportAxis,
    StorageDimension, StorageIntersection,
};
pub use directory::{DirectoryContents, DirectoryEntry, Inspector};
pub use discovery::{App, ApplicationIndex, Discovery, LinkedProjects};
pub use file_kinds::FileKinds;
pub use live::{
    LiveSample, Pressure, RuntimeRow, SamplePoint, SystemProbe, Usage, UsagePoint,
};
pub use local::{
    compact, epoch, home, leaf, number, parent, physical_directory, safe_path, sha256_key,
    subpath, LocalStore, ScanLease, GIB, MIB,
};
pub use report::{
    ProcessGroup, ProcessSelection, ProcessSelectionEntry, Report, ReportActivitySummary,
    ReportCell, ReportEntry, ReportOptions, ReportTotal, Resource,
};
pub use runtime_index::{RuntimeIndex, RuntimeMatch};
pub use scanner::StorageScanner;
pub use storage::{
    cloud_provider_for_path, detect_external_storages, kind_display, supports_cloud_evict, Bucket,
    Change, Cleanup, Comparison, DetectedStorage, ExternalStorage, ExternalStorageKind,
    InactiveBytes, Kind, ScanProgress, ScanResult, Settings, StorageItem, Volume,
};
pub use strata_platform::i18n;
pub use strata_platform::FileIdentity;
pub use strata_platform as platform;

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub message: String,
}

impl Failure {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Failure {}

#[cfg(test)]
mod localization_tests {
    use crate::i18n::{set_locale, Locale};
    use crate::*;
    use std::sync::Mutex;

    static LOCK: Mutex<()> = Mutex::new(());

    struct RestoreJapanese;
    impl Drop for RestoreJapanese {
        fn drop(&mut self) {
            set_locale(Locale::Ja);
        }
    }

    fn sample_live() -> LiveSample {
        LiveSample {
            at: 1_800_000_000,
            physical: 16 * GIB,
            used: 8 * GIB,
            wired: 2 * GIB,
            compressed: 1 * GIB,
            swap: 0,
            swap_out: 0,
            pressure: Pressure::Normal,
            free: 100 * GIB,
            total: 500 * GIB,
            cpu: Some(10.0),
            cores: vec![10.0, 10.0],
            rows: Vec::new(),
            skipped: 0,
        }
    }

    #[test]
    fn kind_display_localizes_canonical_values_and_format_suffix() {
        assert_eq!(
            kind_display("アプリ本体", Locale::En),
            "Application"
        );
        assert_eq!(kind_display("アプリ本体", Locale::Zh), "应用程序");
        assert_eq!(kind_display("アプリ本体", Locale::Ja), "アプリ本体");
        assert_eq!(kind_display("キャッシュ", Locale::En), "Caches");
        assert_eq!(kind_display("XYZ 形式", Locale::En), "XYZ format");
        assert_eq!(kind_display("XYZ 形式", Locale::Zh), "XYZ 格式");
        assert_eq!(kind_display("XYZ 形式", Locale::Ja), "XYZ 形式");
        assert_eq!(kind_display("pnpm", Locale::En), "pnpm");
        assert_eq!(kind_display("unknown", Locale::Zh), "unknown");
    }

    #[test]
    fn settings_default_language_is_auto_and_kind_wire_is_unchanged() {
        assert_eq!(Settings::default().language, "auto");
        let parsed: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed.language, "auto");
        assert_eq!(Kind::from_raw("アプリ本体").unwrap(), Kind::APPLICATION);
        assert_eq!(Kind::from_raw("XYZ 形式").unwrap().as_str(), "XYZ 形式");
    }

    #[test]
    fn playbooks_localize_when_locale_switches() {
        let _lock = LOCK.lock().unwrap();
        let _restore = RestoreJapanese;
        set_locale(Locale::Ja);
        let ja_simslim = playbooks::playbooks()
            .iter()
            .find(|entry| entry.id == "playbook-simslim")
            .unwrap()
            .clone();
        assert_eq!(ja_simslim.title, "iOS シミュレータを simslim で軽量化する");
        set_locale(Locale::En);
        let en_simslim = playbooks::playbooks()
            .iter()
            .find(|entry| entry.id == "playbook-simslim")
            .unwrap();
        assert_eq!(en_simslim.title, "Lighten iOS Simulators with simslim");
        assert!(en_simslim.reason.contains("storage and memory"));
        set_locale(Locale::Zh);
        let zh_simslim = playbooks::playbooks()
            .iter()
            .find(|entry| entry.id == "playbook-simslim")
            .unwrap();
        assert_eq!(zh_simslim.title, "用 simslim 精简 iOS 模拟器");
        assert_eq!(zh_simslim.source_label.as_deref(), Some("MobAI-App/simslim"));
        let chrome = playbooks::playbooks()
            .iter()
            .find(|entry| entry.id == "playbook-chrome-memory")
            .unwrap();
        assert_eq!(chrome.source_label.as_deref(), Some("Google Chrome 帮助"));
        set_locale(Locale::Ja);
        assert_eq!(
            playbooks::playbooks()
                .iter()
                .find(|entry| entry.id == "playbook-simslim")
                .unwrap()
                .title,
            "iOS シミュレータを simslim で軽量化する"
        );
    }

    #[test]
    fn report_and_analysis_localize_when_locale_switches() {
        let _lock = LOCK.lock().unwrap();
        let _restore = RestoreJapanese;
        let live = sample_live();
        let settings = Settings::default();
        let usage = Usage::default();
        let evidence = evidence_for(&[], &[], live.at);
        let rule = Rule::new(
            "00000000-0000-4000-8000-000000000000",
            RuleTrigger::Storage,
            "キャッシュ",
            12.0,
            60,
            true,
            RuleAction::Trash,
        );

        set_locale(Locale::En);
        assert_eq!(PlanMetric::Storage.label(), "Storage");
        assert_eq!(rule.action_summary(), "Move target items to the Trash");
        assert!(rule.trigger_summary().contains("Caches"));
        let en_report = Report::new(None, &[], &live, &settings, &usage, &evidence);
        let en_text = en_report.text();
        assert!(en_text.contains("Internal disk free"));
        assert!(en_text.contains("By Data Kind"));
        assert!(en_text.contains("\nSuggestions"));

        set_locale(Locale::Zh);
        assert_eq!(PlanMetric::Storage.label(), "存储");
        assert_eq!(rule.action_summary(), "将目标项目移到废纸篓");
        assert!(rule.trigger_summary().contains("缓存"));
        let zh_report = Report::new(None, &[], &live, &settings, &usage, &evidence);
        let zh_text = zh_report.text();
        assert!(zh_text.contains("内置磁盘可用"));
        assert!(zh_text.contains("\n建议"));

        set_locale(Locale::Ja);
        assert_eq!(PlanMetric::Storage.label(), "ストレージ");
        assert_eq!(rule.action_summary(), "対象の項目をゴミ箱へ移動");
        let ja_report = Report::new(None, &[], &live, &settings, &usage, &evidence);
        let ja_text = ja_report.text();
        assert!(ja_text.contains("内蔵ディスクの空き"));
        assert!(ja_text.contains("\n提案"));
    }

    #[test]
    fn actions_localize_errors_when_locale_switches() {
        let _lock = LOCK.lock().unwrap();
        let _restore = RestoreJapanese;
        set_locale(Locale::En);
        assert_eq!(
            actions::parse_simctl_devices("not-json").unwrap_err().message,
            "Could not read the simulator list."
        );
        set_locale(Locale::Zh);
        assert_eq!(
            actions::parse_simctl_devices("not-json").unwrap_err().message,
            "无法读取模拟器列表。"
        );
        set_locale(Locale::Ja);
        assert_eq!(
            actions::parse_simctl_devices("not-json").unwrap_err().message,
            "シミュレータ一覧を読み取れませんでした。"
        );
    }

    #[test]
    fn cleanup_effect_localizes_when_locale_switches() {
        let _lock = LOCK.lock().unwrap();
        let _restore = RestoreJapanese;
        set_locale(Locale::En);
        assert!(Cleanup::Cache.effect().starts_with("Re-fetched"));
        set_locale(Locale::Zh);
        assert!(Cleanup::Cache.effect().starts_with("下次使用时"));
        set_locale(Locale::Ja);
        assert!(Cleanup::Cache.effect().starts_with("次回の利用時"));
    }
}
