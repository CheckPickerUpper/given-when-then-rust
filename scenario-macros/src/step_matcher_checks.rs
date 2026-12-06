use std::collections::HashMap;
use std::ptr;

use proc_macro2::{Ident, TokenStream};
use quote::quote;
use syn::visit::{self, Visit};
use syn::{BinOp, Block, Expr, ExprMethodCall, Lit, Pat, PatIdent, Stmt, UnOp};

use crate::assertion_bindings::{
    Binding, BindingState, Bindings, BranchWrites, Configured, ExpectationInput, Local, Write,
};
use crate::assertion_cfg::{any_configuration, cfg_condition};
use crate::condition_outcomes::ConditionOutcomes;
use crate::matcher_check_expansion::{CheckAdvice, PredicateTypeChecks, rewrite_matcher_checks};
use crate::matcher_spelling::{MatcherCheck, advise_matcher, unparenthesized};

pub(crate) struct ExpandedStep {
    pub(crate) enter: TokenStream,
    pub(crate) check_binding: Option<Ident>,
    pub(crate) block: Block,
}

pub(crate) fn check_matcher_spellings(library: &TokenStream, steps: &mut [ExpandedStep]) {
    let mut collected = StepMatcherChecks::default();
    for step in &*steps {
        if let Some(binding) = &step.check_binding {
            collected.bindings.declare(
                binding,
                &[],
                Local::initialized(false, vec![Configured::always(Binding::Check)]),
            );
        }
        for statement in &step.block.stmts {
            collected.visit_stmt(statement);
        }
    }
    let StepMatcherChecks {
        type_checks,
        syntax_refusals,
        ..
    } = collected;
    rewrite_matcher_checks(
        library,
        type_checks,
        syntax_refusals,
        steps.iter_mut().map(|step| &mut step.block),
    );
}

#[derive(Default)]
struct StepMatcherChecks<'scenario> {
    bindings: Bindings<'scenario>,
    pass: AnalysisPass,
    unreachable_syntax: bool,
    gates: Vec<TokenStream>,
    type_checks: HashMap<*const Expr, PredicateTypeChecks>,
    syntax_refusals: HashMap<*const Expr, Vec<Configured<syn::Error>>>,
}

#[derive(Default)]
enum AnalysisPass {
    #[default]
    Checks,
    LoopWrites,
}

impl<'scenario> StepMatcherChecks<'scenario> {
    fn inspect_path<Value>(
        &mut self,
        reachable: bool,
        inspect: impl FnOnce(&mut Self) -> Value,
    ) -> Value {
        let enclosing_unreachable = self.unreachable_syntax;
        self.unreachable_syntax |= !reachable;
        let result = inspect(self);
        self.unreachable_syntax = enclosing_unreachable;
        result
    }

    fn scan_branch(&mut self, scan: impl FnOnce(&mut Self)) -> BranchWrites {
        let snapshot = self.bindings.enter_branch();
        scan(self);
        self.bindings.leave_branch(snapshot)
    }

    fn scan_and_join_branch(&mut self, scan: impl FnOnce(&mut Self)) {
        let writes = self.scan_branch(scan);
        self.bindings.join_branch(writes);
    }

    fn scan_branch_state(
        &mut self,
        scan: impl FnOnce(&mut Self),
    ) -> (BindingState<'scenario>, BranchWrites) {
        let snapshot = self.bindings.enter_branch();
        scan(self);
        let mut state = self.bindings.snapshot();
        state.leave_scope();
        (state, self.bindings.leave_branch(snapshot))
    }

    fn scan_loop(&mut self, iteration: impl Fn(&mut Self)) {
        match self.pass {
            AnalysisPass::LoopWrites => self.scan_and_join_branch(iteration),
            AnalysisPass::Checks => {
                // An iteration can read a value left by an earlier iteration.
                self.pass = AnalysisPass::LoopWrites;
                let earlier_writes = self.scan_branch(&iteration);
                self.pass = AnalysisPass::Checks;
                self.scan_and_join_branch(|scan| {
                    scan.bindings.join_branch(earlier_writes);
                    iteration(scan);
                });
            }
        }
    }

