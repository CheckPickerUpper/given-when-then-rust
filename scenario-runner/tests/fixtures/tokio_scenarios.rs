use std::net::Ipv4Addr;
use std::rc::Rc;
use std::time::Duration;

use gwt::{expect, scenarios};
use tokio::{net::TcpListener, task::yield_now, time::timeout};

async fn check_balance(balance: u32) {
    yield_now().await;
    expect(balance).to_equal(75);
}

#[derive(serde::Serialize)]
struct Account {
    balance: u32,
}

scenarios! {
    feature!("Account balances", {
        scenario!(behavior = "balance.lookup", async, "A listener serves the account balance", {
            examples!(account: Account, { checking => Account { balance: 75 } });
            given!("A checking account with <balance> cents", {
                let balance = Rc::new(account.balance);
                yield_now().await;
            });
            and!("A listener bound to the local interface", {
                let listener = timeout(Duration::from_secs(5), TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))
                    .await.expect("Binding completes").expect("The local listener binds");
            });
            when!("The service reads the balance", { let served = *balance; });
            then!("The service returns the balance", |check| { expect(served).to_equal(75); });
            but!("The listener is private to this machine", |check| {
                yield_now().await;
                assert!(listener.local_addr().expect("The listener has an address").ip().is_loopback());
            });
        });

        scenario!(behavior = "balance.cache", async, "The cache agrees with the ledger", {
            given!("A checking account", {});
            when!("The cache returns the balance", { let balance = 50; });
            then!("The cache returns a positive balance", |check| { assert!(balance > 0); });
            but!("The cached balance matches the ledger", |check| { check_balance(balance).await; });
        });

        scenario!(behavior = "balance.bonus", async, "A bonus appears in the balance", {
            given!("An account awaiting a bonus", {});
            when!("The service returns the balance", { let bonus = 0; });
            then!("The balance includes the bonus", |check| { yield_now().await; check.expect(bonus).failing().to_equal(25); });
        });

        scenario!(behavior = "balance.interest", async, "Interest appears in the balance", {
            given!("An account that earned interest", {});
            when!("The service returns the balance", { let interest = 25; });
            then!("The balance includes interest", |check| { yield_now().await; check.expect(interest).failing().to_equal(25); });
        });
    });
}
