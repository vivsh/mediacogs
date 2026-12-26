//! Ordered expectation matching and operation-local execution claims.

use crate::{ErrorKind, MediaError};
use std::{
    any::Any,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

type Key = &'static str;

pub(super) struct Step {
    key: Key,
    matcher: Box<dyn Any + Send + Sync>,
    description: String,
    delay: Duration,
    cancelled: bool,
    output: std::any::TypeId,
}
type Outcome = Box<dyn Any + Send>;
pub(super) type Draft = (Step, Outcome);
pub(super) enum Plan<T> {
    Step(T),
    Parallel(Vec<Vec<Plan<T>>>),
}

/// Builds typed expectations, ordered by default.
#[derive(Default)]
pub struct MediaMockBuilder {
    segments: Vec<Vec<Plan<Draft>>>,
    pub(super) errors: Vec<String>,

    unordered: bool,
}

impl MediaMockBuilder {
    /// Finalizes an independent, single-use scenario.
    pub fn build(self) -> Result<MediaMock, MediaError> {
        if self.unordered {
            return Err(mismatch("cannot build a nested unordered group"));
        }
        MediaMock::from_builder(self)
    }

    /// Permits independent calls or ordered branches to interleave.
    pub fn unordered(mut self, build: impl FnOnce(Self) -> Self) -> Self {
        let group = build(Self {
            unordered: true,
            ..Self::default()
        });
        self.errors.extend(group.errors);

        if !group.segments.is_empty() {
            self.segments.push(vec![Plan::Parallel(group.segments)]);
        }
        self
    }

    /// Defines an ordered chain within an unordered group.
    #[must_use]
    pub fn branch(mut self, build: impl FnOnce(Self) -> Self) -> Self {
        if !self.unordered {
            self.errors
                .push("branch must be inside an unordered group".into());
            return self;
        }
        let branch = build(Self::default());
        self.errors.extend(branch.errors);

        let steps: Vec<_> = branch.segments.into_iter().flatten().collect();
        if !steps.is_empty() {
            self.segments.push(steps);
        }
        self
    }

    pub(super) fn push<M: Send + Sync + 'static, T: Send + 'static>(
        &mut self,
        key: Key,
        description: String,
        matcher: M,
        result: Result<T, MediaError>,
        delay: Duration,
        cancelled: bool,
    ) {
        if cancelled && !delay.is_zero() {
            self.errors
                .push(format!("{key} cannot be delayed and cancelled"));
        }
        let step = Step {
            key,
            matcher: Box::new(matcher),
            description,
            delay,
            cancelled,
            output: std::any::TypeId::of::<T>(),
        };
        self.segments
            .push(vec![Plan::Step((step, Box::new(result)))]);
    }
}

pub(super) fn mismatch(message: impl Into<String>) -> MediaError {
    MediaError::new(ErrorKind::Validation, message)
}

/// One invocation of the scenario. Payloads and credentials are excluded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MockCall {
    /// Invoked capability operation.
    pub operation: &'static str,
    /// Whether an expectation was reserved.
    pub matched: bool,
}

impl From<Key> for MockCall {
    fn from(key: Key) -> Self {
        Self {
            operation: key,
            matched: true,
        }
    }
}

enum Slot {
    Ready(Outcome),
    InFlight,
    Finished,
}

struct Progress {
    slots: Vec<Slot>,
    calls: Vec<MockCall>,
    violations: Vec<String>,
    violation_count: usize,
}

impl Progress {
    // Retain a bounded amount of failure evidence, even when an application retries.
    fn violation(&mut self, detail: String) {
        self.violation_count = self.violation_count.saturating_add(1);
        if self.violations.len() < 32 {
            self.violations.push(detail);
        }
    }
}

struct Scenario {
    plan: Vec<Plan<usize>>,
    steps: Vec<Step>,

    progress: Mutex<Progress>,
}

