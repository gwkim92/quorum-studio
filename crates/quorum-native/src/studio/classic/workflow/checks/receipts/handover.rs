//! The project's own check ran before a review, so that a reviewer can cite its
//! result. Nobody relied on it by then: if it proves nothing, another command
//! can still prove a check.
use super::*;
use crate::terminal::Checked;

pub(crate) struct Handover {
    pub(crate) command: String,
    pub(crate) checked: Checked,
    pub(crate) ran: Ran,
    origin: Origin,
}

/// The project around one execution of a check.
pub(crate) struct Ran {
    /// The checkout that the result belongs to.
    pub(crate) state: Arc<SourceState>,
    /// The checkout as the check left it.
    pub(crate) left: Arc<SourceState>,
    /// Nobody saved a file while the check ran.
    pub(crate) settled: bool,
    /// Files that moved while the check ran.
    pub(crate) moved: BTreeSet<String>,
    /// Files that somebody saved during the execution before this one.
    pub(crate) repeated_for: BTreeSet<String>,
}

impl Handover {
    pub(crate) fn of_host(command: String, checked: Checked, ran: Ran) -> Self {
        Self {
            command,
            checked,
            ran,
            origin: Origin::Host,
        }
    }

    /// The host only saw how the command of an agent ended and what it printed.
    pub(crate) fn of_agent(
        command: String,
        (exit, ms): (i64, u64),
        report: Value,
        state: Arc<SourceState>,
    ) -> Self {
        Self {
            command,
            checked: Checked {
                exit: Some(exit),
                ms,
                report,
                truncated: false,
                output: String::new(),
                missed: None,
            },
            ran: Ran {
                left: state.clone(),
                state,
                settled: true,
                moved: BTreeSet::new(),
                repeated_for: BTreeSet::new(),
            },
            origin: Origin::Agent,
        }
    }
}

/// The project's own check gave no result. Without a hindrance nobody was
/// allowed to run it.
#[derive(Clone)]
pub(crate) struct Unrun {
    /// Empty if the project has none.
    pub(crate) command: String,
    pub(crate) hindrance: Option<Hindrance>,
}

impl Unrun {
    /// The check of a project, before anybody ran it.
    pub(crate) fn of(command: Option<String>) -> Self {
        let hindrance = command.is_none().then(Hindrance::undeclared);
        Self {
            command: command.unwrap_or_default(),
            hindrance,
        }
    }
}

/// What the host has to say about the project's own check.
#[derive(Clone)]
pub(crate) enum Offer {
    Measured(Arc<Handover>),
    Unrun(Unrun),
}

impl ReviewProofs {
    /// The record for a reviewer without a tool of the host. It can only cite
    /// what the host ran on its own.
    pub(crate) fn for_reader(run: &Value, step: &Value) -> Self {
        Self {
            state: Default::default(),
            ..Self::new(run, step)
        }
    }

    /// Record this result as if the reviewer had asked for it. A repetition
    /// keeps the ID that the reviewer already knows. Null if no report of this
    /// review could cite it.
    pub(crate) fn adopt(&self, given: &Handover) -> Result<Value> {
        let Handover {
            command,
            checked,
            ran,
            origin,
        } = given;
        self.note_noise(&ran.moved);
        self.note_repeat(&ran.repeated_for);
        let Some(check) = self.ids.first().cloned() else {
            return Ok(Value::Null);
        };
        let args = json!({"command":command,"checkId":check});
        let target = Target {
            check,
            cwd: String::new(),
            // The same command of the reviewer runs somewhere else.
            request: self.request(&args).filter(|_| *origin == Origin::Host),
            args,
            receipt: self.known_as(command),
            origin: *origin,
        };
        let stamp = self.stamp(&target, &ran.state);
        let mut result = json!({"command":command,"ok":checked.exit == Some(0),
            "exitCode":checked.exit,"truncated":checked.truncated});
        if let Some(missed) = &checked.missed {
            result["environment"] = json!(missed);
        }
        let report = match checked.report.is_null() {
            true => json!({"format":"command"}),
            false => checked.report.clone(),
        };
        self.record(
            target,
            Some(stamp.clone()),
            Some(stamp),
            &mut result,
            report,
        )?;
        // A script can hide its failures behind a good exit code.
        let failures = Tally::of(&checked.report, true, false).failed;
        let failed = checked.exit != Some(0) || failures.unwrap_or(0) > 0;
        if failed && !checked.output.is_empty() {
            result["output"] = json!(checked.output);
        }
        Ok(result)
    }

    /// No file that counts differs between both states.
    pub(crate) fn same_ground(&self, one: &SourceState, other: &SourceState) -> bool {
        self.ground.revision(one) == self.ground.revision(other)
    }

    fn known_as(&self, command: &str) -> Option<String> {
        let view = self.state.lock().ok()?;
        let mut receipts = view.receipts.iter();
        let known = receipts.find(|r| r.suite.cwd.is_empty() && r.suite.command == command);
        known.map(|receipt| receipt.id.clone()).or_else(|| {
            let [reserved, id] = view.reserved.as_ref()?;
            (reserved == command).then(|| id.clone())
        })
    }

    /// The ID that the result of this command will have if the reviewer runs it
    /// in its own shell. It proves nothing before.
    pub(crate) fn reserve(&self, command: &str) -> Result<String> {
        let id = uuid();
        let mut view = self.state.lock().map_err(|_| "STATE")?;
        view.reserved = Some([command.to_owned(), id.clone()]);
        Ok(id)
    }

    pub(crate) fn reserved(&self, command: &str) -> bool {
        let view = self.state.lock();
        view.is_ok_and(|view| {
            view.reserved
                .as_ref()
                .is_some_and(|[own, _]| own == command)
        })
    }

    pub(crate) fn note_unrun(&self, unrun: Unrun) {
        if let Ok(mut view) = self.state.lock() {
            view.unrun = Some(unrun);
        }
    }

    /// Look for the checks that the project had before the run.
    pub(crate) async fn miss(&self, project: &Path) -> Lost {
        match self.expected.is_some() {
            true => self.compare_declared(Declared::read(project).await.as_ref()),
            false => Lost::default(),
        }
    }

    /// None if nobody could read what the project names now.
    pub(in super::super) fn compare_declared(&self, now: Option<&Declared>) -> Lost {
        let expected = self.expected.as_ref();
        let found = expected.map_or_else(Lost::default, |before| before.lost(now));
        if let Ok(mut view) = self.state.lock() {
            view.lost.update(now, &found);
        }
        found
    }

    /// The reviewer asked for a script that is not there. None if it was not
    /// there before the run either. Otherwise its result stays open, unless the
    /// user wanted it to go.
    pub(crate) fn misses(&self, target: &Target, command: &str) -> Option<Lost> {
        let before = self.expected.as_ref().filter(|_| target.cwd.is_empty());
        let mut lost = before?.missed(command)?;
        if let Ok(mut view) = self.state.lock() {
            let next = view.lost.replaced.get(command).cloned();
            if let Some(next) = next {
                lost = Lost::default();
                lost.replaced.insert(command.to_owned(), next);
            } else {
                view.lost.add(&lost);
            }
        }
        Some(lost)
    }

    /// The reviewer has a tool that runs commands.
    pub(crate) fn runs_commands(&self) -> bool {
        self.state.lock().is_ok_and(|view| view.active)
    }
}
