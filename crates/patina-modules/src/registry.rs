// SPDX-License-Identifier: GPL-3.0-or-later
//! The registry of modules.

use crate::{Kind, ModuleManifest};
use patina_docks::{
    ActiveContributions, ActiveDiff, ContribKey, Contributions, DockError, DockPoint,
};
use patina_ids::{valid_id, ModuleId, Right};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Asks whether a plugin module may use a dock point: `allowed(owner, "dock.sidebar")`.
/// The app wires it to the rights engine.
pub type RightCheck = Box<dyn Fn(&ModuleId, &Right) -> bool + Send + Sync>;

#[derive(Clone, Debug, PartialEq)]
pub enum ModuleError {
    /// Not a valid id, or the wrong shape for its kind.
    BadId(ModuleId),
    /// The id is taken, or is a dotted prefix of another module's id (or the other way round),
    /// which would let two modules own the same ids.
    IdTaken(ModuleId),
    /// A text of the manifest is not a message id, or the list of `needs` is not valid.
    BadManifest(&'static str),
    Unknown(ModuleId),
    /// A module it needs is not registered.
    MissingNeed {
        module: ModuleId,
        need: ModuleId,
    },
    /// Needs would form a cycle (the path is listed).
    Cycle(Vec<ModuleId>),
    /// Switching on needs these to be on first.
    NeedsOff(Vec<ModuleId>),
    /// Contributions that fail [`Contributions::validate`].
    Invalid(Vec<DockError>),
}

impl fmt::Display for ModuleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadId(m) => write!(f, "module id {m} is not valid for its kind"),
            Self::IdTaken(m) => write!(f, "module id {m} is taken or overlaps another module"),
            Self::BadManifest(w) => write!(f, "module manifest: {w}"),
            Self::Unknown(m) => write!(f, "no module {m}"),
            Self::MissingNeed { module, need } => {
                write!(f, "{module} needs {need}, which is not there")
            }
            Self::Cycle(p) => {
                let p: Vec<_> = p.iter().map(ToString::to_string).collect();
                write!(f, "needs form a cycle: {}", p.join(" -> "))
            }
            Self::NeedsOff(n) => {
                let n: Vec<_> = n.iter().map(ToString::to_string).collect();
                write!(f, "switch on first: {}", n.join(", "))
            }
            Self::Invalid(e) => write!(f, "{} invalid contribution(s)", e.len()),
        }
    }
}
impl std::error::Error for ModuleError {}

/// The result of switching: every module that changed state, in the order the hooks must run
/// (dependants first when going off; the module itself is last), and what the GUI must update.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Switched {
    pub switched: Vec<ModuleId>,
    pub diff: ActiveDiff,
}

/// All modules and which are on.
pub struct Registry {
    manifests: BTreeMap<ModuleId, ModuleManifest>,
    enabled: BTreeSet<ModuleId>,
    check: RightCheck,
    /// The contributions shown at the last look, to make the next diff from.
    shown: BTreeSet<ContribKey>,
}

fn is_plugin_id(id: &ModuleId) -> bool {
    id.as_str()
        .strip_prefix("plugin.")
        .is_some_and(|r| !r.is_empty())
}

fn overlaps(a: &ModuleId, b: &ModuleId) -> bool {
    Contributions::owns(a, b.as_str()) || Contributions::owns(b, a.as_str())
}

impl Registry {
    /// A registry whose plugins may use a dock point only when `check` says so.
    pub fn new(check: RightCheck) -> Self {
        Self {
            manifests: BTreeMap::new(),
            enabled: BTreeSet::new(),
            check,
            shown: BTreeSet::new(),
        }
    }

    /// Registers a module, switched off. Refuses a bad id, an id that overlaps another module,
    /// invalid contributions and a cycle of `needs`. A module may name a need that is not
    /// registered yet; it cannot be switched on before that need is there.
    pub fn add(&mut self, m: ModuleManifest) -> Result<(), ModuleError> {
        let id = &m.id;
        let shape_ok = valid_id(id.as_str())
            && match m.kind {
                Kind::Plugin => is_plugin_id(id),
                Kind::Builtin => id.as_str() != "plugin" && !id.as_str().starts_with("plugin."),
            };
        if !shape_ok {
            return Err(ModuleError::BadId(id.clone()));
        }
        if self.manifests.keys().any(|e| overlaps(e, id)) {
            return Err(ModuleError::IdTaken(id.clone()));
        }
        for t in [&m.title, &m.summary] {
            if !patina_docks::valid_msg(t) {
                return Err(ModuleError::BadManifest(
                    "title and summary must be message ids",
                ));
            }
        }
        let mut seen = BTreeSet::new();
        if m.needs.len() > MAX_NEEDS
            || !m
                .needs
                .iter()
                .all(|n| valid_id(n.as_str()) && seen.insert(n))
        {
            return Err(ModuleError::BadManifest(
                "needs: valid ids, no duplicates, at most 16",
            ));
        }
        m.contributes.validate(id).map_err(ModuleError::Invalid)?;
        if let Some(path) = self.cycle_through(&m) {
            return Err(ModuleError::Cycle(path));
        }
        self.manifests.insert(m.id.clone(), m);
        Ok(())
    }

