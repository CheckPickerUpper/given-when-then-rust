use std::collections::HashMap;
use std::ptr;
use std::rc::Rc;

use proc_macro2::{Ident, TokenStream};
use quote::quote;
use syn::Expr;
use syn::ext::IdentExt;

use crate::assertion_cfg::{all_conditions, any_configuration};

#[derive(Clone)]
pub(crate) struct Configured<Value> {
    pub(crate) value: Value,
    pub(crate) gates: Vec<TokenStream>,
}

impl<Value> Configured<Value> {
    pub(crate) fn always(value: Value) -> Self {
        Self {
            value,
            gates: Vec::new(),
        }
    }

    pub(crate) fn map<Mapped>(self, map: impl FnOnce(Value) -> Mapped) -> Configured<Mapped> {
        Configured {
            value: map(self.value),
            gates: self.gates,
        }
    }

    pub(crate) fn under(mut self, gates: &[TokenStream]) -> Self {
        self.gates.extend_from_slice(gates);
        self
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Binding<'scenario> {
    Check,
    Expectation(ExpectationInput<'scenario>),
    Value(&'scenario Expr),
    Other,
}

#[derive(Clone, Copy)]
pub(crate) struct ExpectationInput<'scenario> {
    pub(crate) value: &'scenario Expr,
    pub(crate) negated: bool,
    pub(crate) expected_failure: bool,
}

#[derive(Clone)]
pub(crate) enum Local<'scenario> {
    Mutable(Vec<Configured<Binding<'scenario>>>),
    Immutable(ImmutableLocal<'scenario>),
}

#[derive(Clone)]
pub(crate) struct ImmutableLocal<'scenario> {
    origins: Vec<Configured<Binding<'scenario>>>,
    before_first_write: Option<Vec<TokenStream>>,
}

impl<'scenario> Local<'scenario> {
    pub(crate) fn initialized(mutable: bool, origins: Vec<Configured<Binding<'scenario>>>) -> Self {
        if mutable {
            return Self::Mutable(origins);
        }
        Self::Immutable(ImmutableLocal {
            origins,
            before_first_write: None,
        })
    }

    pub(crate) fn uninitialized(mutable: bool) -> Self {
        if mutable {
            return Self::Mutable(vec![Configured::always(Binding::Other)]);
        }
        Self::Immutable(ImmutableLocal {
            origins: Vec::new(),
            before_first_write: Some(Vec::new()),
        })
    }

    fn origins(&self) -> Vec<Configured<Binding<'scenario>>> {
        match self {
            Self::Mutable(origins) => origins.clone(),
            Self::Immutable(local) => {
                let mut origins = local.origins.clone();
                if let Some(gates) = &local.before_first_write {
                    origins.push(Configured {
                        value: Binding::Other,
                        gates: gates.clone(),
                    });
                }
                origins
            }
        }
    }

    fn join(&self, other: &Self) -> Self {
        match (self, other) {
            (Self::Mutable(left), Self::Mutable(right)) => {
                Self::Mutable(join_origins(left, right, None))
            }
            (Self::Immutable(left), Self::Immutable(right)) => {
                let before_first_write = left
                    .before_first_write
                    .as_ref()
                    .zip(right.before_first_write.as_ref())
                    .map(|(left, right)| left.iter().chain(right).cloned().collect());
                let origins =
                    join_origins(&left.origins, &right.origins, before_first_write.as_deref());
                Self::Immutable(ImmutableLocal {
                    origins,
                    before_first_write,
                })
            }
            (Self::Mutable(_), Self::Immutable(_)) | (Self::Immutable(_), Self::Mutable(_)) => {
                self.clone()
            }
        }
    }
}

fn join_origins<'scenario>(
    left: &[Configured<Binding<'scenario>>],
    right: &[Configured<Binding<'scenario>>],
    before_first_write: Option<&[TokenStream]>,
) -> Vec<Configured<Binding<'scenario>>> {
    let mut known: Vec<_> = left
        .iter()
        .filter_map(|left| {
            let mut agrees = right
                .iter()
                .filter(|right| left.value.has_same_origin(right.value))
                .map(|right| right.gates.as_slice())
                .peekable();
            agrees.peek()?;
            let mut shared = left.clone();
            if let Some(configuration) = any_configuration(agrees) {
                shared.gates.push(configuration);
            }
            Some(shared)
        })
        .collect();
    if let Some(covered) = any_configuration(
        known
            .iter()
            .map(|origin| origin.gates.as_slice())
            .chain(before_first_write),
    ) {
        known.push(Configured {
            value: Binding::Other,
            gates: vec![quote!(not(#covered))],
        });
    }
    known
}

impl Binding<'_> {
    fn has_same_origin(self, other: Self) -> bool {
        match (self, other) {
            (Self::Check, Self::Check) => true,
            (Self::Value(left), Self::Value(right)) => ptr::eq(left, right),
            (Self::Expectation(left), Self::Expectation(right)) => {
                ptr::eq(left.value, right.value)
                    && left.negated == right.negated
                    && left.expected_failure == right.expected_failure
            }
            (
                Self::Check | Self::Expectation(_) | Self::Value(_) | Self::Other,
                Self::Check | Self::Expectation(_) | Self::Value(_) | Self::Other,
            ) => false,
        }
    }
}

pub(crate) enum Write<'a, 'scenario> {
    Assign(&'a [Configured<Binding<'scenario>>]),
    UnknownValue,
}

#[derive(Clone)]
struct Declaration<'scenario> {
    name: &'scenario Ident,
    gates: Vec<TokenStream>,
    local: Rc<Local<'scenario>>,
}

#[derive(Clone, Default)]
struct Scope<'scenario> {
    declarations: HashMap<String, Vec<Declaration<'scenario>>>,
}

