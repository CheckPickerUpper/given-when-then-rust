# Why use Given When Then?

When an AI agent says its tests passed, find out what those tests would catch.
Suppose you ask it to test a potion that restores 20 HP. It writes:

```rust
assert_eq!(30 + 20, 50);
```

That test still passes if the potion in the game heals zero. It does its own
addition and never calls the potion code.

## Read the promise before reading the code

> - **Given** a hero has 30 HP
> - **When** the hero drinks a healing potion
> - **Then** the hero has 50 HP

You can decide whether that is the behavior you want before reading how the
hero is set up. Then inspect **When**. In a game that calls `drink_potion`,
the test should call that same function:

```rust
let hp = drink_potion(30);
check.expect(hp).to_equal(50);
```

The report gives you the steps and the result in one place. The code tells you
whether **When** called the potion and where **Then** got its expected value.
Read both when you review a test from an agent.

## Ask for a failing run, then a passing run

Ask the agent to change the potion to heal 10 HP and run the same test. It
should fail in **Then** with **Expected 50** and **Received 40**. If the test
still passes, it has missed the bug you asked it to catch.

![The real potion report marks Then as failed and shows expected 50 and received 40.](../assets/rpg-healing-failure.png)

Restore the potion and run the test again. Ask the agent for the command and
both results so you can repeat the check.

Follow the [RPG walkthrough](rpg.md#see-a-regression-in-the-report) to try
both runs.
