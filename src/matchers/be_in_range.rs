use std::convert::Infallible;
use std::fmt::Debug;
use std::ops::{Bound, RangeBounds};

use crate::expectation::{AssertionMode, Expectation};

use super::{Builtin, BuiltinMatcher, Comparison, ComparisonEvidence, Matcher, MatcherDescription};

pub(super) const DEFINITION: BuiltinMatcher = BuiltinMatcher {
    description: MatcherDescription {
        id: "to_be_in_range",
        name: "Be in range",
        explanation: "Checks an integer against inclusive, exclusive or unbounded endpoints.",
        example: "expect(mana).to_be_in_range(10..=20);",
    },
    arguments: "range",
};

/// A primitive integer accepted by [`Expectation::to_be_in_range`].
pub trait RangeInteger: Debug + Ord + sealed::Sealed {}

mod sealed {
    pub trait Sealed {}
}

macro_rules! range_integers {
    ($($integer:ty),+ $(,)?) => {
        $(
            impl sealed::Sealed for $integer {}
            impl RangeInteger for $integer {}
        )+
    };
}

range_integers!(
    i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize
);

impl<Received: RangeInteger, Mode: AssertionMode> Expectation<Received, Mode> {
    /// Asserts that the received value falls within the range.
    ///
    /// Use `10..` for at least 10, `..=20` for at most 20, or `10..=20` for both.
    ///
    /// ```
    /// use given_when_then::expect;
    ///
    /// # fn open_source_emvk_integer_bounds() {
    /// expect(15_i16).to_be_in_range(10..=20);
    /// # }
    /// # open_source_emvk_integer_bounds();
    /// ```
    ///
    /// Range checks accept primitive integer types.
    ///
    /// ```compile_fail,E0599
    /// use given_when_then::expect;
    ///
    /// # fn open_source_emvk_string_ordering_is_not_an_integer_bound() {
    /// expect("medium").to_be_in_range("low"..="top");
    /// # }
    /// # open_source_emvk_string_ordering_is_not_an_integer_bound();
    /// ```
    ///
    /// # Panics
    /// Panics at the call site when the assertion fails.
    #[track_caller]
    pub fn to_be_in_range(self, range: impl RangeBounds<Received>) {
        self.assert_builtin(BeInRange(&range));
    }
}

struct BeInRange<'range, Range>(&'range Range);

impl<Range> Builtin for BeInRange<'_, Range> {
    const DEFINITION: BuiltinMatcher = DEFINITION;
}

impl<'range, Received: RangeInteger + 'range, Range: RangeBounds<Received>> Matcher<Received>
    for BeInRange<'range, Range>
{
    type Evidence = RangeEvidence<'range, Received>;
    type Refusal = Infallible;

    fn compare(self, received: Received) -> Comparison<Self::Evidence> {
        let bounds = (self.0.start_bound(), self.0.end_bound());
        Comparison::from_match(
            RangeBounds::<Received>::contains(&bounds, &received),
            RangeEvidence { bounds, received },
        )
    }
}

struct RangeEvidence<'range, Received> {
    bounds: (Bound<&'range Received>, Bound<&'range Received>),
    received: Received,
}

impl<Received: Debug> ComparisonEvidence for RangeEvidence<'_, Received> {
    fn expected(&self) -> String {
        let (start, end) = self.bounds;
        let start = match start {
            Bound::Included(value) => format!("{value:?}"),
            Bound::Excluded(value) => return format!("(Excluded({value:?}), {end:?})"),
            Bound::Unbounded => String::new(),
        };
        match end {
            Bound::Included(value) => format!("{start}..={value:?}"),
            Bound::Excluded(value) => format!("{start}..{value:?}"),
            Bound::Unbounded => format!("{start}.."),
        }
    }

    fn received(&self) -> String {
        format!("{:#?}", self.received)
    }
}
