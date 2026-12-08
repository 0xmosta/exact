//! A resource over a list (LLP 1017.000 P4c, amended 2026-11-04): `resource
//! r = source(x) for x in list [key=k] as shape S`. The runner keeps one
//! request for each element, keyed as a `for` row is: each element is a
//! member, a runtime row of its own after the declared resources, that asks
//! the source with the element as its one parameter and settles as any
//! resource does. An element that joins adds a member; one that leaves lets
//! only its member's request go; the others go on. `r` itself asks nothing:
//! it reads its members' answers as `S[]` in the list's order, pending or
//! failed when any member is.

use super::{DataSource, FaultRow, Runner, RunnerError, Target};
use crate::held::Held;
use crate::vm::{self, Env, Trap};
use exact_plan::Value;
use std::collections::{HashMap, HashSet};

/// One element's request.
#[derive(Clone)]
pub(super) struct Member {
    pub(super) row: exact_plan::ResourcesRow,
    /// The resource over the list.
    pub(super) family: usize,
    /// The element's canonical key (strings, ECMA-262 numbers with `-0` as `0`, bools), shared with JS `each.js`.
    pub(super) key: String,
    /// The element, the one parameter its arguments read.
    pub(super) item: Value,
    /// Its element left the list: its request was let go, and it settles
    /// to nothing until an element that joins the family takes its row.
    pub(super) gone: bool,
}

/// A rendered page's answers for one list's elements, or for the instances
/// that own one resource.
#[derive(Clone)]
pub(super) struct PageAnswers {
    answers: Vec<FaultRow>,
    by_path: HashMap<String, Vec<usize>>,
    /// The answer after the last one taken.
    next: usize,
    /// The row and answer index of each take, in order.
    taken: Vec<(usize, usize)>,
    /// The store's revision when the boot took the page's answers, which an
    /// element's answer stands for, as a declared seed's does: a store write
    /// in the boot's own settlement asks a store reader again.
    store_revision: u64,
}

impl PageAnswers {
    pub(super) fn new(answers: Vec<FaultRow>, store_revision: u64) -> PageAnswers {
        let mut by_path = HashMap::<_, Vec<_>>::new();
        for (at, answer) in answers.iter().enumerate() {
            if let Some(path) = &answer.path {
                by_path.entry(path.clone()).or_default().push(at);
            }
        }
        PageAnswers {
            answers,
            by_path,
            next: 0,
            taken: Vec::new(),
            store_revision,
        }
    }

    pub(super) fn has_path(&self, path: &str) -> bool {
        self.by_path.contains_key(path)
    }

    /// An answer at `args`, the one of the instance at `path` for an
    /// instance, whose sibling at equal arguments may have shown another
    /// answer or none. Elements with equal arguments make the same request,
    /// so each takes an answer at those arguments, in the page's order. Look
    /// first at the answer after the last one taken: the boot makes the
    /// elements in the list's order, and the page wrote their answers in the
    /// order of their rows, which is the list's unless the list changed
    /// during the render. An element the list moved is found by a scan; one
    /// the render did not answer costs a scan that finds nothing.
    fn take(
        &mut self,
        row: usize,
        path: Option<&str>,
        fallback: bool,
        args: &[Value],
    ) -> Option<&FaultRow> {
        let keyed = path.and_then(|path| {
            let candidates = self.by_path.get(path)?;
            let next = candidates.partition_point(|&at| at < self.next);
            candidates[next..]
                .iter()
                .chain(&candidates[..next])
                .copied()
                // A row the render left asleep, or one a source rule settled, is
                // its path's at any arguments, as a declared resource's is;
                // settlement then decides from the arguments whether its failure
                // stands and whether to ask (`seed_page_row`).
                .find(|&at| {
                    let a = &self.answers[at];
                    a.asleep || a.is_fault() || a.match_args() == args
                })
        });
        let at = keyed.or_else(|| {
            (path.is_none() || fallback).then(|| {
                let count = self.answers.len();
                (0..count)
                    .map(|step| (self.next + step) % count)
                    .find(|&at| {
                        self.answers[at].path.is_none() && self.answers[at].match_args() == args
                    })
            })?
        })?;
        if keyed.is_none() || !fallback {
            self.next = at + 1;
        }
        self.taken.push((row, at));
        Some(&self.answers[at])
    }

    /// How many of the answers an element took.
    pub(super) fn taken(&self) -> usize {
        self.taken
            .iter()
            .map(|(_, at)| at)
            .collect::<HashSet<_>>()
            .len()
    }
}

/// Whether member row `i` is listed in `order`, looked up through `rows`.
pub(super) fn has_member(order: &[usize], rows: &HashSet<usize>, i: usize) -> bool {
    #[cfg(test)]
    scale_tests::count_row();
    let hit = rows.contains(&i);
    debug_assert_eq!(hit, order.contains(&i));
    hit
}

impl<D: DataSource> Runner<D> {
    /// The resource rows the plan declares; the members follow them.
    pub fn declared_resources(&self) -> &[exact_plan::ResourcesRow] {
        &self.plan.resources
    }

