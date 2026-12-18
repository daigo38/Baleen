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
    cloud_provider_for_path, detect_external_storages, supports_cloud_evict, Bucket, Change,
    Cleanup, Comparison, DetectedStorage, ExternalStorage, ExternalStorageKind, InactiveBytes,
    Kind, ScanProgress, ScanResult, Settings, StorageItem, Volume,
};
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