    fn visit_condition(&mut self, expression: &'scenario Expr) -> ConditionOutcomes<'scenario> {
        let expression = unparenthesized(expression);
        if let Expr::Binary(binary) = expression
            && let Some(when) = right_runs_when(&binary.op)
        {
            let open_gates = self.gates.len();
            let outcomes = self.visit_short_circuit(binary, when);
            self.gates.truncate(open_gates);
            return outcomes;
        }
        if let Expr::Let(pattern) = expression {
            let open_gates = self.gates.len();
            let outcomes = self.visit_let_condition(pattern);
            self.gates.truncate(open_gates);
            return outcomes;
        }
        if let Expr::Unary(negation) = expression
            && matches!(negation.op, UnOp::Not(_))
        {
            let open_gates = self.gates.len();
            for attribute in &negation.attrs {
                self.visit_attribute(attribute);
            }
            let outcomes = self.visit_condition(&negation.expr).invert();
            self.gates.truncate(open_gates);
            return outcomes;
        }
        if let Expr::Block(block) = expression
            && block.label.is_none()
            && let Some((Stmt::Expr(tail, None), prefix)) = block.block.stmts.split_last()
        {
            let open_gates = self.gates.len();
            for attribute in &block.attrs {
                self.visit_attribute(attribute);
            }
            self.bindings.enter_scope();
            for statement in prefix {
                self.visit_stmt(statement);
            }
            let outcomes = self.visit_condition(tail).leave_scope();
            self.bindings.leave_scope();
            self.gates.truncate(open_gates);
            return outcomes;
        }
        self.visit_expr(expression);
        ConditionOutcomes::value(self.bindings.snapshot(), known_condition(expression))
    }

    fn visit_let_condition(
        &mut self,
        expression: &'scenario syn::ExprLet,
    ) -> ConditionOutcomes<'scenario> {
        for attribute in &expression.attrs {
            self.visit_attribute(attribute);
        }
        self.visit_expr(&expression.expr);
        let unmatched = self.bindings.snapshot();
        self.bind_let(&expression.pat, &expression.expr);
        ConditionOutcomes::pattern(self.bindings.snapshot(), unmatched)
    }