#[derive(Clone)]
struct BindingAddress {
    scope: usize,
    name: String,
    declaration: usize,
}

#[derive(Clone, Default)]
pub(crate) struct BindingState<'scenario> {
    root: Scope<'scenario>,
    nested: Vec<Scope<'scenario>>,
}

pub(crate) struct SyntaxBindings<'scenario>(Option<Scope<'scenario>>);

impl<'scenario> BindingState<'scenario> {
    pub(crate) fn syntax_bindings(&self) -> SyntaxBindings<'scenario> {
        let scope = self.nested.last().cloned().map(|mut scope| {
            for declaration in scope.declarations.values_mut().flatten() {
                declaration.local = Rc::new(Local::initialized(
                    matches!(&*declaration.local, Local::Mutable(_)),
                    vec![Configured::always(Binding::Other)],
                ));
            }
            scope
        });
        SyntaxBindings(scope)
    }

    pub(crate) fn with_syntax_bindings(mut self, syntax: &SyntaxBindings<'scenario>) -> Self {
        let (Some(scope), Some(syntax)) = (self.nested.last_mut(), &syntax.0) else {
            return self;
        };
        let mut lexical = syntax.clone();
        for (name, declarations) in &mut lexical.declarations {
            if let Some(real) = scope.declarations.get(name) {
                for declaration in declarations {
                    if let Some(real) = real
                        .iter()
                        .find(|real| ptr::eq(real.name, declaration.name))
                    {
                        declaration.local = Rc::clone(&real.local);
                    }
                }
            }
        }
        *scope = lexical;
        self
    }

    pub(crate) fn leave_scope(&mut self) {
        drop(self.nested.pop());
    }

    pub(crate) fn promote_operand_scope(&mut self) {
        if let Some(scope) = self.nested.pop() {
            let enclosing = self.current_scope();
            for (name, mut declarations) in scope.declarations {
                enclosing
                    .declarations
                    .entry(name)
                    .or_default()
                    .append(&mut declarations);
            }
        }
    }

    pub(crate) fn join(&self, other: &Self) -> Self {
        let mut joined = self.clone();
        let left = std::iter::once(&mut joined.root).chain(joined.nested.iter_mut());
        let right = std::iter::once(&other.root).chain(&other.nested);
        for (left, right) in left.zip(right) {
            for (name, declarations) in &mut left.declarations {
                let Some(other_declarations) = right.declarations.get(name) else {
                    continue;
                };
                for (declaration, other) in declarations.iter_mut().zip(other_declarations) {
                    if ptr::eq(declaration.name, other.name)
                        && !Rc::ptr_eq(&declaration.local, &other.local)
                    {
                        declaration.local = Rc::new(declaration.local.join(&other.local));
                    }
                }
            }
        }
        joined
    }

    fn current_scope(&mut self) -> &mut Scope<'scenario> {
        match self.nested.last_mut() {
            Some(scope) => scope,
            None => &mut self.root,
        }
    }
}

