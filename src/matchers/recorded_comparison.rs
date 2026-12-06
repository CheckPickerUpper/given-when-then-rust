//! Assertion evidence retained in a scenario attempt.

use std::fmt::{self, Display};

use serde::{Deserialize, Serialize};

use super::{ComparisonEvidence, MatcherId};

/// Whether the caller asserted a match or applied `.not()`.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AssertionPolarity {
    #[default]
    Affirmed,
    Negated,
}

impl AssertionPolarity {
    const fn is_affirmed(&self) -> bool {
        match self {
            Self::Affirmed => true,
            Self::Negated => false,
        }
    }
}

/// Whether the caller required the assertion to pass or marked it `.failing()`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AssertionIntent {
    Required,
    ExpectedToFail,
}

/// The comparison that failed, with its expected and received evidence.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ExpectationFailure {
    pub matcher: MatcherId,
    #[serde(default, skip_serializing_if = "AssertionPolarity::is_affirmed")]
    pub polarity: AssertionPolarity,
    pub expected: String,
    pub received: String,
}

impl ExpectationFailure {
    pub(crate) fn from_evidence(
        matcher: MatcherId,
        polarity: &AssertionPolarity,
        evidence: &impl ComparisonEvidence,
    ) -> Self {
        Self {
            matcher,
            polarity: polarity.clone(),
            expected: evidence.expected(),
            received: evidence.received(),
        }
    }

    /// The matcher call, including its modifiers.
    #[must_use]
    pub const fn call(&self, intent: AssertionIntent) -> AssertionCall<'_> {
        AssertionCall {
            matcher: &self.matcher,
            polarity: &self.polarity,
            intent,
        }
    }
}

impl Display for ExpectationFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}\n\nExpected: {}\nReceived: {}",
            self.call(AssertionIntent::Required),
            self.expected,
            self.received
        )
    }
}

/// The `.failing()` comparison that passed unexpectedly.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct UnexpectedPassAssertion {
    pub matcher: MatcherId,
    #[serde(default, skip_serializing_if = "AssertionPolarity::is_affirmed")]
    pub polarity: AssertionPolarity,
    pub expected: String,
    pub received: String,
}

impl UnexpectedPassAssertion {
    pub(crate) fn from_evidence(
        matcher: MatcherId,
        polarity: &AssertionPolarity,
        evidence: &impl ComparisonEvidence,
    ) -> Self {
        Self {
            matcher,
            polarity: polarity.clone(),
            expected: evidence.expected(),
            received: evidence.received(),
        }
    }

    /// The matcher call that passed.
    #[must_use]
    pub const fn call(&self) -> AssertionCall<'_> {
        AssertionCall {
            matcher: &self.matcher,
            polarity: &self.polarity,
            intent: AssertionIntent::ExpectedToFail,
        }
    }
}

impl Display for UnexpectedPassAssertion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} unexpectedly passed\n\nExpected: {}\nReceived: {}",
            self.call(),
            self.expected,
            self.received
        )
    }
}

/// The comparison a matcher could not perform, with both operands and its reason.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RefusedExpectation {
    pub comparison: ExpectationFailure,
    pub intent: AssertionIntent,
    pub reason: String,
}

impl Display for RefusedExpectation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}\n\n{}\nExpected: {}\nReceived: {}",
            self.comparison.call(self.intent),
            self.reason,
            self.comparison.expected,
            self.comparison.received,
        )
    }
}

/// Formats a built-in or custom assertion call from retained evidence.
pub struct AssertionCall<'evidence> {
    matcher: &'evidence MatcherId,
    polarity: &'evidence AssertionPolarity,
    intent: AssertionIntent,
}

impl Display for AssertionCall<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("expect(received)")?;
        match self.intent {
            AssertionIntent::Required => {}
            AssertionIntent::ExpectedToFail => formatter.write_str(".failing()")?,
        }
        match self.polarity {
            AssertionPolarity::Affirmed => {}
            AssertionPolarity::Negated => formatter.write_str(".not()")?,
        }
        match self.matcher.builtin_arguments() {
            Some(arguments) => write!(formatter, ".{}({arguments})", self.matcher),
            None => write!(formatter, ".to({})", self.matcher),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::{ExpectationFailure, UnexpectedPassAssertion};

    #[test]
    fn a_failed_comparison_prints_expected_then_received() {
        let failure = ExpectationFailure {
            matcher: crate::matchers::equality_matcher_id(),
            polarity: crate::expectation::AssertionPolarity::Affirmed,
            expected: "1001".to_owned(),
            received: "1000".to_owned(),
        };
        assert_eq!(
            failure.to_string(),
            "expect(received).to_equal(expected)\n\nExpected: 1001\nReceived: 1000"
        );
    }

    #[test]
    fn an_unexpectedly_passing_comparison_prints_failing_matcher_expected_and_received() {
        let assertion = UnexpectedPassAssertion {
            matcher: crate::matchers::equality_matcher_id(),
            polarity: crate::expectation::AssertionPolarity::Affirmed,
            expected: "1000".to_owned(),
            received: "1000".to_owned(),
        };
        assert_eq!(
            assertion.to_string(),
            "expect(received).failing().to_equal(expected) unexpectedly passed\n\nExpected: 1000\nReceived: 1000"
        );
    }
}
