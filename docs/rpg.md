# RPG combat in Rust

Run the [example scenarios](../tests/rpg_scenarios.rs) from the repository root.

```sh
cargo test -p given-when-then --test rpg_scenarios
```

## Write the scenario

`#[given_when_then::feature("RPG combat")]` marks the `mod` that groups the game's behavior. `#[rule("...")]` marks a child `mod` for scenarios about the HP cap, keeping `MAX_HP`, `POTION_HP`, and `HealingCase` next to the scenarios that use them. Mark each scenario function with `#[scenario(behavior = "...", "Sentence")]` and a stable dotted `behavior` ID, such as `combat.potion_healing`. Take the row by shared reference (`fn potion_healing(row: &HealingCase)`) and put `examples! { ... }` as the first statement to generate a native test per named row. Write `<starting_hp>` in a step to show that row's HP in the report.

The healing scenario uses two rows. The injured hero starts at 30 HP and expects 50. The nearly full hero starts at 95 HP and expects 100. Both run the same steps.

`given!` prepares the hero, `when!` drinks the potion, and `then!` checks the result. An `and!` or `but!` uses the form of the step it follows. In the chest scenario, **And** checks the exact loot after **Then** checks the key. In the healing scenario, **But** adds the 100 HP cap.

Put `tags = ["healing"]` inside `#[scenario(...)]` to filter cases by tag, `#[ignore = "Waiting for the spell engine"]` on the function to keep a written case out of the current run, and `todo` inside `#[scenario(...)]` on an empty function to list a behavior you still need to write. For asynchronous game code, enable the `tokio` feature and write `async fn`.

```rust
#[scenario(
    behavior = "combat.potion_healing",
    tags = ["healing"],
    "A potion restores up to 20 HP"
)]
fn potion_healing(row: &HealingCase) {
    examples! {
        injured => HealingCase { starting_hp: 30, expected_hp: 50 },
        near_full => HealingCase { starting_hp: 95, expected_hp: 100 },
    }
    given!("A hero has <starting_hp> HP", {
        let starting_hp = row.starting_hp;
    });
    when!("The hero drinks a healing potion", {
        let healed = (starting_hp + POTION_HP).min(MAX_HP);
    });
    then!("The hero has <expected_hp> HP", |check| {
        check.expect(healed).to_equal(row.expected_hp);
    });
    but!("The hero never exceeds 100 HP", |check| {
        check.expect(healed).to_be_in_range(..=MAX_HP);
    });
}
```

## Keep a known bug visible

The legacy potion takes a hero from 90 to 110 HP. The rule still expects 100.
Mark that one comparison in **Then** so the report shows **Not yet proven**
and the run can pass.

```rust
check.expect(healed).failing().to_equal(MAX_HP);
```

When the legacy potion caps HP at 100, the marked check becomes an
**Unexpected pass** and fails the run. Remove the marker once the fix is in.

## See a regression in the report

Follow the [install steps](../README.md#install) for the report command.
In `tests/rpg_scenarios.rs`, change the regular potion calculation from `(starting_hp + POTION_HP).min(MAX_HP)` to `(starting_hp + 10).min(MAX_HP)`.
Run the command below and open the printed `report.html` path.

```sh
cargo given-when-then test --test rpg_scenarios
```

Under **Problems**, open **Injured**. The **Then** step shows **Expected 50**
and **Received 40**. Restore the original calculation to make the example pass.

![RPG report showing the Injured case failing in Then, with expected 50 and received 40.](../assets/rpg-healing-failure.png)

## Choose a matcher

The calls below start with `check.expect(value)` inside **Then**, **And**, or **But**. Use `given_when_then::expect(value)` for an ordinary assertion outside those steps.

| What you need to check | Example |
| --- | --- |
| Exact HP, or the exact error variant | `check.expect(hp).to_equal(50)` or `check.expect(cast).to_equal(Err(SpellError::OutOfMana))` |
| A damage roll must be in an integer range | `check.expect(damage).to_be_in_range(8..=12)` · use `8..` or `..=12` for one bound |
| A float may differ by a set tolerance | `check.expect(speed).to_approx(3.0, 0.01)` |
| A status flag should be true or false | `check.expect(poisoned).to_be_true()` or `check.expect(poisoned).to_be_false()` |
| Inventory is empty, or has a given number of entries | `check.expect(loot).to_be_empty()` or `check.expect(loot).to_have_length(4)` |
| Loot must include a key | `check.expect(loot).to_contain("key")` |
| Loot has the exact items and quantities, in any order | `check.expect(loot).to_have_same_items_as(["key", "coin", "coin", "potion"])` |
| An equipped item is present or absent | `check.expect(equipped).to_be_some()` or `check.expect(equipped).to_be_none()` |
| Casting succeeds or returns any error | `check.expect(cast).to_be_ok()` or `check.expect(cast).to_be_err()` |
| Quest text begins or ends with specific words | `check.expect(title).to_start_with("Quest:")` or `check.expect(title).to_end_with("complete")` |
| A hero name has three Unicode characters | `check.expect(name).to_have_char_count(3)` |
| A JSON save includes specified fields | `check.expect(save).to_match_json_subset(serde_json::json!({"hp": 50}))` |
| A deliberately invalid action should panic | `check.expect(|| load_corrupt_save()).to_panic()` |
| A one-off check needs a sentence of its own | `check.expect(turn).to_satisfy("at least one ally is still standing", Turn::has_living_ally)` |

Use the named opposite for state checks, such as `to_be_none()`. Where the matcher supports `.not()`, write `check.expect(loot).not().to_contain("cursed relic")`.

When several scenarios use the same game rule, give it a name and its own expected and received values. For example, implement [`Matcher` and `DescribeMatcher`](../src/matchers/mod.rs) for a `CanEquip` check, register `matcher!(CanEquip);` inside the `#[feature]` module, and call `check.expect(hero).to(CanEquip(item))`. The report's **Matchers** section lists its name, explanation, and example.