pub(crate) struct BranchSnapshot<'scenario> {
    state: BindingState<'scenario>,
    first_write: usize,
}

pub(crate) struct BranchWrites(Vec<Configured<BindingAddress>>);

#[derive(Default)]
pub(crate) struct Bindings<'scenario> {
    state: BindingState<'scenario>,
    branch_scopes: Vec<usize>,
    branch_writes: Vec<Configured<BindingAddress>>,
}

impl<'scenario> Bindings<'scenario> {
    pub(crate) fn snapshot(&self) -> BindingState<'scenario> {
        self.state.clone()
    }

    pub(crate) fn restore(&mut self, state: BindingState<'scenario>) {
        self.state = state;
    }

    pub(crate) fn enter_scope(&mut self) {
        self.state.nested.push(Scope::default());
    }

    pub(crate) fn leave_scope(&mut self) {
        self.state.leave_scope();
    }

    pub(crate) fn enter_branch(&mut self) -> BranchSnapshot<'scenario> {
        let snapshot = BranchSnapshot {
            state: self.snapshot(),
            first_write: self.branch_writes.len(),
        };
        self.branch_scopes.push(self.state.nested.len());
        self.enter_scope();
        snapshot
    }

    pub(crate) fn leave_branch(&mut self, snapshot: BranchSnapshot<'scenario>) -> BranchWrites {
        self.restore(snapshot.state);
        self.branch_scopes
            .truncate(self.branch_scopes.len().saturating_sub(1));
        BranchWrites(self.branch_writes.split_off(snapshot.first_write))
    }

    pub(crate) fn writes_in_branch(&self, snapshot: &BranchSnapshot<'scenario>) -> BranchWrites {
        BranchWrites(
            self.branch_writes
                .iter()
                .skip(snapshot.first_write)
                .cloned()
                .collect(),
        )
    }

    pub(crate) fn join_branch(&mut self, writes: BranchWrites) {
        for write in writes.0 {
            let address = &write.value;
            let scope = match address.scope.checked_sub(1) {
                Some(index) => self.state.nested.get_mut(index),
                None => Some(&mut self.state.root),
            };
            let Some(declaration) = scope
                .and_then(|scope| scope.declarations.get_mut(&address.name))
                .and_then(|declarations| declarations.get_mut(address.declaration))
            else {
                continue;
            };
            // A branch-local assignment is definite within that branch. At its
            // join, only builds that can execute the write lose the old origin.
            declaration.write(&write.gates, &Write::UnknownValue);
            self.record_write(write);
        }
    }

    pub(crate) fn record_branch_writes(&mut self, writes: BranchWrites) {
        for write in writes.0 {
            self.record_write(write);
        }
    }

    fn record_write(&mut self, write: Configured<BindingAddress>) {
        if contains_branch_write(&self.branch_scopes, write.value.scope) {
            self.branch_writes.push(write);
        }
    }

    pub(crate) fn declare(
        &mut self,
        name: &'scenario Ident,
        gates: &[TokenStream],
        local: Local<'scenario>,
    ) {
        let declarations = self
            .state
            .current_scope()
            .declarations
            .entry(name.unraw().to_string())
            .or_default();
        if gates.is_empty() {
            declarations.clear();
        }
        declarations.push(Declaration {
            name,
            gates: gates.to_vec(),
            local: Rc::new(local),
        });
    }

    pub(crate) fn lookup(&self, name: &Ident) -> Vec<Configured<Option<Binding<'scenario>>>> {
        let name = name.unraw().to_string();
        let mut uncovered = Vec::new();
        let mut bindings = Vec::new();
        for scope in self.state.nested.iter().rev().chain([&self.state.root]) {
            let Some(declarations) = scope.declarations.get(&name) else {
                continue;
            };
            for declaration in declarations.iter().rev() {
                bindings.extend(
                    declaration
                        .local
                        .origins()
                        .into_iter()
                        .map(|origin| origin.map(Some).under(&declaration.gates).under(&uncovered)),
                );
                // Only builds that omit this declaration can see an older one.
                let Some(inactive) = unless_configured(&declaration.gates) else {
                    return bindings;
                };
                uncovered.push(inactive);
            }
        }
        bindings.push(Configured {
            value: None,
            gates: uncovered,
        });
        bindings
    }

    pub(crate) fn write(
        &mut self,
        name: &Ident,
        gates: &[TokenStream],
        write: &Write<'_, 'scenario>,
    ) {
        let name = name.unraw().to_string();
        let mut uncovered = gates.to_vec();
        let scopes = self.state.nested.len();
        for (reverse_depth, scope) in self
            .state
            .nested
            .iter_mut()
            .rev()
            .chain([&mut self.state.root])
            .enumerate()
        {
            let depth = scopes - reverse_depth;
            if let Some(declarations) = scope.declarations.get_mut(&name) {
                for (index, declaration) in declarations.iter_mut().enumerate().rev() {
                    declaration.write(&uncovered, write);
                    if contains_branch_write(&self.branch_scopes, depth)
                        && matches!(&*declaration.local, Local::Mutable(_))
                    {
                        self.branch_writes.push(Configured {
                            value: BindingAddress {
                                scope: depth,
                                name: name.clone(),
                                declaration: index,
                            },
                            gates: uncovered.clone(),
                        });
                    }
                    let Some(inactive) = unless_configured(&declaration.gates) else {
                        return;
                    };
                    uncovered.push(inactive);
                }
            }
        }
    }
}

