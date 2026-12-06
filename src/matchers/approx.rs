use thiserror::Error;

use crate::expectation::{AssertionMode, Expectation, ExpectationPolarity};

use super::{Builtin, BuiltinMatcher, Comparison, ComparisonEvidence, Matcher, MatcherDescription};

pub(super) const DEFINITION: BuiltinMatcher = BuiltinMatcher {
    description: MatcherDescription {
        id: "to_approx",
        name: "Approximate equality",
        explanation: "Checks that two finite numbers differ by at most the given absolute tolerance.",
        example: "expect(1.99).to_approx(2.0, 0.02);",
    },
    arguments: "expected, tolerance",
};

impl<Received: Into<f64>, Mode: AssertionMode, Polarity: ExpectationPolarity>
    Expectation<Received, Mode, Polarity>
{
    /// Asserts that two finite numbers differ by at most the absolute tolerance.
    /// Operands must be finite and the tolerance must be finite and nonnegative.
    ///
    /// ```text
    /// use given_when_then::expect;
    /// expect(1.99).to_approx(2.0, 0.02);
    /// ```
    ///
    /// # Panics
    /// Panics at the call site when the assertion fails or a comparison input is invalid.
    #[track_caller]
    pub fn to_approx(self, expected: f64, tolerance: f64) {
        self.assert_builtin(Approx {
            expected,
            tolerance,
        });
    }
}

struct Approx {
    expected: f64,
    tolerance: f64,
}

impl Builtin for Approx {
    const DEFINITION: BuiltinMatcher = DEFINITION;
}

#[derive(Debug, Error)]
enum ApproxRefusal {
    #[error(
        "Approximate equality needs finite operands and a finite, nonnegative absolute tolerance."
    )]
    InvalidInput,
}

struct ApproxEvidence {
    within: Approx,
    received: f64,
}

impl ComparisonEvidence for ApproxEvidence {
    fn expected(&self) -> String {
        format!("{:?} ± {:?}", self.within.expected, self.within.tolerance)
    }

    fn received(&self) -> String {
        format!("{:?}", self.received)
    }
}

impl<Received: Into<f64>> Matcher<Received> for Approx {
    type Evidence = ApproxEvidence;
    type Refusal = ApproxRefusal;

    fn compare(self, received: Received) -> Comparison<Self::Evidence, Self::Refusal> {
        let received = received.into();
        let finite =
            self.expected.is_finite() && received.is_finite() && self.tolerance.is_finite();
        let valid = finite && self.tolerance >= 0.0;
        let difference = (self.expected - received).abs();
        let tolerance = self.tolerance;
        let evidence = ApproxEvidence {
            within: self,
            received,
        };
        if !valid {
            return Comparison::Refused {
                evidence,
                reason: ApproxRefusal::InvalidInput,
            };
        }
        Comparison::from_match(difference <= tolerance, evidence)
    }
}