    /// A path of needs from `m` back to `m`, over the registered modules.
    fn cycle_through(&self, m: &ModuleManifest) -> Option<Vec<ModuleId>> {
        fn walk(
            reg: &Registry,
            at: &ModuleId,
            target: &ModuleId,
            path: &mut Vec<ModuleId>,
            seen: &mut BTreeSet<ModuleId>,
        ) -> bool {
            path.push(at.clone());
            if at == target {
                return true;
            }
            if seen.insert(at.clone()) {
                if let Some(next) = reg.manifests.get(at) {
                    if next.needs.iter().any(|n| walk(reg, n, target, path, seen)) {
                        return true;
                    }
                }
            }
            path.pop();
            false
        }
        let mut path = vec![m.id.clone()];
        let mut seen = BTreeSet::new();
        m.needs
            .iter()
            .any(|n| walk(self, n, &m.id, &mut path, &mut seen))
            .then_some(path)
    }

    /// Switches a module on or off. Off: modules that need it go off first and are reported.
    /// On: the modules it needs must be on already, else [`ModuleError::NeedsOff`] names them.
    /// Switching to the state it is in changes nothing.
    pub fn set_enabled(&mut self, id: &ModuleId, on: bool) -> Result<Switched, ModuleError> {
        let m = self
            .manifests
            .get(id)
            .ok_or_else(|| ModuleError::Unknown(id.clone()))?;
        if self.enabled.contains(id) == on {
            return Ok(Switched::default());
        }
        let mut switched = Vec::new();
        if on {
            let mut off = Vec::new();
            for n in &m.needs {
                if !self.manifests.contains_key(n) {
                    return Err(ModuleError::MissingNeed {
                        module: id.clone(),
                        need: n.clone(),
                    });
                }
                if !self.enabled.contains(n) {
                    off.push(n.clone());
                }
            }
            if !off.is_empty() {
                return Err(ModuleError::NeedsOff(off));
            }
            self.enabled.insert(id.clone());
        } else {
            self.dependants_off(id, &mut switched);
            self.enabled.remove(id);
        }
        switched.push(id.clone());
        Ok(Switched {
            switched,
            diff: self.refresh(),
        })
    }

    /// Adds, depth first, the enabled modules that need `id` (and theirs) to `out`, and switches them off.
    fn dependants_off(&mut self, id: &ModuleId, out: &mut Vec<ModuleId>) {
        let deps: Vec<ModuleId> = self
            .manifests
            .values()
            .filter(|m| m.needs.contains(id) && self.enabled.contains(&m.id))
            .map(|m| m.id.clone())
            .collect();
        for d in deps {
            self.dependants_off(&d, out);
            if self.enabled.remove(&d) {
                out.push(d);
            }
        }
    }

    /// Switches off and forgets a module (a plugin that is removed). Dependants go off, as with
    /// [`set_enabled`](Self::set_enabled); they stay registered.
    pub fn remove(&mut self, id: &ModuleId) -> Result<Switched, ModuleError> {
        let s = self.set_enabled(id, false)?; // a module that is off adds nothing: the diff is complete
        self.manifests.remove(id);
        Ok(s)
    }

    /// Switches on the built-in modules that are on by default, needs first. One whose needs
    /// cannot be met stays off.
    pub fn enable_defaults(&mut self) -> Switched {
        let mut s = Switched::default();
        loop {
            let next = self.manifests.values().find(|m| {
                m.kind == Kind::Builtin
                    && m.default_on
                    && !self.enabled.contains(&m.id)
                    && m.needs.iter().all(|n| self.enabled.contains(n))
            });
            let Some(id) = next.map(|m| m.id.clone()) else {
                break;
            };
            self.enabled.insert(id.clone());
            s.switched.push(id);
        }
        s.diff = self.refresh();
        s
    }

    pub fn is_enabled(&self, id: &ModuleId) -> bool {
        self.enabled.contains(id)
    }

    pub fn manifest(&self, id: &ModuleId) -> Option<&ModuleManifest> {
        self.manifests.get(id)
    }

    /// All modules, by id (the modules page).
    pub fn modules(&self) -> impl Iterator<Item = &ModuleManifest> {
        self.manifests.values()
    }

    /// The enabled modules that need `id`, directly or not: what switching it off would turn off.
    pub fn dependants(&self, id: &ModuleId) -> Vec<ModuleId> {
        let mut out = BTreeSet::new();
        let mut todo = vec![id.clone()];
        while let Some(at) = todo.pop() {
            for m in self.manifests.values() {
                if m.needs.contains(&at) && self.enabled.contains(&m.id) && out.insert(m.id.clone())
                {
                    todo.push(m.id.clone());
                }
            }
        }
        out.into_iter().collect()
    }

    /// What the enabled modules add. A plugin gets only the dock points its rights allow; what it
    /// asked for beyond that is listed in `denied`.
    pub fn active(&self) -> ActiveContributions {
        let mut parts: Vec<(ModuleId, Contributions)> = Vec::new();
        let mut denied = Vec::new();
        for m in self
            .manifests
            .values()
            .filter(|m| self.enabled.contains(&m.id))
        {
            let mut c = m.contributes.clone();
            if m.kind == Kind::Plugin {
                for p in c.retain_points(|p: DockPoint| (self.check)(&m.id, &p.right())) {
                    denied.push((m.id.clone(), p));
                }
            }
            parts.push((m.id.clone(), c));
        }
        let mut a = ActiveContributions::build(parts.iter().map(|(i, c)| (i, c)));
        a.denied = denied;
        a
    }

    /// Looks again (after the user granted or took back a right) and returns what changed since
    /// the last look.
    pub fn refresh(&mut self) -> ActiveDiff {
        let now = self.active().keys();
        let d = ActiveDiff::between(&self.shown, &now);
        self.shown = now;
        d
    }
}

const MAX_NEEDS: usize = 16;
