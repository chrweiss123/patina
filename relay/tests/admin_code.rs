//! The relay admin code at the team log: only an entry that was written uses it up.

use patina_link::team::wire::{Reply, ReplyError, Request};
use patina_link::team::{genesis_prev, relay_fingerprint, Action, AdminCode, Proposal, Settings};
use patina_relay::codes;
use patina_relay::config::Storage;
use patina_relay::identity::Identity;
use patina_relay::store::Store;
use patina_relay::team::{Ctx, Team};

#[test]
fn a_failed_append_gives_the_admin_code_back() {
    let dir = std::env::temp_dir().join(format!(
        "patina-relay-admin-code-{}-{}",
        std::process::id(),
        codes::hex(codes::random::<6>().as_ref())
    ));
    let store = Store::open(&dir).unwrap();
    let identity = Identity::generate().unwrap();
    let relay = identity.key().verifying_key();
    let team = Team::open(&dir, &relay, &|_| {}).unwrap();
    let code = store.new_admin_code().unwrap();
    let key = patina_link::AccessKey::generate().unwrap();
    let now = patina_relay::store::now();
    let proposal = Proposal::sign_as_actor(
        &key,
        &relay_fingerprint(&relay),
        0,
        genesis_prev(&relay),
        now,
        Action::Genesis {
            settings: Settings::default(),
        },
    )
    .unwrap();
    let body = Request::Append {
        proposal,
        admin_code: Some(AdminCode::parse(&code).unwrap()),
    }
    .encode();
    let limits = Storage::default();
    let known = |_: &[u8; 32]| true;
    let log = |_: &str| {};
    let ctx = Ctx {
        identity: identity.key(),
        store: &store,
        limits: &limits,
        known: &known,
        now,
        log: &log,
    };
    // The log cannot be written: a folder where its file belongs.
    let log_file = dir.join("team").join("log.bin");
    std::fs::create_dir(&log_file).unwrap();
    let reply = Reply::decode(&team.handle(&ctx, &key.verifier(), &body).body).unwrap();
    assert!(
        matches!(reply, Reply::Error(ReplyError::Internal)),
        "{reply:?}"
    );
    assert!(store.admin_code_open().unwrap(), "the code came back");
    // Written now: the code is used up.
    std::fs::remove_dir(&log_file).unwrap();
    let reply = Reply::decode(&team.handle(&ctx, &key.verifier(), &body).body).unwrap();
    assert!(matches!(reply, Reply::Appended { seq: 0, .. }), "{reply:?}");
    assert!(!store.admin_code_open().unwrap(), "used up");
    std::fs::remove_dir_all(dir).unwrap();
}
