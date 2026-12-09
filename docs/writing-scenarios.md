# Writing scenarios

Put `#[given_when_then::feature("Feature name")]` on an inline `mod` in an integration test file under `tests/` or a `#[cfg(test)]` module. Each `#[feature]` module generates one native `#[test]` function per case, a `scenario_catalog()` function, and an ignored `given_when_then_catalog` test that `cargo given-when-then` runs to read the catalog without executing step bodies.

For a worked example in a small game domain, read the [RPG walkthrough](rpg.md).

## Structure

A `#[feature]` module holds `#[scenario]` functions directly or groups related scenarios inside child inline modules marked with `#[rule("Rule name")]`. You can also place `matcher!(Type);` registrations directly inside a `#[feature]` module to include custom matchers in the report.

Normal Rust items (`use`, `const`, `struct`, `enum`, helper `fn`, `#[cfg(...)]`, and third-party attributes) work directly inside `#[feature]` and `#[rule]` modules.

```rust
#[given_when_then::feature("Checkout")]
mod checkout {
    #[rule("Members receive a 10% discount")]
    mod member_discounts {
        #[scenario(
            behavior = "checkout.member_discount",
            tags = ["payments"],
            "A member gets 10% off a cart"
        )]
        fn member_discount_applies() {
            given!("A member has 10,000 cents in their cart", {
                let subtotal = 10_000_u32;
            });
            when!("The member checks out", {
                let discount = subtotal / 10;
            });
            then!("The discount is 1,000 cents", |check| {
                check.expect(discount).to_equal(1_000);
            });
        }
    }
}
```

If you renamed the `given-when-then` dependency in `Cargo.toml` (for example, `gwt = { package = "given-when-then", version = "0.3.1" }`), pass `crate = path` in the feature attribute:

```rust
#[gwt::feature("Balances", crate = gwt)]
mod balances {
    // ...
}
```

Native test names follow normal Rust module paths:

- A single-case scenario `fn empty_order()` in `mod checkout` generates `checkout::empty_order`.
- A parameterized scenario `fn member_discount_applies(row: &DiscountCase)` inside `mod checkout` and `#[rule]` `mod member_discounts` generates `checkout::member_discounts::member_discount_applies::standard_order` for the `standard_order` row.

## Attribute and signature rules

The macro validates identifiers, attributes, and function signatures at compile time:

- `#[feature("...")]` and `#[rule("...")]` require inline `mod name { ... }` blocks, not external `mod name;` declarations.
- Each `#[feature]` module and each `#[rule]` module must contain at least one `#[scenario]`. A `#[rule]` module cannot contain a nested `#[rule]`, and `matcher!(Type);` must sit directly in the `#[feature]` module.
- `behavior = "<id>"` is required on every `#[scenario]`, must be unique within the `#[feature]` module, and must use dot-separated lower snake case (such as `checkout.member_discount`) with no Rust path keyword segments (`self`, `super`, `crate`).
- `tags = ["<tag>", ...]` is optional inside `#[scenario(...)]`. When present, it must list at least one tag, with every tag unique and written in lower snake case.
- `#[ignore = "<reason>"]` on a scenario function keeps the steps compiled and ignores each generated native test with that reason. The reason string must not be blank. The report lists the case as **Not run** with the reason.
- `todo` inside `#[scenario(...)]` declares a planned scenario on an empty function (`fn name() {}`). The report lists it as **To do**. A `todo` scenario cannot take parameters, cannot be `async`, and cannot combine with `#[ignore = "..."]`.
- A `#[scenario]` function cannot carry `#[test]`, cannot be `const`, `unsafe`, `extern`, generic, or variadic, cannot declare a return type, and cannot be named `given_when_then_catalog`.
- Outer `#[cfg(...)]` attributes on `#[rule]`, `#[scenario]`, or `matcher!(...)` gate both the generated tests and the catalog entries. Other outer attributes on a `#[scenario]` function are forwarded onto each generated `#[test]`.

```rust
#[given_when_then::feature("Checkout")]
mod checkout {
    #[scenario(
        behavior = "checkout.store_credit",
        tags = ["payments"],
        "A member pays with store credit"
    )]
    #[ignore = "Waiting on the store credit API"]
    fn store_credit() {
        given!("A member with 500 cents of store credit", {
            let credit = 500_u32;
        });
        when!("The member applies store credit", {
            let applied = credit;
        });
        then!("The receipt applies 500 cents", |check| {
            check.expect(applied).to_equal(500);
        });
    }

    #[scenario(
        behavior = "checkout.gift_card",
        tags = ["payments"],
        todo,
        "A member splits payment across two gift cards"
    )]
    fn gift_card() {}
}
```

