// Dumps a real scan of the home folder, with every analysis the interface
// shows, as JSON for the local screenshot harness (src/__preview.ts).
use diskpilot_lib::{
    classifier::Classifier,
    commands, devtools, disk, explorer,
    scanner::{scan, ScanOptions},
};
use std::sync::{atomic::AtomicBool, Arc};

fn main() {
    let home = dirs::home_dir().unwrap();
    let out = std::env::args().nth(1).expect("output path");
    let opts = ScanOptions::new("store-shots", home.clone(), home.clone());
    let o = scan(&opts, &AtomicBool::new(false), &|_| {}).unwrap();
    let c = Classifier::new(&home);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;

    let mut listings = serde_json::Map::new();
    let mut dirs = vec![home.clone()];
    for rel in ["AppData", "AppData/Local", "AppData/Roaming", ".cargo", "code"] {
        dirs.push(home.join(rel));
    }
    for d in &dirs {
        if let Ok(l) = explorer::list_directory(d, &home, &o.index, &c) {
            listings.insert(d.display().to_string(), serde_json::to_value(l).unwrap());
        }
    }
    let first = o.summary.largest_files.first().map(|f| f.path.clone());
    let details = first
        .and_then(|p| explorer::item_details(std::path::Path::new(&p), &o.index, &c).ok());
    let app_storage = diskpilot_lib::apps::app_storage(&home, Some(&o.index));

    let ctx = devtools::Ctx {
        home: &home,
        index: Some(&o.index),
        summary: Some(&o.summary),
        classifier: Classifier::new(&home),
        now_ms: now,
    };
    let (report, dev_recs) = devtools::analyze(&ctx);
    let disk = disk::disk_info(&home).ok();
    let summary = o.summary.clone();
    let mut slot = commands::restored_slot(&home, o);
    slot.devtools_recommendations = Arc::new(dev_recs);
    let recs = slot.all_recommendations();
    let paths: Vec<String> = recs.iter().map(|r| r.path.clone()).collect();
    let badges = diskpilot_lib::apps::badges(&home, &paths);

    let json = serde_json::json!({
        "home": home, "summary": summary, "disk": disk, "listings": listings,
        "details": details, "recommendations": recs, "appStorage": app_storage,
        "badges": badges, "devtools": report, "docker": null, "diagnostics": [],
    });
    std::fs::write(&out, serde_json::to_vec(&json).unwrap()).unwrap();
    println!("wrote {out}: {} recommendations", recs.len());
}
