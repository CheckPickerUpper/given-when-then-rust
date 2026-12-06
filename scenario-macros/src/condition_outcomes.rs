use crate::assertion_bindings::{BindingState, SyntaxBindings};

pub(crate) enum ConditionOutcomes<'scenario> {
    Both {
        when_true: BindingState<'scenario>,
        when_false: BindingState<'scenario>,
    },
    One {
        value: bool,
        reached: BindingState<'scenario>,
        other_scope: SyntaxBindings<'scenario>,
    },
}

impl<'scenario> ConditionOutcomes<'scenario> {
    pub(crate) fn value(state: BindingState<'scenario>, known: Option<bool>) -> Self {
        match known {
            Some(value) => Self::One {
                value,
                other_scope: state.syntax_bindings(),
                reached: state,
            },
            None => Self::pattern(state.clone(), state),
        }
    }

    pub(crate) fn pattern(
        when_true: BindingState<'scenario>,
        when_false: BindingState<'scenario>,
    ) -> Self {
        Self::Both {
            when_true,
            when_false,
        }
    }

    pub(crate) fn can_be(&self, expected: bool) -> bool {
        match self {
            Self::Both { .. } => true,
            Self::One { value, .. } => *value == expected,
        }
    }

    pub(crate) fn state_for_syntax(&self, value: bool) -> BindingState<'scenario> {
        match self {
            Self::Both { when_true, .. } if value => when_true.clone(),
            Self::Both { when_false, .. } => when_false.clone(),
            Self::One {
                value: reached_value,
                reached,
                ..
            } if value == *reached_value => reached.clone(),
            Self::One {
                reached,
                other_scope,
                ..
            } => reached.clone().with_syntax_bindings(other_scope),
        }
    }

    pub(crate) fn joined(&self) -> BindingState<'scenario> {
        match self {
            Self::Both {
                when_true,
                when_false,
            } => when_true.join(when_false),
            Self::One { reached, .. } => reached.clone(),
        }
    }

    pub(crate) fn leave_scope(self) -> Self {
        match self {
            Self::Both {
                mut when_true,
                mut when_false,
            } => {
                when_true.leave_scope();
                when_false.leave_scope();
                Self::pattern(when_true, when_false)
            }
            Self::One {
                value, mut reached, ..
            } => {
                reached.leave_scope();
                Self::value(reached, Some(value))
            }
        }
    }

    pub(crate) fn after_branches(
        &self,
        when_true: BindingState<'scenario>,
        when_false: BindingState<'scenario>,
    ) -> BindingState<'scenario> {
        match self {
            Self::Both { .. } => when_true.join(&when_false),
            Self::One { value: true, .. } => when_true,
            Self::One { value: false, .. } => when_false,
        }
    }

    pub(crate) fn invert(self) -> Self {
        match self {
            Self::Both {
                when_true,
                when_false,
            } => Self::pattern(when_false, when_true),
            Self::One {
                value,
                reached,
                other_scope,
            } => Self::One {
                value: !value,
                reached,
                other_scope,
            },
        }
    }

    pub(crate) fn short_circuit(&self, right: &Self, right_runs_when: bool) -> Self {
        let mut on_both = right.state_for_syntax(true);
        let mut right_cutoff = right.state_for_syntax(false);
        on_both.promote_operand_scope();
        right_cutoff.leave_scope();
        if !right_runs_when {
            std::mem::swap(&mut on_both, &mut right_cutoff);
        }

        let left_can_skip = self.can_be(!right_runs_when);
        let left_can_run_right = self.can_be(right_runs_when);
        let both_can_continue = left_can_run_right && right.can_be(right_runs_when);
        let right_can_skip = left_can_run_right && right.can_be(!right_runs_when);
        let cutoff = match (left_can_skip, right_can_skip) {
            (true, true) => self.state_for_syntax(!right_runs_when).join(&right_cutoff),
            (true, false) => self.state_for_syntax(!right_runs_when),
            (false, true | false) => right_cutoff,
        };
        match (both_can_continue, left_can_skip || right_can_skip) {
            (true, true) => {
                if right_runs_when {
                    return Self::pattern(on_both, cutoff);
                }
                Self::pattern(cutoff, on_both)
            }
            (true, false) => Self::One {
                value: right_runs_when,
                reached: on_both,
                other_scope: cutoff.syntax_bindings(),
            },
            (false, true | false) => Self::One {
                value: !right_runs_when,
                reached: cutoff,
                other_scope: on_both.syntax_bindings(),
            },
        }
    }
}
