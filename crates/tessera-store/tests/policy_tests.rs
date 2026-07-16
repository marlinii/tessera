//! Agent policy storage: grant rules and the audit trail.

use tessera_core::PolicyStore;
use tessera_store::SqliteStore;

#[test]
fn grants_override_and_clear() {
    let store = SqliteStore::open_in_memory().unwrap();

    // No rule → None (caller applies the tool default).
    assert_eq!(store.grant_for("claude", "search_photos").unwrap(), None);

    store.set_grant("claude", "search_photos", false).unwrap();
    assert_eq!(
        store.grant_for("claude", "search_photos").unwrap(),
        Some(false)
    );
    // Rules are per-agent.
    assert_eq!(store.grant_for("other", "search_photos").unwrap(), None);

    // Replace, list, clear.
    store.set_grant("claude", "search_photos", true).unwrap();
    store.set_grant("claude", "find_similar", false).unwrap();
    let grants = store.list_grants("claude").unwrap();
    assert_eq!(grants.len(), 2);
    assert_eq!(grants[0].tool, "find_similar");
    assert!(!grants[0].allowed);
    assert_eq!(grants[1].tool, "search_photos");
    assert!(grants[1].allowed);

    store.clear_grant("claude", "search_photos").unwrap();
    assert_eq!(store.grant_for("claude", "search_photos").unwrap(), None);
}

#[test]
fn audit_records_newest_first() {
    let store = SqliteStore::open_in_memory().unwrap();
    store
        .record_audit("claude", "get_overview", "{}", true, true)
        .unwrap();
    store
        .record_audit("claude", "find_similar", r#"{"id":9}"#, false, false)
        .unwrap();

    let entries = store.recent_audit(10).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].tool, "find_similar");
    assert!(!entries[0].allowed);
    assert!(!entries[0].ok);
    assert_eq!(entries[0].args_json, r#"{"id":9}"#);
    assert_eq!(entries[1].tool, "get_overview");
    assert!(entries[1].allowed);
    assert!(entries[1].ok);

    assert_eq!(store.recent_audit(1).unwrap().len(), 1);
}
