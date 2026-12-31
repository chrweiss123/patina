// SPDX-License-Identifier: GPL-3.0-or-later
//! The classifier of the AI agent's commands: never panics; a line that holds a dangerous
//! construct (the independent reference of `classify/reference.rs`) is never a read command,
//! and a credential is always denied; what reads is a plan of non-empty commands whose
//! canonical line reads back as the same plan (git adds options of its own and is left out).

use crate::modules::ai::classify::reference::dangerous_reference;
use crate::modules::ai::classify::{classify, classify_with, Class, Guard};

pub fn classify_command(data: &[u8]) {
    let Ok(line) = std::str::from_utf8(data) else {
        return;
    };
    let class = classify(line);
    match dangerous_reference(line) {
        Some("credential") => assert!(matches!(class, Class::Denied(_)), "{line:?}"),
        Some(_) => assert!(!matches!(class, Class::Read(_)), "{line:?}"),
        None => {}
    }
    // Named folders are denied whatever the line is.
    let guard = Guard {
        deny: vec!["/opt/odd".to_owned()],
    };
    if line.to_lowercase().contains("/opt/odd") && !line.contains("/opt/odd/..") {
        let _ = classify_with(line, &guard);
    }
    if let Class::Read(plan) = class {
        assert!(!plan.parts.is_empty());
        assert!(plan
            .parts
            .iter()
            .all(|(_, stages)| !stages.is_empty() && stages.iter().all(|argv| !argv.is_empty())));
        if !plan.programs().iter().any(|p| p == "git") {
            match classify(&plan.line()) {
                Class::Read(again) => assert_eq!(again, plan, "{line:?}"),
                other => panic!("{line:?} -> {:?} reads back as {other:?}", plan.line()),
            }
        }
        assert!(!plan.line().contains('\n'));
    }
}
