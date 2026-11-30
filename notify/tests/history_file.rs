//! The history file on disk (plan N4, R8): written whole with mode 0600 in a 0700 folder, read back unchanged. The
//! files go in Cargo's per-test temp folder inside target/, never in /tmp or the owner's state folder.

use std::os::unix::fs::PermissionsExt;

use normandy_notify::history::{HistoryFile, Record, HEADER};
use normandy_notify::model::Expiry;
use normandy_notify::spec::Urgency;

fn record(created: u64, summary: &str) -> Record {
    Record {
        created_ms: created,
        updated_ms: None,
        urgency: Urgency::Normal,
        expired: Some(Expiry::Hard),
        read: false,
        dismissed: false,
        added_during_dnd: false,
        resident: false,
        transient: false,
        configurable: true,
        app_name: "Konsole".into(),
        desktop_entry: "org.kde.konsole".into(),
        resolved_entry: "org.kde.konsole".into(),
        origin_name: String::new(),
        notifyrc_name: String::new(),
        event_id: String::new(),
        app_icon: String::new(),
        category: String::new(),
        summary: summary.into(),
        body: "two\tfields?\nno, one".into(),
        urls: vec!["file:///x".into()],
    }
}

#[test]
fn saved_with_mode_0600_and_read_back() {
    let dir = format!("{}/history-file-{}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    let path = std::path::PathBuf::from(format!("{dir}/normandy-shell/notifications.hist"));
    let file = HistoryFile { last_read_ms: 42, records: vec![record(1, "a"), record(2, "b")] };
    file.save(&path).unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "plan R8: the history holds message text");
    let dir_mode = std::fs::metadata(path.parent().unwrap()).unwrap().permissions().mode() & 0o777;
    assert_eq!(dir_mode, 0o700);
    assert_eq!(HistoryFile::load(&path).unwrap(), file);
    assert!(std::fs::read_to_string(&path).unwrap().starts_with(HEADER));
    // A stale temporary file with a wider mode does not leak its mode into the next save.
    let tmp = format!("{}.tmp", path.display());
    std::fs::write(&tmp, "x").unwrap();
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644)).unwrap();
    file.save(&path).unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(!std::path::Path::new(&tmp).exists(), "the temporary file was renamed over the real one");
    // A missing file is an empty history; a foreign one is refused (and so not overwritten by mistake).
    assert_eq!(HistoryFile::load(&std::path::PathBuf::from(format!("{dir}/none.hist"))).unwrap(), HistoryFile::default());
    std::fs::write(format!("{dir}/foreign.hist"), "not ours\n").unwrap();
    assert!(HistoryFile::load(&std::path::PathBuf::from(format!("{dir}/foreign.hist"))).is_err());
}