    fn visit_short_circuit(
        &mut self,
        binary: &'scenario syn::ExprBinary,
        when: bool,
    ) -> ConditionOutcomes<'scenario> {
        for attribute in &binary.attrs {
            self.visit_attribute(attribute);
        }
        let left = self.visit_condition(&binary.left);
        let right_reachable = left.can_be(when);
        self.bindings.restore(left.state_for_syntax(when));
        let snapshot = self.bindings.enter_branch();
        let right = self.inspect_path(right_reachable, |scan| scan.visit_condition(&binary.right));
        let writes = self.bindings.leave_branch(snapshot);
        if right_reachable {
            self.bindings.record_branch_writes(writes);
        }
        left.short_circuit(&right, when)
    }

    fn value_sources(&self, expression: &'scenario Expr) -> Vec<Configured<&'scenario Expr>> {
        let expression = ungroup(expression);
        let Some(name) = named_variable(expression) else {
            return vec![Configured::always(expression)];
        };
        self.bindings
            .lookup(name)
            .into_iter()
            .map(|binding| {
                binding.map(|origin| match origin {
                    Some(Binding::Value(source)) => source,
                    None | Some(Binding::Check | Binding::Expectation(_) | Binding::Other) => {
                        expression
                    }
                })
            })
            .collect()
    }

    fn source_bindings(&self, expression: &'scenario Expr) -> Vec<Configured<Binding<'scenario>>> {
        let expression = ungroup(expression);
        if let Some(name) = named_variable(expression) {
            return self
                .bindings
                .lookup(name)
                .into_iter()
                .map(|binding| binding.map(|origin| origin.unwrap_or(Binding::Other)))
                .collect();
        }
        let expectations = self.expect_inputs(expression);
        if expectations.is_empty() {
            return vec![Configured::always(Binding::Value(expression))];
        }
        let available = any_configuration(expectations.iter().map(|input| input.gates.as_slice()));
        let mut sources: Vec<_> = expectations
            .into_iter()
            .map(|input| input.map(Binding::Expectation))
            .collect();
        if let Some(available) = available {
            sources.push(Configured {
                value: Binding::Value(expression),
                gates: vec![quote!(not(#available))],
            });
        }
        sources
    }

    fn bind_let(&mut self, pattern: &'scenario Pat, expression: &'scenario Expr) {
        let mut sources = Vec::new();
        collect_let_sources(pattern, expression, &mut sources);
        let mut names = PatternNames::default();
        names.visit_pat(pattern);
        let aliases: Vec<_> = names
            .0
            .into_iter()
            .map(|binding| {
                let source = sources
                    .iter()
                    .find_map(|(name, source)| ptr::eq(*name, binding).then_some(*source));
                let origins = source.map_or_else(
                    || vec![Configured::always(Binding::Other)],
                    |source| self.source_bindings(source),
                );
                let origins = if self.unreachable_syntax {
                    origins
                        .into_iter()
                        .map(|origin| {
                            origin.map(|binding| match binding {
                                Binding::Value(_) => Binding::Other,
                                Binding::Check | Binding::Expectation(_) | Binding::Other => {
                                    binding
                                }
                            })
                        })
                        .collect()
                } else {
                    origins
                };
                (
                    binding,
                    Local::initialized(binding.mutability.is_some(), origins),
                )
            })
            .collect();
        for (binding, source) in aliases {
            self.bindings.declare(&binding.ident, &self.gates, source);
        }
    }

    fn write_place(&mut self, place: &Expr, write: &Write<'_, 'scenario>) {
        let place = ungroup(place);
        if let Some(name) = named_variable(place) {
            self.bindings.write(name, &self.gates, write);
        } else if let Expr::Tuple(tuple) = place {
            for field in &tuple.elems {
                self.write_place(field, &Write::UnknownValue);
            }
        } else if let Expr::Array(array) = place {
            for item in &array.elems {
                self.write_place(item, &Write::UnknownValue);
            }
        }
    }

    fn expect_inputs(
        &self,
        expression: &'scenario Expr,
    ) -> Vec<Configured<ExpectationInput<'scenario>>> {
        let expression = ungroup(expression);
        if let Some(name) = named_variable(expression) {
            return self
                .bindings
                .lookup(name)
                .into_iter()
                .filter_map(|binding| {
                    let Some(Binding::Expectation(input)) = binding.value else {
                        return None;
                    };
                    Some(binding.map(|_| input))
                })
                .collect();
        }
        if let Expr::Call(call) = expression {
            if !is_free_expect(&call.func) || call.args.len() != 1 {
                return Vec::new();
            }
            let available = named_variable(ungroup(&call.func)).map_or_else(
                || vec![Configured::always(None)],
                |name| self.bindings.lookup(name),
            );
            return available
                .into_iter()
                .filter(|binding| binding.value.is_none())
                .flat_map(|binding| self.input_arguments(call.args.first(), &binding.gates))
                .collect();
        }
        let Expr::MethodCall(call) = expression else {
            return Vec::new();
        };
        if call.method == "expect" && call.args.len() == 1 {
            let Some(name) = named_variable(ungroup(&call.receiver)) else {
                return Vec::new();
            };
            return self
                .bindings
                .lookup(name)
                .into_iter()
                .filter(|binding| matches!(binding.value, Some(Binding::Check)))
                .flat_map(|binding| self.input_arguments(call.args.first(), &binding.gates))
                .collect();
        }
        if call.args.is_empty() && (call.method == "failing" || call.method == "not") {
            return self
                .expect_inputs(&call.receiver)
                .into_iter()
                .map(|source| {
                    source.map(|mut input| {
                        input.expected_failure |= call.method == "failing";
                        input.negated ^= call.method == "not";
                        input
                    })
                })
                .collect();
        }
        Vec::new()
    }

    fn input_arguments(
        &self,
        argument: Option<&'scenario Expr>,
        gates: &[TokenStream],
    ) -> Vec<Configured<ExpectationInput<'scenario>>> {
        argument
            .into_iter()
            .flat_map(|value| self.value_sources(value))
            .map(|origin| {
                origin
                    .map(|value| ExpectationInput {
                        value,
                        negated: false,
                        expected_failure: false,
                    })
                    .under(gates)
            })
            .collect()
    }

    fn record_check(&mut self, expression: &'scenario Expr, call: &'scenario ExprMethodCall) {
        match self.pass {
            AnalysisPass::Checks => {}
            AnalysisPass::LoopWrites => return,
        }
        let inputs = self.expect_inputs(&call.receiver);
        if inputs.is_empty() {
            return;
        }
        let arguments = call.args.first().map_or_else(
            || vec![Configured::always(None)],
            |argument| {
                self.value_sources(argument)
                    .into_iter()
                    .map(|source| source.map(Some))
                    .collect()
            },
        );
        for input in &inputs {
            for argument in &arguments {
                self.record_configured_check(expression, call, input, argument);
            }
        }
    }

    fn record_receiver_effect(
        &mut self,
        expression: &'scenario Expr,
        call: &'scenario ExprMethodCall,
    ) {
        let Some(receiver) = named_variable(ungroup(&call.receiver)) else {
            return;
        };
        let known_dsl = self.expect_inputs(expression);
        let mut gates = self.gates.clone();
        if !known_dsl.is_empty() {
            // Recognized expectation builders preserve their receiver's role for the next link.
            let Some(available) =
                any_configuration(known_dsl.iter().map(|input| input.gates.as_slice()))
            else {
                return;
            };
            gates.push(quote!(not(#available)));
        }
        self.bindings.write(receiver, &gates, &Write::UnknownValue);
    }

    fn record_configured_check(
        &mut self,
        expression: &'scenario Expr,
        call: &'scenario ExprMethodCall,
        input: &Configured<ExpectationInput<'scenario>>,
        argument: &Configured<Option<&'scenario Expr>>,
    ) {
        let received = input.value.value;
        let Some(advice) = advise_matcher(
            &call.method,
            argument.value,
            received,
            input.value.negated,
            input.value.expected_failure,
        ) else {
            return;
        };
        let check_span = call.method.span();
        let gates = self
            .gates
            .iter()
            .chain(&input.gates)
            .chain(&argument.gates)
            .cloned()
            .collect();
        match advice.check {
            MatcherCheck::Syntax => {
                self.syntax_refusals
                    .entry(ptr::from_ref(expression))
                    .or_default()
                    .push(Configured {
                        value: syn::Error::new(check_span, advice.message),
                        gates,
                    });
            }
            MatcherCheck::Operands(operands) => {
                self.type_checks
                    .entry(ptr::from_ref(received))
                    .or_insert_with(|| PredicateTypeChecks {
                        operands,
                        checks: Vec::new(),
                    })
                    .checks
                    .push(CheckAdvice {
                        message: advice.message,
                        check_span,
                        gates,
                    });
            }
        }
    }
}

impl<'scenario> Visit<'scenario> for StepMatcherChecks<'scenario> {
    fn visit_stmt(&mut self, statement: &'scenario Stmt) {
        let open_gates = self.gates.len();
        visit::visit_stmt(self, statement);
        self.gates.truncate(open_gates);
    }

    fn visit_attribute(&mut self, attribute: &'scenario syn::Attribute) {
        if let Some(condition) = cfg_condition(&attribute.meta) {
            self.gates.push(condition);
        }
    }

    fn visit_block(&mut self, block: &'scenario Block) {
        self.bindings.enter_scope();
        visit::visit_block(self, block);
        self.bindings.leave_scope();
    }

    fn visit_local(&mut self, local: &'scenario syn::Local) {
        for attribute in &local.attrs {
            self.visit_attribute(attribute);
        }
        let Some(initializer) = &local.init else {
            let mut names = PatternNames::default();
            names.visit_pat(&local.pat);
            for name in names.0 {
                self.bindings.declare(
                    &name.ident,
                    &self.gates,
                    Local::uninitialized(name.mutability.is_some()),
                );
            }
            return;
        };
        self.visit_expr(&initializer.expr);
        if let Some((_, diverging)) = &initializer.diverge {
            drop(self.scan_branch(|scan| scan.visit_expr(diverging)));
        }
        self.bind_let(&local.pat, &initializer.expr);
    }

    fn visit_pat_ident(&mut self, pattern: &'scenario syn::PatIdent) {
        let value = Local::initialized(
            pattern.mutability.is_some(),
            vec![Configured::always(Binding::Other)],
        );
        self.bindings.declare(&pattern.ident, &self.gates, value);
        visit::visit_pat_ident(self, pattern);
    }

    fn visit_expr(&mut self, expression: &'scenario Expr) {
        let open_gates = self.gates.len();
        visit::visit_expr(self, expression);
        if let Expr::MethodCall(call) = expression {
            self.record_check(expression, call);
            self.record_receiver_effect(expression, call);
        }
        self.gates.truncate(open_gates);
    }

    fn visit_expr_assign(&mut self, assignment: &'scenario syn::ExprAssign) {
        visit::visit_expr_assign(self, assignment);
        if self.unreachable_syntax {
            self.write_place(&assignment.left, &Write::UnknownValue);
            return;
        }
        let sources = self.source_bindings(&assignment.right);
        self.write_place(&assignment.left, &Write::Assign(&sources));
    }

    fn visit_expr_binary(&mut self, binary: &'scenario syn::ExprBinary) {
        if let Some(when) = right_runs_when(&binary.op) {
            let outcomes = self.visit_short_circuit(binary, when);
            self.bindings.restore(outcomes.joined());
            return;
        }
        visit::visit_expr_binary(self, binary);
        if matches!(
            binary.op,
            BinOp::AddAssign(_)
                | BinOp::SubAssign(_)
                | BinOp::MulAssign(_)
                | BinOp::DivAssign(_)
                | BinOp::RemAssign(_)
                | BinOp::BitXorAssign(_)
                | BinOp::BitAndAssign(_)
                | BinOp::BitOrAssign(_)
                | BinOp::ShlAssign(_)
                | BinOp::ShrAssign(_)
        ) {
            self.write_place(&binary.left, &Write::UnknownValue);
        }
    }

    fn visit_expr_reference(&mut self, reference: &'scenario syn::ExprReference) {
        visit::visit_expr_reference(self, reference);
        if reference.mutability.is_some() {
            self.write_place(&reference.expr, &Write::UnknownValue);
        }
    }

    fn visit_expr_closure(&mut self, closure: &'scenario syn::ExprClosure) {
        self.scan_and_join_branch(|scan| visit::visit_expr_closure(scan, closure));
    }

    fn visit_expr_for_loop(&mut self, loop_: &'scenario syn::ExprForLoop) {
        for attribute in &loop_.attrs {
            self.visit_attribute(attribute);
        }
        self.visit_expr(&loop_.expr);
        self.scan_loop(|scan| {
            scan.visit_pat(&loop_.pat);
            scan.visit_block(&loop_.body);
        });
    }

    fn visit_expr_if(&mut self, conditional: &'scenario syn::ExprIf) {
        for attribute in &conditional.attrs {
            self.visit_attribute(attribute);
        }
        self.bindings.enter_scope();
        let condition = self.visit_condition(&conditional.cond);
        let then_possible = condition.can_be(true);
        let else_possible = condition.can_be(false);
        self.bindings.restore(condition.state_for_syntax(true));
        let (mut then_state, then_writes) = self.scan_branch_state(|scan| {
            scan.inspect_path(then_possible, |scan| {
                scan.visit_block(&conditional.then_branch);
            });
        });
        then_state.leave_scope();

        let mut else_state = condition.state_for_syntax(false);
        else_state.leave_scope();
        if let Some((_, branch)) = &conditional.else_branch {
            self.bindings.restore(else_state);
            let (state, writes) = self.scan_branch_state(|scan| {
                scan.inspect_path(else_possible, |scan| scan.visit_expr(branch));
            });
            else_state = state;
            if else_possible {
                self.bindings.record_branch_writes(writes);
            }
        }
        self.bindings
            .restore(condition.after_branches(then_state, else_state));
        if then_possible {
            self.bindings.record_branch_writes(then_writes);
        }
    }

    fn visit_expr_match(&mut self, expression: &'scenario syn::ExprMatch) {
        for attribute in &expression.attrs {
            self.visit_attribute(attribute);
        }
        self.visit_expr(&expression.expr);
        let mut writes = Vec::new();
        for arm in &expression.arms {
            let open_gates = self.gates.len();
            let snapshot = self.bindings.enter_branch();
            for attribute in &arm.attrs {
                self.visit_attribute(attribute);
            }
            self.visit_pat(&arm.pat);
            let guard_writes = self.bindings.writes_in_branch(&snapshot);
            self.visit_expr(&arm.body);
            self.gates.truncate(open_gates);
            writes.push(self.bindings.leave_branch(snapshot));
            // A failed guard can still have changed a binding before the next arm.
            self.bindings.join_branch(guard_writes);
        }
        for branch in writes {
            self.bindings.join_branch(branch);
        }
    }

    fn visit_expr_while(&mut self, loop_: &'scenario syn::ExprWhile) {
        self.scan_loop(|scan| {
            for attribute in &loop_.attrs {
                scan.visit_attribute(attribute);
            }
            let condition = scan.visit_condition(&loop_.cond);
            let can_run = condition.can_be(true);
            scan.bindings.restore(condition.state_for_syntax(true));
            if can_run {
                scan.visit_block(&loop_.body);
            } else {
                drop(scan.scan_branch(|scan| {
                    scan.inspect_path(false, |scan| scan.visit_block(&loop_.body));
                }));
            }
        });
    }

    fn visit_expr_loop(&mut self, loop_: &'scenario syn::ExprLoop) {
        self.scan_loop(|scan| visit::visit_expr_loop(scan, loop_));
    }

    fn visit_expr_async(&mut self, block: &'scenario syn::ExprAsync) {
        self.scan_and_join_branch(|scan| visit::visit_expr_async(scan, block));
    }

    fn visit_expr_let(&mut self, expression: &'scenario syn::ExprLet) {
        drop(self.visit_let_condition(expression));
    }

    fn visit_pat_guard(&mut self, pattern: &'scenario syn::PatGuard) {
        for attribute in &pattern.attrs {
            self.visit_attribute(attribute);
        }
        self.visit_pat(&pattern.pat);
        let states = self.visit_condition(&pattern.guard);
        self.bindings.restore(states.state_for_syntax(true));
    }

    // A nested Rust item cannot capture the scenario's bindings.
    fn visit_item(&mut self, _: &'scenario syn::Item) {}
}

fn right_runs_when(operator: &BinOp) -> Option<bool> {
    if matches!(operator, BinOp::And(_)) {
        return Some(true);
    }
    if matches!(operator, BinOp::Or(_)) {
        return Some(false);
    }
    None
}

fn known_condition(expression: &Expr) -> Option<bool> {
    let Expr::Lit(literal) = expression else {
        return None;
    };
    let Lit::Bool(value) = &literal.lit else {
        return None;
    };
    Some(value.value)
}

#[derive(Default)]
struct PatternNames<'scenario>(Vec<&'scenario PatIdent>);

impl<'scenario> Visit<'scenario> for PatternNames<'scenario> {
    fn visit_pat_ident(&mut self, name: &'scenario PatIdent) {
        self.0.push(name);
        visit::visit_pat_ident(self, name);
    }
}

fn named_variable(expression: &Expr) -> Option<&Ident> {
    let Expr::Path(path) = expression else {
        return None;
    };
    path.path.get_ident()
}

fn is_free_expect(expression: &Expr) -> bool {
    let Expr::Path(path) = ungroup(expression) else {
        return false;
    };
    path.qself.is_none()
        && path
            .path
            .segments
            .last()
            .is_some_and(|segment| segment.ident == "expect")
}

fn collect_let_sources<'scenario>(
    pattern: &'scenario Pat,
    source: &'scenario Expr,
    sources: &mut Vec<(&'scenario PatIdent, &'scenario Expr)>,
) {
    if let Pat::Type(typed) = pattern {
        collect_let_sources(&typed.pat, source, sources);
        return;
    }
    if let Pat::Paren(parenthesized) = pattern {
        collect_let_sources(&parenthesized.pat, source, sources);
        return;
    }
    if let Pat::Ident(binding) = pattern
        && binding.by_ref.is_none()
    {
        sources.push((binding, source));
        return;
    }
    if let (Pat::Tuple(pattern), Expr::Tuple(source)) = (pattern, ungroup(source))
        && pattern.elems.len() == source.elems.len()
    {
        for (pattern, source) in pattern.elems.iter().zip(&source.elems) {
            collect_let_sources(pattern, source, sources);
        }
    }
    if let (Pat::TupleStruct(pattern), Expr::Call(source)) = (pattern, ungroup(source))
        && let Expr::Path(callee) = ungroup(&source.func)
        && callee.qself.is_none()
        && pattern.qself.is_none()
        && pattern.elems.len() == source.args.len()
        && {
            let path = &pattern.path;
            let callee = &callee.path;
            quote!(#path).to_string() == quote!(#callee).to_string()
        }
    {
        for (pattern, source) in pattern.elems.iter().zip(&source.args) {
            collect_let_sources(pattern, source, sources);
        }
    }
}

fn ungroup(expression: &Expr) -> &Expr {
    let expression = unparenthesized(expression);
    if let Expr::Block(block) = expression
        && block.label.is_none()
        && let [Stmt::Expr(tail, None)] = block.block.stmts.as_slice()
    {
        return ungroup(tail);
    }
    expression
}
