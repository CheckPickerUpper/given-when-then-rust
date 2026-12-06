//! Type checks emitted by `#[feature]` for predicates with a dedicated matcher.

use std::{convert::Infallible, marker::PhantomData};

use super::{
    CollectionItems, Emptiness, Matcher, RangeInteger, TextBytes, be_ok, be_some, contain,
};

/// Tests whether containment accepts the argument as it was written.
pub struct ContainValue;

/// Tests whether containment accepts the value borrowed by the argument.
pub struct ContainBorrowedValue;

/// Tests whether the receiver and argument can be compared as text.
pub struct TextPattern;

/// Tests whether the receiver can report an empty collection.
pub struct EmptyCollection;

/// Tests whether the receiver can report empty text.
pub struct EmptyText;

/// Tests whether `to_be_some` and `to_be_none` can check the receiver.
pub struct OptionValue;

/// Tests whether `to_be_ok` and `to_be_err` can check the receiver.
pub struct ResultValue;

/// Tests whether an ordering comparison can be written as an integer range.
pub struct IntegerOrdering;

trait ReplacesPredicate<Rule, Argument: ?Sized> {}

impl<Received: ?Sized, Argument> ReplacesPredicate<ContainValue, Argument> for Received where
    for<'value> contain::Contain<Argument>: Matcher<&'value Received>
{
}

impl<Received: ?Sized, Argument> ReplacesPredicate<ContainBorrowedValue, &Argument> for Received where
    for<'value> contain::Contain<Argument>: Matcher<&'value Received>
{
}

impl<Received: AsRef<str> + ?Sized, Argument: AsRef<str> + ?Sized>
    ReplacesPredicate<TextPattern, Argument> for Received
{
}

impl<Received: Emptiness<CollectionItems> + ?Sized> ReplacesPredicate<EmptyCollection, ()>
    for Received
{
}

impl<Received: Emptiness<TextBytes> + ?Sized> ReplacesPredicate<EmptyText, ()> for Received {}

impl<Received> ReplacesPredicate<OptionValue, ()> for Received where
    be_some::BeSome: Matcher<Received>
{
}

impl<Received> ReplacesPredicate<ResultValue, ()> for Received where be_ok::BeOk: Matcher<Received> {}

impl<Received: RangeInteger> ReplacesPredicate<IntegerOrdering, &Received> for &Received {}

/// Captures an operand's type without holding a borrow during the other operand's check.
#[must_use]
pub fn operand_type<Operand: ?Sized>(_: &Operand) -> PhantomData<fn(&Operand)> {
    PhantomData
}

/// Uses the original call's argument or temporary receiver to infer the operand's type.
#[must_use]
pub fn remember_operand<Operand>(_: &mut PhantomData<fn(&Operand)>, operand: Operand) -> Operand {
    operand
}

/// Supplies an operand only in the uninhabited arm of a predicate check.
#[must_use]
pub fn infer_operand<Operand>(uninhabited: &Infallible) -> Operand {
    match *uninhabited {}
}

/// Projects an authored place's receiver type into the uninhabited arm.
pub trait PredicateReceiver<'operand> {
    type Receiver;

    /// Uses the owned type when it is sized and a reference when it is unsized.
    fn __gwt_predicate_receiver(self, uninhabited: &Infallible) -> Self::Receiver;
}

impl<'operand, Received: ?Sized + 'operand> PredicateReceiver<'operand>
    for &&PhantomData<fn(&Received)>
{
    type Receiver = &'operand mut Received;

    fn __gwt_predicate_receiver(self, uninhabited: &Infallible) -> Self::Receiver {
        infer_operand(uninhabited)
    }
}

impl<Received> PredicateReceiver<'_> for &PhantomData<fn(&Received)> {
    type Receiver = Received;

    fn __gwt_predicate_receiver(self, uninhabited: &Infallible) -> Self::Receiver {
        infer_operand(uninhabited)
    }
}

/// Carries the operands' types for the compiler's method lookup.
pub struct PredicateOperands<Rule, Received: ?Sized, Argument: ?Sized> {
    types: PhantomData<fn(Rule, &Received, &Argument)>,
}

/// Pairs the operand types with the matcher that might replace the predicate.
#[must_use]
pub fn predicate_operands<Rule, Received: ?Sized, Argument: ?Sized>(
    _: PhantomData<fn(&Received)>,
    _: PhantomData<fn(&Argument)>,
) -> PredicateOperands<Rule, Received, Argument> {
    PredicateOperands { types: PhantomData }
}

/// The dedicated matcher can compare these operands.
pub struct UseMatcher;

/// Selects the dedicated matcher when it can compare the operands.
pub trait PredicateSpelling {
    type Spelling;

    /// Lets method lookup select the closest implementation whose bounds hold.
    fn __gwt_matcher_spelling(self) -> Self::Spelling;
}

impl<Rule, Received: ?Sized, Argument: ?Sized> PredicateSpelling
    for &&PredicateOperands<Rule, Received, Argument>
{
    type Spelling = ();

    fn __gwt_matcher_spelling(self) -> Self::Spelling {}
}

impl<Rule, Received: ReplacesPredicate<Rule, Argument> + ?Sized, Argument: ?Sized> PredicateSpelling
    for &PredicateOperands<Rule, Received, Argument>
{
    type Spelling = UseMatcher;

    fn __gwt_matcher_spelling(self) -> Self::Spelling {
        UseMatcher
    }
}