    /// Whether row `i` is a resource over a list.
    pub(super) fn is_family(&self, i: usize) -> bool {
        self.resource_row(i).each.len != 0
    }

    /// Row `i`'s element, when it is a member.
    pub(super) fn member(&self, i: usize) -> Option<&Member> {
        self.resources.get(i).and_then(|row| row.member.as_ref())
    }

    /// Member `i`'s state at `args` from the page the runner boots from,
    /// while its list's answers are held. Make it a store reader when its
    /// answer read the store, and ask it again as a seeded resource is, when
    /// the page says so: now when its source can answer (`force`), as the
    /// launch's own ask, not a refresh (`ask_at_launch`, LLP 1162.000 D1),
    /// else at `data_ready`.
    pub(super) fn seed_member(
        &mut self,
        i: usize,
        args: &[Value],
        force: Option<&mut Vec<usize>>,
    ) -> Option<super::ResourceState> {
        // A launch instance's request takes its page's answer as an element
        // does (LLP 1035.005.004 D8).
        let family = match self.owned_row(i) {
            Some(o) => o.site,
            None => self.member(i)?.family,
        };
        self.resources[family].page_answers.as_ref()?;
        let (path, fallback) = match self.owned_row(i) {
            Some(o) => (Some(o.path.clone()), false),
            None => (self.member(i).map(|m| m.key.clone()), true),
        };
        let page = self.resources[family].page_answers.as_mut()?;
        let store_revision = page.store_revision;
        let answer = page.take(i, path.as_deref(), fallback, args)?.clone();
        let closed = force.is_none();
        Some(
            self.seed_page_row(i, answer, store_revision, force, closed)
                .0,
        )
    }

    /// What row `i`'s arguments read as parameters: a member's element.
    pub(super) fn member_params(&self, i: usize) -> &[Value] {
        self.member(i)
            .map_or(&[], |m| std::slice::from_ref(&m.item))
    }

    /// Family `i`'s elements in the list's order: each element's key and
    /// the element, read against this pass's values.
    pub(super) fn elements(
        &self,
        i: usize,
        env: &Env<'_>,
    ) -> Result<Vec<(String, Value)>, RunnerError> {
        let (list, key) = self
            .plan
            .resource_each(self.resource_row(i))
            .expect("a family");
        let Value::List(items) = vm::eval(self.plan.code(list), env, &[])
            .map_err(|t| {
                RunnerError::from(t).evaluated(|| {
                    format!(
                        "resource {:?} each subject",
                        self.plan.str(self.resource_row(i).name)
                    )
                })
            })?
            .value
        else {
            return Err(RunnerError::from(Trap::TypeMismatch {
                pc: 0,
                op: exact_plan::Opcode::LoadResource,
            })
            .evaluated(|| {
                format!(
                    "resource {:?} each subject",
                    self.plan.str(self.resource_row(i).name)
                )
            }));
        };
        let mut out = Vec::with_capacity(items.len());
        for item in items.iter() {
            let params = std::slice::from_ref(item);
            let key = vm::eval(self.plan.code(key), &Env { params, ..*env }, &[])
                .map_err(|t| {
                    RunnerError::from(t).evaluated(|| {
                        format!(
                            "resource {:?} each key",
                            self.plan.str(self.resource_row(i).name)
                        )
                    })
                })?
                .value;
            let Some(key) = member_key(&key) else {
                let resource = self.plan.str(self.resource_row(i).name).to_string();
                return Err(RunnerError::ResourceKey { resource });
            };
            out.push((key, item.clone()));
        }
        Ok(out)
    }

    /// The members of family `i` for `elements`, in their order (an element
    /// whose key repeats an earlier one's reads that one's answer), the set of
    /// those member rows, the family's live members no element keys (which
    /// leave), and the members added for new keys.
    pub(super) fn join(
        &mut self,
        i: usize,
        elements: Vec<(String, Value)>,
    ) -> (Vec<usize>, HashSet<usize>, Vec<usize>, Vec<usize>) {
        let mut by_key = HashMap::with_capacity(elements.len());
        for (m, row) in self.resources.iter().enumerate() {
            #[cfg(test)]
            scale_tests::count_row();
            if let Some(member) = row
                .member
                .as_ref()
                .filter(|row| row.family == i && !row.gone)
            {
                by_key.entry(member.key.clone()).or_insert(m);
            }
        }
        let mut order = Vec::with_capacity(elements.len());
        let mut rows = HashSet::with_capacity(elements.len());
        let mut added = Vec::new();
        for (key, item) in elements {
            #[cfg(test)]
            scale_tests::count_row();
            let found = by_key.get(&key).copied();
            debug_assert_eq!(
                found,
                self.resources.iter().enumerate().find_map(|(m, row)| {
                    row.member
                        .as_ref()
                        .filter(|row| row.family == i && !row.gone && row.key == key)
                        .map(|_| m)
                }),
            );
            let m = match found {
                Some(m) => m,
                None => {
                    let m = self.add_member(i, key.clone(), item.clone());
                    by_key.insert(key, m);
                    added.push(m);
                    m
                }
            };
            if self.resources[m].state.is_none() {
                self.join_member_writes(i, m);
            }
            // A repeated key reads the first element's request.
            #[cfg(test)]
            scale_tests::count_row();
            let first = rows.insert(m);
            debug_assert_eq!(!first, order.contains(&m));
            if first {
                if let Some(Some(row)) = self.resources.get_mut(m).map(|row| &mut row.member) {
                    row.item = item;
                }
            }
            order.push(m);
        }
        let leaving = (self.resources.iter().map(|row| &row.member).enumerate())
            .filter(|(m, row)| {
                #[cfg(test)]
                scale_tests::count_row();
                row.as_ref().is_some_and(|row| {
                    if row.family != i || row.gone {
                        return false;
                    }
                    let listed = rows.contains(m);
                    debug_assert_eq!(listed, order.contains(m));
                    !listed
                })
            })
            .map(|(m, _)| m)
            .collect();
        (order, rows, leaving, added)
    }