## Examples tables

To run one scenario across named, typed input rows, take a single parameter by shared reference (`fn name(row: &Case)`) and put `examples! { key => value, ... }` as the first statement of the function. The macro generates one native `#[test]` per row under a module named after the function.

```rust
#[given_when_then::feature("Checkout")]
mod checkout {
    use serde::Serialize;

    #[derive(Serialize)]
    struct DiscountCase {
        subtotal_cents: u32,
        expected_discount_cents: u32,
    }

    #[scenario(
        behavior = "checkout.member_discount",
        "A member gets 10% off"
    )]
    fn member_discount(row: &DiscountCase) {
        examples! {
            standard_order => DiscountCase { subtotal_cents: 10_000, expected_discount_cents: 1_000 },
            small_order => DiscountCase { subtotal_cents: 250, expected_discount_cents: 25 },
        }
        given!("A member adds items worth <subtotal_cents> cents", {
            let subtotal = row.subtotal_cents;
        });
        when!("The member checks out", {
            let discount = subtotal / 10;
        });
        then!("The discount is <expected_discount_cents> cents", |check| {
            check.expect(discount).to_equal(row.expected_discount_cents);
        });
    }
}
```

Requirements for `examples!`:

- The scenario parameter must be a plain identifier taking a shared reference (`row: &Case`), with no explicit lifetime, `mut`, or destructuring pattern.
- Every row key must be unique, written in lower snake case, and not `self`, `super`, `crate`, `Self`, or `given_when_then_catalog`.
- Row expressions must evaluate in a `const` context because both the generated tests and the catalog read the same constants.
- The row type must implement `serde::Serialize`.
- Step sentences can interpolate struct fields with `<field>`, where each referenced field implements `std::fmt::Display`.
- Placeholder names start with a lowercase ASCII letter or underscore and continue with lowercase ASCII letters, digits, or underscores. Angle brackets that do not match that pattern (such as `credit < 0` or `<not-a-field>`) and literal `{}` braces stay literal text.
- Raw identifiers drop the `r#` prefix in placeholders: write `<type>` for a field named `r#type`, even if `#[serde(rename = "...")]` renames the serialized field.
- Referring to a missing field or using `<field>` in a scenario without `examples!` fails at compile time.

## Steps

Every written scenario has three phases in order: `given!`, `when!`, and `then!`. Add extra steps to any phase with `and!` or `but!`. Local Rust items (such as a `struct`, `enum`, or `const`) can appear before `given!` inside the scenario function.

Bindings created with `let` in `given!` and `when!` (and their `and!` or `but!` steps) remain in scope for every later step in the same scenario.

In the `Then` phase, `then!` and every `and!` or `but!` that follows it take a `|check| { ... }` closure parameter. Call `check.expect(value)` on that parameter to run assertions; see [Matchers](matchers.md) for the full matcher API and `.failing()` expected failures.

```rust
given!("A cart with two items", {
    let mut items = vec!["book", "mug"];
});
and!("A discount code is attached", {
    let code = Some("SAVE10");
});
when!("The customer removes the mug", {
    items.retain(|item| *item != "mug");
});
then!("Only the book remains", |check| {
    check.expect(&items).to_equal(&["book"]);
});
but!("The discount code is still attached", |check| {
    check.expect(code).to_be_some();
});
```

## Async scenarios

To use `.await` inside scenario steps, enable the `tokio` feature on `given-when-then`:

```toml
[dev-dependencies]
given-when-then = { version = "0.3.1", features = ["tokio"] }
```

Mark the scenario function with standard Rust `async fn`:

```rust
#[given_when_then::feature("Accounts")]
mod accounts {
    #[scenario(
        behavior = "accounts.membership",
        tags = ["async_io"],
        "A new account receives a member ID"
    )]
    async fn membership() {
        given!("A pending account request", {
            let request = std::future::ready(42_u64);
        });
        when!("The account opens", {
            let member_id = request.await;
        });
        then!("It has the assigned member ID", |check| {
            check.expect(member_id).to_equal(42);
        });
    }
}
```

Each `async fn` scenario runs on a single-threaded Tokio runtime (`tokio::runtime::Builder::new_current_thread`) with I/O and timers enabled (`enable_io` and `enable_time`). Directly awaited async helpers share the active step tracker on the test thread. Compiling an `async fn` scenario without the `tokio` feature produces a compile-time error.
