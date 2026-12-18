mod common;

use common::TempCase;
use std::fs;
use baleen_core::*;

const T: i64 = 1_800_000_000;

fn iso(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0)
        .unwrap()
        .to_rfc3339()
}

#[test]
fn guard_history_imports_recent_memory_samples_in_time_order() {
    let case = TempCase::new();
    let dir = case.root_path("memory-guard/logs");
    fs::create_dir_all(&dir).unwrap();
    let rows = [
        format!(
            r#"{{"ts":"{}","level":"info","message":"Memory sample","pressure":"normal","swapMiB":100,"freeGiB":12.5,"groupsMiB":{{"Code":100,"node":50}}}}"#,
            iso(T - 3600)
        ),
        format!(
            r#"{{"ts":"{}","level":"info","message":"Memory sample","pressure":"warning","swapMiB":200,"freeGiB":10.0,"groupsMiB":{{"Google Chrome":300}}}}"#,
            iso(T - 60)
        ),
        format!(
            r#"{{"ts":"{}","level":"info","message":"Memory sample","pressure":"critical","swapMiB":300,"freeGiB":5.0,"groupsMiB":{{"Old":1}}}}"#,
            iso(T - 3 * 86400)
        ),
        format!(
            r#"{{"ts":"{}","level":"info","message":"Memory sample","pressure":"critical","swapMiB":300,"freeGiB":5.0,"groupsMiB":{{"Future":1}}}}"#,
            iso(T + 60)
        ),
        format!(
            r#"{{"ts":"{}","level":"info","message":"Other","pressure":"normal","swapMiB":100,"freeGiB":12.5,"groupsMiB":{{"Ignored":1}}}}"#,
            iso(T - 30)
        ),
    ];
    fs::write(
        dir.join("app-2027-01-15.jsonl"),
        rows.join("\n") + "\n",
    )
    .unwrap();
    fs::write(
        dir.join("not-app.jsonl"),
        format!(
            r#"{{"ts":"{}","message":"Memory sample","pressure":"normal","swapMiB":1,"freeGiB":1.0,"groupsMiB":{{"Ignored":1}}}}"#,
            iso(T - 30)
        ),
    )
    .unwrap();
    let directory = dir.to_string_lossy().into_owned();
    let points = SamplePoint::guard_history(Some(&directory), T);
    assert_eq!(points.len(), 2);
    assert_eq!(points[0].at, T - 3600);
    assert_eq!(points[0].pressure, Pressure::Normal);
    assert_eq!(points[0].swap, 100 * MIB);
    assert_eq!(points[0].free, Some((12.5 * GIB as f64) as u64));
    assert_eq!(points[0].memory_top.get("Visual Studio Code"), Some(&(100 * MIB)));
    assert_eq!(points[0].memory_top.get("Node.js"), Some(&(50 * MIB)));
    assert_eq!(points[1].at, T - 60);
    assert_eq!(points[1].pressure, Pressure::Warning);
    assert_eq!(points[1].swap, 200 * MIB);
    assert_eq!(points[1].free, Some(10 * GIB));
    assert_eq!(points[1].memory_top.get("Google Chrome"), Some(&(300 * MIB)));
    assert!(points[1].identities.is_none());
    assert!(points[1].workspaces.is_none());
}

#[test]
fn live_structures_serialize_swift_compatible_keys() {
    let row = RuntimeRow {
        pid: 42,
        parent: 1,
        start: 123,
        name: "node".to_string(),
        owner: "App".to_string(),
        role: "Node.js".to_string(),
        memory: 1024,
        cpu: Some(1.5),
        app_path: Some("/Applications/App.app".to_string()),
        project_name: Some("App".to_string()),
        adjustable: true,
        terminable: false,
        limited: false,
        classification: None,
    };
    let live = LiveSample {
        at: T,
        physical: 8 * GIB,
        used: 4 * GIB,
        wired: GIB,
        compressed: GIB,
        swap: 0,
        swap_out: 0,
        pressure: Pressure::Normal,
        free: 100 * GIB,
        total: 200 * GIB,
        cpu: Some(12.5),
        cores: vec![12.5],
        rows: vec![row],
        skipped: 2,
    };
    let row_value = serde_json::to_value(&live.rows[0]).unwrap();
    assert_eq!(row_value["appPath"], "/Applications/App.app");
    assert_eq!(row_value["projectName"], "App");
    assert_eq!(row_value["terminable"], false);
    assert_eq!(row_value["limited"], false);
    let live_value = serde_json::to_value(&live).unwrap();
    assert_eq!(live_value["swapOut"], 0);
    assert_eq!(live_value["pressure"], "normal");
    assert!(live_value.get("token").is_none());
    let point = SamplePoint::from_live(&live);
    let point_value = serde_json::to_value(&point).unwrap();
    assert_eq!(point_value["pressure"], "normal");
    assert!(point_value["memoryTop"].is_object());
    assert!(point_value["cpuTop"].is_object());
    assert!(point_value.get("memory_top").is_none());
    let decoded: SamplePoint = serde_json::from_value(point_value).unwrap();
    assert_eq!(decoded.at, T);
    assert_eq!(decoded.memory_top.get("App"), Some(&1024));
}
