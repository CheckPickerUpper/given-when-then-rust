#[given_when_then::feature("RPG combat")]
mod rpg_combat {
    #[rule("Potions cannot heal past maximum HP")]
    mod potion_cap {
        use serde::Serialize;

        const MAX_HP: u32 = 100;
        const POTION_HP: u32 = 20;

        #[derive(Serialize)]
        struct HealingCase {
            starting_hp: u32,
            expected_hp: u32,
        }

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

        #[scenario(
            behavior = "combat.legacy_cap",
            tags = ["healing"],
            "The legacy potion should respect maximum HP"
        )]
        fn legacy_cap() {
            given!("A hero has 90 HP", {
                let starting_hp = 90;
            });
            when!("The hero drinks a legacy potion", {
                let healed = starting_hp + POTION_HP;
            });
            then!("The hero has 100 HP", |check| {
                check.expect(healed).failing().to_equal(MAX_HP);
            });
        }
    }

    #[scenario(behavior = "combat.chest_loot", "The hero collects the chest's loot")]
    fn chest_loot() {
        given!("A chest holds a key, two coins and a potion", {
            let mut loot = vec!["coin", "potion", "coin"];
            let key = "key";
        });
        when!("The hero opens the chest", {
            loot.push(key);
        });
        then!("The hero receives a key", |check| {
            check.expect(&loot).to_contain(key);
        });
        and!(
            "The chest gives exactly its listed loot in any order",
            |check| {
                check
                    .expect(loot)
                    .to_have_same_items_as(["key", "coin", "coin", "potion"]);
            }
        );
    }

    #[scenario(behavior = "combat.sword_damage", "A sword hit deals 8 to 12 damage")]
    fn sword_damage() {
        given!("The sword rolls 10 damage", {
            let roll = 10_u32;
        });
        when!("The hero hits the training dummy", {
            let damage = roll;
        });
        then!("The damage is between 8 and 12", |check| {
            check.expect(damage).to_be_in_range(8..=12);
        });
    }

    #[scenario(behavior = "combat.spell_cost", "Fireball needs five mana")]
    fn spell_cost() {
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum SpellError {
            OutOfMana,
        }

        given!("The hero has three mana", {
            let mana = 3_u32;
        });
        when!("The hero casts Fireball", {
            let cast = mana.checked_sub(5).ok_or(SpellError::OutOfMana);
        });
        then!("Fireball fails", |check| {
            check.expect(cast).to_be_err();
        });
        and!("The reason is OutOfMana", |check| {
            check.expect(cast).to_equal(Err(SpellError::OutOfMana));
        });
    }
}
