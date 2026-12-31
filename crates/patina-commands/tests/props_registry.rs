// SPDX-License-Identifier: GPL-3.0-or-later
//! The command registry against a model (a small deterministic generator, no extra crate):
//! what is offered, what resolves and in which order the checks of `authorize` come.

use patina_commands::*;
use patina_ids::{CommandId, ModuleId, PluginId, Right};
use patina_when::{Context, Value, When};
use std::collections::{BTreeMap, BTreeSet};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn flag(&mut self) -> bool {
        self.below(2) == 0
    }
}

const OWNERS: [&str; 3] = ["ai", "files", "plugin.alarm"];

fn make(r: &mut Rng, owner: &str, n: usize) -> Command {
    let id = format!("{owner}.c{n}");
    let mut c = Command::new(&id, owner, "title", "test").unwrap();
    c.when = [
        When::always(),
        When::parse("focus == \"terminal\"").unwrap(),
    ][r.below(2)]
    .clone();
    c.right = r.flag().then(|| Right("net.fetch".into()));
    c
}

fn ctx(r: &mut Rng) -> Context {
    let mut c = Context::default();
    if r.flag() {
        c.set("focus", Value::Text("terminal".into()));
    }
    c
}

#[test]
fn offered_and_resolved_commands_follow_the_model() {
    let mut r = Rng(1);
    for n in 0..500 {
        let mut reg = Registry::new();
        let mut model: BTreeMap<CommandId, Command> = BTreeMap::new();
        let mut off: BTreeSet<ModuleId> = BTreeSet::new();
        for step in 0..40 {
            let at = format!("#{n}/{step}");
            let owner = OWNERS[r.below(3)];
            let oid = ModuleId(owner.to_owned());
            match r.below(5) {
                0 | 1 => {
                    let k = r.below(4);
                    let c = make(&mut r, owner, k);
                    let dup = model.contains_key(&c.id);
                    let res = reg.register(c.clone());
                    assert_eq!(res.is_ok(), !dup, "{at}");
                    if !dup {
                        model.insert(c.id.clone(), c);
                    }
                }
                2 => {
                    let on = r.flag();
                    reg.set_owner_enabled(&oid, on);
                    if on {
                        off.remove(&oid);
                    } else if model.values().any(|c| c.owner == oid) {
                        off.insert(oid);
                    }
                }
                3 => {
                    reg.remove_owner(&oid);
                    model.retain(|_, c| c.owner != oid);
                    off.remove(&oid);
                }
                _ => {}
            }
            assert_eq!(reg.len(), model.len(), "{at}");
            for _ in 0..3 {
                let cx = ctx(&mut r);
                let want: Vec<&CommandId> = model
                    .values()
                    .filter(|c| !off.contains(&c.owner) && c.when.eval(&cx))
                    .map(|c| &c.id)
                    .collect();
                let got: Vec<&CommandId> = reg.visible(&cx).into_iter().map(|c| &c.id).collect();
                assert_eq!(got, want, "{at}");
                // visible is in id order, and every visible command resolves
                assert!(got.windows(2).all(|w| w[0] < w[1]), "{at}");
                for c in model.keys() {
                    let res = reg.resolve(c, &cx);
                    assert_eq!(res.is_ok(), want.contains(&c), "{at} {c}");
                }
                assert!(matches!(
                    reg.resolve(&CommandId("nope.x".into()), &cx),
                    Err(RunError::Unknown(_))
                ));
            }
        }
    }
}

#[test]
fn authorize_checks_in_the_order_that_tells_a_caller_nothing_extra() {
    let mut r = Rng(2);
    let mut reg = Registry::new();
    let mut a = Command::new("ai.go", "ai", "t", "x").unwrap();
    a.right = Some(Right("net.fetch".into()));
    a.when = When::parse("focus == \"terminal\"").unwrap();
    a.args = vec![ArgSpec::new(
        "q",
        patina_ids::MsgRef::new("t"),
        ArgKind::Text { max_len: 4 },
    )];
    reg.register(a).unwrap();
    let id = CommandId("ai.go".into());
    let callers = [
        Caller::User,
        Caller::Plugin(PluginId("p".into())),
        Caller::Lua(PluginId("p".into())),
        Caller::Ai,
        Caller::Script("s".into()),
        Caller::Remote,
    ];
    for _ in 0..2000 {
        let caller = &callers[r.below(callers.len())];
        let has_right = r.flag();
        let rights = move |_: &Caller, _: &Right| has_right;
        let enabled = r.flag();
        reg.set_owner_enabled(&ModuleId("ai".into()), enabled);
        let mut cx = Context::default();
        let applies = r.flag();
        if applies {
            cx.set("focus", Value::Text("terminal".into()));
        }
        let mut args = Args::new();
        let good_args = r.flag();
        args.push(
            "q",
            ArgValue::Text(if good_args { "ok" } else { "too long" }.into()),
        )
        .unwrap();
        let got = reg.authorize(&id, &args, &cx, caller, &rights);
        let want: Result<(), &str> = if !enabled {
            Err("disabled")
        } else if !caller.is_user() && !has_right {
            Err("denied")
        } else if !applies {
            Err("not-applicable")
        } else if !good_args {
            Err("bad-args")
        } else {
            Ok(())
        };
        let got_name = match &got {
            Ok(_) => Ok(()),
            Err(RunError::Disabled(_)) => Err("disabled"),
            Err(RunError::Denied(..)) => Err("denied"),
            Err(RunError::NotApplicable(_)) => Err("not-applicable"),
            Err(RunError::BadArgs(..)) => Err("bad-args"),
            Err(e) => panic!("{e:?}"),
        };
        assert_eq!(
            got_name, want,
            "{caller:?} right={has_right} on={enabled} when={applies} args={good_args}"
        );
    }
}
