//! Strict pool messages on the real chain.
//!
//! The pool's `ExecuteMsg` rejects fields it does not define, so a misspelt
//! optional field fails the transaction instead of being dropped silently.
//!
//! 1. The rejection happens on chain, before any funds move.
//! 2. Every message the factory forwards to a pool on the admin's behalf is
//!    still accepted. The factory serializes those from private types of its
//!    own, and its code is already stored on chain, so this is the
//!    end-to-end proof that the stored factory and the pool agree on the
//!    wire. (`creator-pool/src/testing/msg_wire_tests.rs` pins the same
//!    shapes at unit level.)

mod common;

use common::*;
use cosmwasm_std::{Coin, Uint128};
use creator_pool::msg::{CommitStatus, QueryMsg as PoolQueryMsg};
use factory::msg::ExecuteMsg as FactoryExecuteMsg;
use factory::pool_struct::{PoolConfigUpdate, RecoveryType};
use osmosis_test_tube::{Account, Bank, Gamm, Module, OsmosisTestApp, SigningAccount, Wasm};
use pool_factory_interfaces::IsPausedResponse;
use serde_json::json;

/// Prod factory admin timelock (`ADMIN_TIMELOCK_SECONDS`): 48 hours.
const TIMELOCK_SECONDS: u64 = 172_800;

/// One factory, one fresh (pre-threshold) pool.
/// Returns `(app, admin, alice, factory_addr, pool_addr, registry_pool_id)`.
fn setup() -> (
    OsmosisTestApp,
    SigningAccount,
    SigningAccount,
    String,
    String,
    u64,
) {
    let app = OsmosisTestApp::new();
    let admin = app
        .init_account(&coins_sorted(vec![
            Coin::new(1_000_000_000_000_000u128, UOSMO),
            Coin::new(1_000_000_000_000u128, UUSDC),
        ]))
        .unwrap();
    let creator = app
        .init_account(&[Coin::new(1_000_000_000_000u128, UOSMO)])
        .unwrap();
    let alice = app
        .init_account(&[Coin::new(1_000_000_000_000u128, UOSMO)])
        .unwrap();

    let pricing_pool_id = Gamm::new(&app)
        .create_basic_pool(
            &coins_sorted(vec![
                Coin::new(1_000_000_000u128, UOSMO),
                Coin::new(1_000_000_000u128, UUSDC),
            ]),
            &admin,
        )
        .unwrap()
        .data
        .pool_id;
    app.increase_time(700);

    let (factory_addr, pool_addr, pool_id) = {
        let wasm = Wasm::new(&app);
        let (factory_code_id, pool_code_id) = store_factory_and_pool(&wasm, &admin);
        let factory_addr = instantiate_factory(
            &wasm,
            factory_code_id,
            &factory_init(
                &admin.address(),
                pricing_pool_id,
                pool_code_id,
                Coin::new(GAMM_CREATE_FEE, UOSMO),
            ),
            &admin,
        );
        let (pool_addr, _denom, pool_id) =
            create_creator_pool(&wasm, &factory_addr, &creator, "STRICT");
        (factory_addr, pool_addr, pool_id)
    };
    (app, admin, alice, factory_addr, pool_addr, pool_id)
}

fn raised(wasm: &Wasm<OsmosisTestApp>, pool_addr: &str) -> Uint128 {
    let status: CommitStatus = wasm
        .query(pool_addr, &PoolQueryMsg::IsFullyCommited {})
        .unwrap();
    match status {
        CommitStatus::InProgress { raised, .. } => raised,
        CommitStatus::FullyCommitted => panic!("pool unexpectedly crossed its threshold"),
    }
}

fn is_paused(wasm: &Wasm<OsmosisTestApp>, pool_addr: &str) -> bool {
    let resp: IsPausedResponse = wasm.query(pool_addr, &PoolQueryMsg::IsPaused {}).unwrap();
    resp.paused
}

