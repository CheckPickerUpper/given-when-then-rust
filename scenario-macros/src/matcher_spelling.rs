use syn::{BinOp, Expr, Lit, UnOp};

pub(crate) const TO_BE_TRUE: &str = "to_be_true";
pub(crate) const TO_BE_FALSE: &str = "to_be_false";

pub(crate) fn unparenthesized(expression: &Expr) -> &Expr {
    if let Expr::Paren(paren) = expression {
        return unparenthesized(&paren.expr);
    }
    if let Expr::Group(group) = expression {
        return unparenthesized(&group.expr);
    }
    expression
}

#[derive(Clone, Copy)]
pub(crate) enum MethodOperands {
    Receiver(&'static [&'static str]),
    Argument(&'static [&'static str]),
}

#[derive(Clone, Copy)]
pub(crate) enum PredicateProbe {
    Method(MethodOperands),
    IntegerOrdering,
}

#[derive(Clone, Copy)]
pub(crate) enum MatcherCheck {
    Syntax,
    Operands(PredicateProbe),
}

pub(crate) struct MatcherAdvice {
    pub(crate) message: String,
    pub(crate) check: MatcherCheck,
}

#[derive(Clone, Copy, PartialEq)]
enum Literal {
    Zero,
    True,
    False,
}

enum Operator {
    Binary(fn(&BinOp) -> bool),
    IntegerOrdering,
    Not,
}