impl<'scenario> Declaration<'scenario> {
    fn write(&mut self, gates: &[TokenStream], write: &Write<'_, 'scenario>) {
        let unknown = [Configured::always(Binding::Other)];
        let sources = match write {
            Write::Assign(sources) => *sources,
            Write::UnknownValue => &unknown,
        };
        let inactive = unless_configured(gates);
        match (Rc::make_mut(&mut self.local), write) {
            (Local::Mutable(origins), Write::Assign(_) | Write::UnknownValue) => {
                match inactive {
                    Some(inactive) => {
                        for origin in origins.iter_mut() {
                            origin.gates.push(inactive.clone());
                        }
                    }
                    None => origins.clear(),
                }
                origins.extend(sources.iter().cloned().map(|source| source.under(gates)));
            }
            (Local::Immutable(local), Write::Assign(_)) => {
                let Some(before_first_write) = local.before_first_write.take() else {
                    return;
                };
                local.origins.extend(
                    sources
                        .iter()
                        .cloned()
                        .map(|source| source.under(&before_first_write).under(gates)),
                );
                if let Some(inactive) = inactive {
                    let mut remaining = before_first_write;
                    remaining.push(inactive);
                    local.before_first_write = Some(remaining);
                }
            }
            (Local::Immutable(_), Write::UnknownValue) => {}
        }
    }
}

fn contains_branch_write(branch_scopes: &[usize], scope: usize) -> bool {
    branch_scopes
        .last()
        .is_some_and(|outer_scope| scope <= *outer_scope)
}

fn unless_configured(gates: &[TokenStream]) -> Option<TokenStream> {
    if gates.is_empty() {
        return None;
    }
    let active = all_conditions(gates);
    Some(quote!(not(#active)))
}
