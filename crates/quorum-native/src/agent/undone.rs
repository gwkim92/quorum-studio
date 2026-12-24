//! What the host refused in a turn and nobody has decided about since. The
//! work behind it can be missing, so a later stage of the plan has to wait.
use crate::studio::classic::integrations::Judged;

#[derive(Default)]
pub(super) struct Undone {
    /// Something that no later request of the turn can make good.
    lasting: bool,
    /// Refused commands, each with the thread that asked.
    commands: Vec<(String, Judged)>,
}

impl Undone {
    /// Without a request nobody can tell what was refused, or the host refuses
    /// it every time: changes of files, and tools that the turn does not have.
    pub(super) fn add(&mut self, thread: &str, request: Option<Judged>) {
        let Some(request) = request else {
            self.lasting = true;
            return;
        };
        let refused = (thread.to_owned(), request);
        // An agent often repeats a refused request.
        if !self.commands.contains(&refused) {
            self.commands.push(refused);
        }
    }

    /// Somebody decided about this request, with a yes or a no. That counts
    /// for the same command in the same thread and folder, and only if the
    /// decision was about all the access that was refused before.
    pub(super) fn settle(&mut self, thread: &str, request: &Judged) {
        self.commands
            .retain(|(asked_in, refused)| asked_in != thread || !request.covers(refused));
    }

    pub(super) fn is_empty(&self) -> bool {
        !self.lasting && self.commands.is_empty()
    }
}