fn index_plan(node: Plan<Draft>, steps: &mut Vec<Step>, slots: &mut Vec<Slot>) -> Plan<usize> {
    match node {
        Plan::Step((step, outcome)) => {
            let id = steps.len();
            steps.push(step);
            slots.push(Slot::Ready(outcome));
            Plan::Step(id)
        }
        Plan::Parallel(branches) => Plan::Parallel(
            branches
                .into_iter()
                .map(|branch| {
                    branch
                        .into_iter()
                        .map(|node| index_plan(node, steps, slots))
                        .collect()
                })
                .collect(),
        ),
    }
}

// Returns whether the sequence is unfinished, including a branch waiting on an in-flight call.
fn collect_heads(sequence: &[Plan<usize>], slots: &[Slot], eligible: &mut Vec<usize>) -> bool {
    for node in sequence {
        match node {
            Plan::Step(id) => match &slots[*id] {
                Slot::Ready(_) => {
                    eligible.push(*id);
                    return true;
                }
                Slot::InFlight => return true,
                Slot::Finished => {}
            },
            Plan::Parallel(branches) => {
                let mut pending = false;
                for branch in branches {
                    pending |= collect_heads(branch, slots, eligible);
                }
                if pending {
                    return true;
                }
            }
        }
    }
    false
}

/// Shared, single-use workflow script. Each client and registry shares its progress.
#[derive(Clone)]
pub struct MediaMock {
    inner: Arc<Scenario>,
}

impl MediaMock {
    /// Starts a new, empty scripted workflow.
    pub fn builder() -> MediaMockBuilder {
        MediaMockBuilder::default()
    }

    pub(super) fn from_builder(builder: MediaMockBuilder) -> Result<Self, MediaError> {
        if !builder.errors.is_empty() {
            return Err(mismatch(builder.errors.join("; ")));
        }
        let mut steps = Vec::new();
        let mut slots = Vec::new();
        let plan = builder
            .segments
            .into_iter()
            .flatten()
            .map(|node| index_plan(node, &mut steps, &mut slots))
            .collect();
        Ok(Self {
            inner: Arc::new(Scenario {
                plan,
                steps,
                progress: Mutex::new(Progress {
                    slots,
                    calls: Vec::new(),
                    violations: Vec::new(),
                    violation_count: 0,
                }),
            }),
        })
    }