enum ShorterSpelling {
    Named { yes: &'static str, no: &'static str },
    Negatable(&'static str),
    Advice(&'static str),
    Combination,
}

enum ReplacedForm {
    Literal {
        matcher: &'static str,
        value: Literal,
        reverse: bool,
    },
    Method {
        predicate: &'static str,
        operands: MethodOperands,
        reverse: bool,
    },
    Operator {
        operator: Operator,
        reverse: bool,
    },
}

struct MatcherSpelling {
    shorter: ShorterSpelling,
    replaces: &'static [ReplacedForm],
}

const MATCHER_SPELLINGS: &[MatcherSpelling] = &[
    MatcherSpelling {
        shorter: ShorterSpelling::Named {
            yes: TO_BE_TRUE,
            no: TO_BE_FALSE,
        },
        replaces: &[
            ReplacedForm::Literal {
                matcher: "to_equal",
                value: Literal::True,
                reverse: false,
            },
            ReplacedForm::Literal {
                matcher: "to_equal",
                value: Literal::False,
                reverse: true,
            },
            ReplacedForm::Operator {
                operator: Operator::Not,
                reverse: true,
            },
        ],
    },
    MatcherSpelling {
        shorter: ShorterSpelling::Negatable("to_be_empty"),
        replaces: &[
            ReplacedForm::Literal {
                matcher: "to_have_length",
                value: Literal::Zero,
                reverse: false,
            },
            ReplacedForm::Literal {
                matcher: "to_have_char_count",
                value: Literal::Zero,
                reverse: false,
            },
            ReplacedForm::Method {
                predicate: "is_empty",
                operands: MethodOperands::Receiver(&["EmptyCollection", "EmptyText"]),
                reverse: false,
            },
        ],
    },
    MatcherSpelling {
        shorter: ShorterSpelling::Negatable("to_contain"),
        replaces: &[ReplacedForm::Method {
            predicate: "contains",
            operands: MethodOperands::Argument(&["ContainValue", "ContainBorrowedValue"]),
            reverse: false,
        }],
    },
    MatcherSpelling {
        shorter: ShorterSpelling::Negatable("to_start_with"),
        replaces: &[ReplacedForm::Method {
            predicate: "starts_with",
            operands: MethodOperands::Argument(&["TextPattern"]),
            reverse: false,
        }],
    },
    MatcherSpelling {
        shorter: ShorterSpelling::Negatable("to_end_with"),
        replaces: &[ReplacedForm::Method {
            predicate: "ends_with",
            operands: MethodOperands::Argument(&["TextPattern"]),
            reverse: false,
        }],
    },
    MatcherSpelling {
        shorter: ShorterSpelling::Named {
            yes: "to_be_some",
            no: "to_be_none",
        },
        replaces: &[
            ReplacedForm::Method {
                predicate: "is_some",
                operands: MethodOperands::Receiver(&["OptionValue"]),
                reverse: false,
            },
            ReplacedForm::Method {
                predicate: "is_none",
                operands: MethodOperands::Receiver(&["OptionValue"]),
                reverse: true,
            },
        ],
    },
    MatcherSpelling {
        shorter: ShorterSpelling::Named {
            yes: "to_be_ok",
            no: "to_be_err",
        },
        replaces: &[
            ReplacedForm::Method {
                predicate: "is_ok",
                operands: MethodOperands::Receiver(&["ResultValue"]),
                reverse: false,
            },
            ReplacedForm::Method {
                predicate: "is_err",
                operands: MethodOperands::Receiver(&["ResultValue"]),
                reverse: true,
            },
        ],
    },
    MatcherSpelling {
        shorter: ShorterSpelling::Negatable("to_equal"),
        replaces: &[
            ReplacedForm::Operator {
                operator: Operator::Binary(|operator| matches!(operator, BinOp::Eq(_))),
                reverse: false,
            },
            ReplacedForm::Operator {
                operator: Operator::Binary(|operator| matches!(operator, BinOp::Ne(_))),
                reverse: true,
            },
        ],
    },
    MatcherSpelling {
        shorter: ShorterSpelling::Advice("use to_be_in_range"),
        replaces: &[ReplacedForm::Operator {
            operator: Operator::IntegerOrdering,
            reverse: false,
        }],
    },
    MatcherSpelling {
        shorter: ShorterSpelling::Combination,
        replaces: &[
            ReplacedForm::Operator {
                operator: Operator::Binary(|operator| matches!(operator, BinOp::And(_))),
                reverse: false,
            },
            ReplacedForm::Operator {
                operator: Operator::Binary(|operator| matches!(operator, BinOp::Or(_))),
                reverse: true,
            },
        ],
    },
];

pub(crate) fn advise_matcher(
    matcher: &syn::Ident,
    argument: Option<&Expr>,
    received: &Expr,
    negated: bool,
    expected_failure: bool,
) -> Option<MatcherAdvice> {
    let literal = argument.and_then(literal_value);
    let boolean = boolean_matcher(matcher);
    let predicate = boolean.map(|_| received);
    let method = match (boolean, received) {
        (Some(_), Expr::MethodCall(method)) => Some(method),
        _ => None,
    };
    for spelling in MATCHER_SPELLINGS {
        for form in spelling.replaces {
            if let Some((reverse, check)) = match_form(form, matcher, literal, predicate, method) {
                let affirmed = boolean.unwrap_or(true) ^ negated ^ reverse;
                return Some(MatcherAdvice {
                    message: recommend(&spelling.shorter, affirmed, expected_failure),
                    check,
                });
            }
        }
    }
    None
}

fn match_form(
    form: &ReplacedForm,
    matcher: &syn::Ident,
    literal: Option<Literal>,
    received: Option<&Expr>,
    method: Option<&syn::ExprMethodCall>,
) -> Option<(bool, MatcherCheck)> {
    match form {
        ReplacedForm::Literal {
            matcher: old,
            value,
            reverse,
        } => {
            (matcher == old && literal == Some(*value)).then_some((*reverse, MatcherCheck::Syntax))
        }
        ReplacedForm::Method {
            predicate,
            operands,
            reverse,
        } => {
            let method = method?;
            let arity = match operands {
                MethodOperands::Receiver(_) => 0,
                MethodOperands::Argument(_) => 1,
            };
            (method.method == predicate && method.args.len() == arity).then_some((
                *reverse,
                MatcherCheck::Operands(PredicateProbe::Method(*operands)),
            ))
        }
        ReplacedForm::Operator { operator, reverse } => {
            check_operator(operator, received?).map(|check| (*reverse, check))
        }
    }
}

fn boolean_matcher(matcher: &syn::Ident) -> Option<bool> {
    if matcher == TO_BE_TRUE {
        return Some(true);
    }
    if matcher == TO_BE_FALSE {
        return Some(false);
    }
    None
}

fn literal_value(expression: &Expr) -> Option<Literal> {
    let Expr::Lit(literal) = expression else {
        return None;
    };
    if let Lit::Bool(value) = &literal.lit {
        if value.value {
            return Some(Literal::True);
        }
        return Some(Literal::False);
    }
    let Lit::Int(value) = &literal.lit else {
        return None;
    };
    value
        .base10_parse::<u128>()
        .is_ok_and(|value| value == 0)
        .then_some(Literal::Zero)
}

fn check_operator(operator: &Operator, expression: &Expr) -> Option<MatcherCheck> {
    match operator {
        Operator::Binary(matches) => matches!(
            expression, Expr::Binary(expression) if matches(&expression.op)
        )
        .then_some(MatcherCheck::Syntax),
        Operator::IntegerOrdering => matches!(
            expression,
            Expr::Binary(expression)
                if matches!(expression.op, BinOp::Lt(_) | BinOp::Le(_) | BinOp::Gt(_) | BinOp::Ge(_))
        )
        .then_some(MatcherCheck::Operands(PredicateProbe::IntegerOrdering)),
        Operator::Not => matches!(
            expression, Expr::Unary(expression) if matches!(expression.op, UnOp::Not(_))
        )
        .then_some(MatcherCheck::Syntax),
    }
}

fn recommend(shorter: &ShorterSpelling, affirmed: bool, expected_failure: bool) -> String {
    match (shorter, affirmed) {
        (ShorterSpelling::Named { yes, .. }, true) => format!("use {yes}"),
        (ShorterSpelling::Named { no, .. }, false) => format!("use {no}"),
        (ShorterSpelling::Negatable(matcher), true) => format!("use {matcher}"),
        (ShorterSpelling::Negatable(matcher), false) => format!("use .not().{matcher}"),
        (ShorterSpelling::Advice(message), _) => (*message).to_owned(),
        (ShorterSpelling::Combination, true) if !expected_failure => {
            "write two separate checks".to_owned()
        }
        (ShorterSpelling::Combination, _) => {
            "use to_satisfy with a description of the combined condition".to_owned()
        }
    }
}