/// A parse failure and a refusal by the pool's own logic are different
/// things; the forwards below must never fail for the first reason.
fn assert_not_a_parse_error(err: &str) {
    assert!(
        !err.contains("unknown field") && !err.contains("Error parsing"),
        "the pool could not parse a message the factory sent: {err}"
    );
}

#[test]
fn pool_rejects_unknown_and_misspelt_fields_before_funds_move() {
    let (app, _admin, alice, _factory_addr, pool_addr, _pool_id) = setup();
    let wasm = Wasm::new(&app);
    let bank = Bank::new(&app);

    let amount = 1_000_000_000u128;
    let funds = [Coin::new(amount, UOSMO)];
    let asset = json!({ "info": { "bluechip": { "denom": UOSMO } }, "amount": amount.to_string() });
    let pool_before = balance(&bank, &pool_addr, UOSMO);

    // The case this guards against: a deadline spelled wrong. It used to be
    // accepted and the commit ran with no deadline at all.
    let err = wasm
        .execute(
            &pool_addr,
            &json!({ "commit": { "asset": asset, "transaction_deadlin": "1" } }),
            &funds,
            &alice,
        )
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("unknown field") && err.contains("transaction_deadlin"),
        "a misspelt field must be refused by name, got: {err}"
    );
    assert_eq!(
        balance(&bank, &pool_addr, UOSMO),
        pool_before,
        "a refused commit must not move funds"
    );
    assert!(raised(&wasm, &pool_addr).is_zero());

    // Same rule on every kind of message, with or without funds attached.
    let with_funds: &[Coin] = &funds;
    let cases = [
        (
            json!({ "commit": { "asset": asset, "max_contribution": "1" } }),
            "max_contribution",
            with_funds,
        ),
        (
            json!({ "simple_swap": { "offer_asset": asset, "belief_price": "1", "max_spred": "0.01" } }),
            "max_spred",
            with_funds,
        ),
        (
            json!({ "claim_failed_distribution": { "recipent": alice.address() } }),
            "recipent",
            &[],
        ),
        (
            json!({ "withdraw_commit": { "unexpected": 1 } }),
            "unexpected",
            &[],
        ),
        (
            json!({ "continue_distribution": { "unexpected": 1 } }),
            "unexpected",
            &[],
        ),
    ];
    for (msg, field, attached) in cases {
        let err = wasm
            .execute(&pool_addr, &msg, attached, &alice)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("unknown field") && err.contains(field),
            "{msg} must be refused for `{field}`, got: {err}"
        );
    }
    assert_eq!(balance(&bank, &pool_addr, UOSMO), pool_before);

    // Spelled correctly, the same commit goes through as raw JSON, exactly
    // as a front end sends it...
    wasm.execute(
        &pool_addr,
        &json!({ "commit": {
            "asset": asset,
            "transaction_deadline": null,
            "belief_price": null,
            "max_spread": null
        } }),
        &funds,
        &alice,
    )
    .expect("a well-formed commit is accepted");
    assert_eq!(raised(&wasm, &pool_addr), Uint128::new(amount));

    // ...and optional fields may still be left out altogether.
    app.increase_time(60);
    wasm.execute(
        &pool_addr,
        &json!({ "commit": { "asset": asset } }),
        &funds,
        &alice,
    )
    .expect("optional fields may be omitted");
    assert_eq!(raised(&wasm, &pool_addr), Uint128::new(2 * amount));
}