    /// A member of family `i` for the element `item` keyed `key`: a copy of
    /// the family's row that asks for one element and answers its type. It
    /// reuses a departed member's row to bound growth across settlements,
    /// unless a request still holds it (LLP 1133.007 D13). A member a pass
    /// leaves unlisted keeps its row until the settlement stands.
    fn add_member(&mut self, i: usize, key: String, item: Value) -> usize {
        let free =
            (self.resources.iter().map(|row| &row.member).enumerate()).position(|(m, row)| {
                row.as_ref().is_some_and(|row| row.family == i && row.gone)
                    && !self.pending.iter().any(|p| p.target == Target::Resource(m))
            });
        let mut row = self.resource_row(i).clone();
        row.ty = self.plan.types[row.ty.0 as usize]
            .elem
            .expect("a list type");
        row.each = Default::default();
        let resource = super::resources::ResourceRow {
            member: Some(Member {
                row,
                family: i,
                key,
                item,
                gone: false,
            }),
            ..Default::default()
        };
        if let Some(m) = free {
            self.refresh_next.retain(|r| *r != m);
            self.launch.retain(|r| *r != m);
            self.forget_resource_row(m);
            self.resources[m] = resource;
            m
        } else {
            let m = self.resources.len();
            self.resources.push(resource);
            m
        }
    }

    /// Family `i`'s value from its members' this pass: their shown values as a
    /// list, pending when any is, failed (with the first failure) when any
    /// is.
    pub(super) fn gather(
        &mut self,
        i: usize,
        order: &[usize],
        resources: &[Option<Held>],
        pending: &[bool],
    ) -> (Value, bool) {
        let value = Value::list(
            (order.iter())
                .map(|&m| {
                    resources[m]
                        .as_ref()
                        .expect("settled")
                        .get(&self.plan)
                        .clone()
                })
                .collect(),
        );
        let failed = order
            .iter()
            .find(|&&m| self.resources[m].failed_args.is_some());
        self.resources[i].failed_args = failed.map(|_| Vec::new());
        self.resources[i].failed_why = failed.and_then(|&m| self.resources[m].failed_why.clone());
        (value, order.iter().any(|&m| pending[m]))
    }

    /// Let go of each member in `leaving`: its request goes, and it holds
    /// nothing from now on.
    pub(super) fn let_go_members(&mut self, leaving: &[usize]) {
        for &m in leaving {
            self.forget(Target::Resource(m));
            let mut member = self.resources[m].member.take().expect("a member");
            if let Some(page) = self.resources[member.family].page_answers.as_mut() {
                page.taken.retain(|(row, _)| *row != m);
            }
            member.gone = true;
            self.resources[m] = super::resources::ResourceRow {
                member: Some(member),
                ..Default::default()
            };
            self.reconciling.retain(|r| *r != m);
        }
        self.sync_pending_flags();
    }

    /// A family is pending while any of its live members is.
    pub(super) fn pending_families(&mut self) {
        for m in 0..self.resources.len() {
            if let Some(row) = self.resources[m].member.as_ref().filter(|row| !row.gone) {
                let family = row.family;
                self.resources[family].pending |= self.resources[m].pending;
            }
        }
    }
}

/// Canonical family member key, matching JS `each.js` (`keyText`): strings,
/// finite numbers formatted by ECMA-262 `Number::toString` (`-0` is `0`), bools.
fn member_key(v: &Value) -> Option<String> {
    Some(match v {
        v @ exact_plan::str_value!() => format!("s:{}", v.text()),
        Value::Number(n) if n.is_finite() => {
            let mut s = String::from("n:");
            exact_num::push_js(*n, &mut s);
            s
        }
        Value::Bool(b) => format!("b:{b}"),
        _ => return None,
    })
}

#[cfg(test)]
#[path = "each_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "each_scale_tests.rs"]
mod scale_tests;