    fn lock(&self) -> Result<MutexGuard<'_, Progress>, MediaError> {
        self.inner
            .progress
            .lock()
            .map_err(|_| mismatch("mock scenario progress mutex was poisoned"))
    }

    fn eligible(&self, progress: &Progress) -> Vec<usize> {
        let mut eligible = Vec::new();
        collect_heads(&self.inner.plan, &progress.slots, &mut eligible);
        eligible
    }

    /// Fails if any scripted operation was pending, cancelled unexpectedly, or unmatched.
    pub fn verify(&self) -> Result<(), MediaError> {
        let progress = self.lock()?;
        let pending: Vec<_> = progress
            .slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| !matches!(slot, Slot::Finished))
            .map(|(id, _)| format!("#{} {}", id + 1, self.inner.steps[id].key))
            .collect();
        if pending.is_empty() && progress.violation_count == 0 {
            return Ok(());
        }
        Err(mismatch(format!(
            "mock verification failed: {} violation(s) [{}]; unfinished [{}]",
            progress.violation_count,
            progress.violations.join("; "),
            pending.join("; ")
        )))
    }

    /// Returns a snapshot of matched and unexpected invocations without request payloads.
    pub fn calls(&self) -> Result<Vec<MockCall>, MediaError> {
        Ok(self.lock()?.calls.clone())
    }

    pub(super) fn unexpected(&self, key: Key, detail: String) -> MediaError {
        match self.lock() {
            Ok(mut progress) => Self::record_unexpected(&mut progress, key, &detail),
            Err(error) => return error.with_source(mismatch(detail)),
        }
        mismatch(detail)
    }

    fn record_unexpected(progress: &mut Progress, key: Key, detail: &str) {
        if progress.violation_count < 32 {
            progress.calls.push(MockCall {
                matched: false,
                ..MockCall::from(key)
            });
        }
        progress.violation(detail.to_owned());
    }

    /// Evaluate user predicates outside the lock, then reserve one eligible result atomically.
    pub(super) fn claim<M: 'static, T: Send + 'static>(
        &self,
        key: Key,
        matches: impl Fn(&M) -> bool,
    ) -> Result<Claim<T>, MediaError> {
        loop {
            let eligible = {
                let progress = self.lock()?;
                self.eligible(&progress)
            };
            let matches: Vec<_> = eligible
                .iter()
                .copied()
                .filter(|id| {
                    let step = &self.inner.steps[*id];
                    step.key == key
                        && step.output == std::any::TypeId::of::<T>()
                        && step.matcher.downcast_ref::<M>().is_some_and(&matches)
                })
                .collect();
            let mut progress = self.lock()?;
            if self.eligible(&progress) != eligible {
                continue;
            }
            let [id] = matches.as_slice() else {
                let detail = if matches.is_empty() {
                    let expected = eligible
                        .iter()
                        .map(|id| {
                            let step = &self.inner.steps[*id];
                            format!("{} [{}]", step.key, step.description)
                        })
                        .collect::<Vec<_>>()
                        .join("; ");
                    format!("unexpected {key}; eligible expectations: [{expected}]")
                } else {
                    format!("ambiguous {key}; matching steps: {matches:?}")
                };
                Self::record_unexpected(&mut progress, key, &detail);
                return Err(mismatch(detail));
            };
            let id = *id;
            let Slot::Ready(outcome) = std::mem::replace(&mut progress.slots[id], Slot::InFlight)
            else {
                return Err(mismatch("mock expectation lost its available result"));
            };
            progress.calls.push(MockCall::from(key));
            drop(progress);
            let mut claim = Claim {
                scenario: self.clone(),
                id: Some(id),
                result: None,
                expect_cancel: self.inner.steps[id].cancelled,
                delay: self.inner.steps[id].delay,
            };
            return match outcome.downcast::<Result<T, MediaError>>() {
                Ok(result) => {
                    claim.result = Some(*result);
                    Ok(claim)
                }
                Err(_) => Err(mismatch("mock expectation result type was inconsistent")),
            };
        }
    }

    fn complete(&self, id: usize, cancellation: bool) -> Result<(), MediaError> {
        let mut progress = self.lock()?;
        progress.slots[id] = Slot::Finished;
        if cancellation {
            progress.violation(format!(
                "operation cancelled before completion: {}",
                self.inner.steps[id].key
            ));
        }
        Ok(())
    }
}

pub(super) struct Claim<T> {
    scenario: MediaMock,
    id: Option<usize>,
    result: Option<Result<T, MediaError>>,
    expect_cancel: bool,
    delay: Duration,
}

impl<T> Claim<T> {
    pub(super) async fn wait(&mut self) {
        if self.expect_cancel {
            std::future::pending::<()>().await;
        }
        if !self.delay.is_zero() {
            tokio::time::sleep(self.delay).await;
        }
    }

    pub(super) fn take(&mut self) -> Result<T, MediaError> {
        self.result
            .take()
            .ok_or_else(|| mismatch("mock result was already consumed"))
            .and_then(|v| v)
    }
    pub(super) fn complete(&mut self) -> Result<(), MediaError> {
        if let Some(id) = self.id {
            self.scenario.complete(id, false)?;
            self.id = None;
        }
        Ok(())
    }
}

impl<T> Drop for Claim<T> {
    fn drop(&mut self) {
        if let Some(id) = self.id.take()
            && let Err(error) = self.scenario.complete(id, !self.expect_cancel)
        {
            tracing::error!(%error, "could not record cancelled mock invocation");
        }
    }
}
