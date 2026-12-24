//! What a pane's model raises for a ClassicAPI client's `OnModelLoaded` and `OnAnimStarted`, kept
//! until a script may run ([`crate::script::pfui_host::model_scripts`]).

use super::{ModelFileFacts, ModelState};

/// A script a pane's model raises. Neither takes an argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelScript {
    /// `OnModelLoaded`: the model is there and its camera installed.
    Loaded,
    /// `OnAnimStarted`: a sequence began on its key bone.
    Started,
}

impl ModelScript {
    /// The script's name, as `SetScript` stores it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Loaded => "OnModelLoaded",
            Self::Started => "OnAnimStarted",
        }
    }

    /// The script `name` names, as `SetScript` stores it.
    pub fn of(name: &str) -> Option<Self> {
        [Self::Loaded, Self::Started]
            .into_iter()
            .find(|s| s.name() == name)
    }
}

/// The handlers a pane has for the two scripts, and what its model raised for them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelEvents {
    /// The pane has an `OnModelLoaded` handler.
    loaded: bool,
    /// The pane has an `OnAnimStarted` handler.
    started: bool,
    /// Raised and not yet run, in the order the model raised them.
    raised: Vec<ModelScript>,
    /// The copy whose load was raised last ([`super::PaneCopy::build`]), 0 for none.
    build: u64,
    /// The arms already raised, of all the pane's copies made ([`super::CharacterPane::arms`]).
    arms: u64,
}

impl ModelState {
    /// The pane gained (`on`) or lost its handler for `script`. What the model did before counts
    /// under the handlers it had then.
    pub(crate) fn listen(&mut self, script: ModelScript, on: bool) {
        self.note_copy();
        match script {
            ModelScript::Loaded => self.events.loaded = on,
            ModelScript::Started => self.events.started = on,
        }
    }

    /// The pane has a handler for either script.
    pub(crate) fn listens(&self) -> bool {
        self.events.loaded || self.events.started
    }

    /// The model raises `script`: kept only while the pane has a handler for it.
    pub(super) fn raise(&mut self, script: ModelScript) {
        let handled = match script {
            ModelScript::Loaded => self.events.loaded,
            ModelScript::Started => self.events.started,
        };
        if handled {
            self.events.raised.push(script);
        }
    }

    /// The file `SetModel` named has streamed in: the loader's Stand started, or the first
    /// sequence of a file without one (`0x71019b`), and with everything the load deferred played,
    /// the model is ready (`0x7102bc`).
    pub(crate) fn raise_streamed(&mut self, facts: &ModelFileFacts) {
        if facts.stand_id().is_some() {
            self.raise(ModelScript::Started);
        }
        self.raise(ModelScript::Loaded);
    }

    /// Raise what a character pane's copy did since the last look: its load, then a start for each
    /// arm. A copy still loading defers its arms, so it raises nothing until the host has read it.
    pub(crate) fn note_copy(&mut self) {
        let Some(c) = &self.character else {
            return;
        };
        let (Some(copy), Some((read, _))) = (&c.copy, &c.owned) else {
            return;
        };
        if copy.build != *read {
            return;
        }
        let (build, arms) = (copy.build, c.arms);
        if self.events.build != build {
            self.events.build = build;
            self.raise(ModelScript::Loaded);
        }
        for _ in self.events.arms..arms {
            self.raise(ModelScript::Started);
        }
        self.events.arms = arms;
    }

    /// A new copy is about to replace the pane's: what the old one did is raised, and what it
    /// still deferred goes with it.
    pub(crate) fn close_copy(&mut self) {
        self.note_copy();
        if let Some(c) = &self.character {
            self.events.arms = c.arms;
        }
    }

    /// What the model raised since the last take.
    pub(crate) fn take_raised(&mut self) -> Vec<ModelScript> {
        self.note_copy();
        std::mem::take(&mut self.events.raised)
    }
}