#[test]
fn factory_admin_forwards_reach_the_strict_pool() {
    let (app, admin, alice, factory_addr, pool_addr, pool_id) = setup();
    let wasm = Wasm::new(&app);

    // ---- Pause / Unpause ------------------------------------------------
    wasm.execute(
        &factory_addr,
        &FactoryExecuteMsg::PausePool { pool_id },
        &[],
        &admin,
    )
    .expect("PausePool is forwarded and accepted");
    assert!(is_paused(&wasm, &pool_addr));
    wasm.execute(
        &factory_addr,
        &FactoryExecuteMsg::UnpausePool { pool_id },
        &[],
        &admin,
    )
    .expect("UnpausePool is forwarded and accepted");
    assert!(!is_paused(&wasm, &pool_addr));

    // ---- Recovery -------------------------------------------------------
    // Nothing is stuck on a healthy pool, so the pool refuses — with its own
    // error, which proves the message was parsed and dispatched.
    for recovery_type in [
        RecoveryType::StuckThreshold,
        RecoveryType::StuckDistribution,
        RecoveryType::StuckReentrancyGuard,
        RecoveryType::Both,
    ] {
        let err = wasm
            .execute(
                &factory_addr,
                &FactoryExecuteMsg::RecoverPoolStuckStates {
                    pool_id,
                    recovery_type: recovery_type.clone(),
                },
                &[],
                &admin,
            )
            .unwrap_err()
            .to_string();
        assert_not_a_parse_error(&err);
        if matches!(
            recovery_type,
            RecoveryType::StuckReentrancyGuard | RecoveryType::Both
        ) {
            assert!(
                err.contains("No distribution or threshold locks"),
                "expected the pool's NothingToRecover, got: {err}"
            );
        }
    }

    // ---- Emergency withdraw before the threshold --------------------------
    let err = wasm
        .execute(
            &factory_addr,
            &FactoryExecuteMsg::EmergencyWithdrawPool { pool_id },
            &[],
            &admin,
        )
        .unwrap_err()
        .to_string();
    assert_not_a_parse_error(&err);
    assert!(
        err.contains("would be stranded"),
        "expected the pool's pre-threshold refusal, got: {err}"
    );

    // ---- Per-pool config update (48h timelock) ---------------------------
    let new_floor = 2_000_000_000u128; // 2,000 OSMO
    wasm.execute(
        &factory_addr,
        &FactoryExecuteMsg::ProposePoolConfigUpdate {
            pool_id,
            pool_config: PoolConfigUpdate {
                lp_fee: None,
                min_commit_interval: Some(30),
                min_commit_native_pre_threshold: Some(Uint128::new(new_floor)),
                min_commit_native_post_threshold: None,
            },
        },
        &[],
        &admin,
    )
    .unwrap();
    app.increase_time(TIMELOCK_SECONDS + 1);
    wasm.execute(
        &factory_addr,
        &FactoryExecuteMsg::ExecutePoolConfigUpdate { pool_id },
        &[],
        &admin,
    )
    .expect("UpdateConfigFromFactory is forwarded and accepted");
    // The pool applied it: a commit under the new floor is refused.
    let err = wasm
        .execute(
            &pool_addr,
            &commit_msg(1_000_000_000, None),
            &[Coin::new(1_000_000_000u128, UOSMO)],
            &alice,
        )
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("Commit too small"),
        "the pool must enforce the updated minimum commit, got: {err}"
    );

    // ---- Emergency withdraw + cancel, after the threshold ----------------
    wasm.execute(
        &pool_addr,
        &commit_msg(26_000_000_000, None),
        &[Coin::new(26_000_000_000u128, UOSMO)],
        &alice,
    )
    .expect("crossing commit");
    wasm.execute(
        &factory_addr,
        &FactoryExecuteMsg::EmergencyWithdrawPool { pool_id },
        &[],
        &admin,
    )
    .expect("EmergencyWithdrawPool (phase 1) is forwarded and accepted");
    assert!(
        is_paused(&wasm, &pool_addr),
        "arming a withdraw pauses the pool"
    );
    wasm.execute(
        &factory_addr,
        &FactoryExecuteMsg::CancelEmergencyWithdrawPool { pool_id },
        &[],
        &admin,
    )
    .expect("CancelEmergencyWithdrawPool is forwarded and accepted");
    assert!(!is_paused(&wasm, &pool_addr));
}
