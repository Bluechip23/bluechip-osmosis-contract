//! Wire-format tests for `ExecuteMsg`.
//!
//! `ExecuteMsg` rejects unknown fields (`deny_unknown_fields`), so a
//! misspelt optional field fails the transaction instead of being dropped
//! without a trace. That is only safe if every contract that sends
//! messages to a pool emits nothing but the declared fields. The factory
//! and the router are stored on chain and cannot change, so this module
//! takes the messages their real handlers produce and checks the pool
//! still parses every one of them.

use cosmwasm_std::testing::{message_info, mock_dependencies, mock_env};
use cosmwasm_std::{
    from_json, to_json_binary, Addr, Binary, CosmosMsg, Decimal, Response, Timestamp, Uint128,
    WasmMsg,
};

use crate::asset::{TokenInfo, TokenType};
use crate::msg::{ExecuteMsg, PoolConfigUpdate};
use crate::state::RecoveryType;

const DENOM: &str = "uosmo";

fn parse(json: &str) -> Result<ExecuteMsg, String> {
    from_json::<ExecuteMsg>(json.as_bytes()).map_err(|e| e.to_string())
}

/// Asserts `json` is refused BECAUSE of `field` (not for some other reason,
/// which would let a regression in the rule hide behind a malformed fixture).
fn assert_unknown_field(json: &str, field: &str) {
    let err = match parse(json) {
        Ok(msg) => panic!("must be rejected, but parsed as {msg:?}: {json}"),
        Err(e) => e,
    };
    assert!(
        err.contains("unknown field") && err.contains(field),
        "expected an unknown-field error naming `{field}` for {json}, got: {err}"
    );
}

/// Exhaustive on purpose (no wildcard arm): adding a variant to
/// `ExecuteMsg` fails to compile here until the tables below cover it.
fn variant(msg: &ExecuteMsg) -> &'static str {
    match msg {
        ExecuteMsg::SimpleSwap { .. } => "simple_swap",
        ExecuteMsg::UpdateConfigFromFactory { .. } => "update_config_from_factory",
        ExecuteMsg::RecoverStuckStates { .. } => "recover_stuck_states",
        ExecuteMsg::ContinueDistribution {} => "continue_distribution",
        ExecuteMsg::Pause {} => "pause",
        ExecuteMsg::Unpause {} => "unpause",
        ExecuteMsg::EmergencyWithdraw {} => "emergency_withdraw",
        ExecuteMsg::Commit { .. } => "commit",
        ExecuteMsg::ClaimCreatorExcessLiquidity { .. } => "claim_creator_excess_liquidity",
        ExecuteMsg::RetryFactoryNotify {} => "retry_factory_notify",
        ExecuteMsg::CancelEmergencyWithdraw {} => "cancel_emergency_withdraw",
        ExecuteMsg::SelfRecoverDistribution {} => "self_recover_distribution",
        ExecuteMsg::ClaimFailedDistribution { .. } => "claim_failed_distribution",
        ExecuteMsg::WithdrawCommit {} => "withdraw_commit",
    }
}
const VARIANT_COUNT: usize = 14;

const ASSET: &str = r#"{"info":{"bluechip":{"denom":"uosmo"}},"amount":"115000000"}"#;

/// One well-formed body per variant, written the way clients send them
/// (README, `docs/FRONTEND_MIGRATION.md`, `scripts/`, the keeper).
fn valid_bodies() -> Vec<(&'static str, String)> {
    vec![
        (
            "simple_swap",
            format!(
                r#""offer_asset":{ASSET},"belief_price":"1.5","max_spread":"0.05","to":null,"transaction_deadline":null"#
            ),
        ),
        (
            "update_config_from_factory",
            r#""update":{"lp_fee":null,"min_commit_interval":13}"#.to_string(),
        ),
        (
            "recover_stuck_states",
            r#""recovery_type":"stuck_distribution""#.to_string(),
        ),
        ("continue_distribution", String::new()),
        ("pause", String::new()),
        ("unpause", String::new()),
        ("emergency_withdraw", String::new()),
        (
            "commit",
            format!(
                r#""asset":{ASSET},"transaction_deadline":null,"belief_price":null,"max_spread":null"#
            ),
        ),
        (
            "claim_creator_excess_liquidity",
            r#""transaction_deadline":null"#.to_string(),
        ),
        ("retry_factory_notify", String::new()),
        ("cancel_emergency_withdraw", String::new()),
        ("self_recover_distribution", String::new()),
        (
            "claim_failed_distribution",
            r#""recipient":null"#.to_string(),
        ),
        ("withdraw_commit", String::new()),
    ]
}

fn wrap(name: &str, body: &str) -> String {
    format!(r#"{{"{name}":{{{body}}}}}"#)
}

fn with_extra_field(name: &str, body: &str) -> String {
    if body.is_empty() {
        format!(r#"{{"{name}":{{"unexpected":1}}}}"#)
    } else {
        format!(r#"{{"{name}":{{{body},"unexpected":1}}}}"#)
    }
}

#[test]
fn every_variant_parses_in_its_documented_shape() {
    let mut seen = std::collections::BTreeSet::new();
    for (name, body) in valid_bodies() {
        let json = wrap(name, &body);
        let msg = parse(&json).unwrap_or_else(|e| panic!("{json} must parse: {e}"));
        assert_eq!(variant(&msg), name, "{json} parsed as the wrong variant");
        seen.insert(name);
    }
    assert_eq!(
        seen.len(),
        VARIANT_COUNT,
        "valid_bodies() must cover every ExecuteMsg variant exactly once"
    );
}

#[test]
fn every_variant_rejects_an_unknown_field() {
    let bodies = valid_bodies();
    assert_eq!(bodies.len(), VARIANT_COUNT);
    for (name, body) in bodies {
        assert_unknown_field(&with_extra_field(name, &body), "unexpected");
    }
}

/// The reason the rule exists: a typo in an optional safety field used to
/// be accepted, and the commit or swap ran without the protection the
/// caller thought they had asked for.
#[test]
fn misspelt_optional_fields_are_rejected() {
    // Commit
    assert_unknown_field(
        &format!(r#"{{"commit":{{"asset":{ASSET},"transaction_deadlin":"1700000000000000000"}}}}"#),
        "transaction_deadlin",
    );
    assert_unknown_field(
        &format!(r#"{{"commit":{{"asset":{ASSET},"max_spred":"0.01"}}}}"#),
        "max_spred",
    );
    assert_unknown_field(
        &format!(r#"{{"commit":{{"asset":{ASSET},"beleif_price":"1.2"}}}}"#),
        "beleif_price",
    );
    // A field this version does not have. A front end that sends a newer
    // optional field to an older pool gets an error, not a silent no-op.
    assert_unknown_field(
        &format!(r#"{{"commit":{{"asset":{ASSET},"max_contribution":"1000000"}}}}"#),
        "max_contribution",
    );

    // SimpleSwap
    for typo in [
        r#""transaction_deadlin":"1700000000000000000""#,
        r#""max_spred":"0.01""#,
        r#""recipient":"osmo1someone""#,
        r#""allow_high_max_spred":true"#,
    ] {
        let field = typo.split('"').nth(1).unwrap();
        assert_unknown_field(
            &format!(r#"{{"simple_swap":{{"offer_asset":{ASSET},"belief_price":"1.5",{typo}}}}}"#),
            field,
        );
    }

    // Claims
    assert_unknown_field(
        r#"{"claim_failed_distribution":{"recipent":"osmo1someone"}}"#,
        "recipent",
    );
    assert_unknown_field(
        r#"{"claim_failed_distribution":{"to":"osmo1someone"}}"#,
        "to",
    );
    assert_unknown_field(
        r#"{"claim_creator_excess_liquidity":{"transaction_deadlin":"1700000000000000000"}}"#,
        "transaction_deadlin",
    );
}

/// Strictness must not make optional fields mandatory: clients may still
/// leave them out entirely.
#[test]
fn optional_fields_may_still_be_omitted() {
    let commit = parse(&format!(r#"{{"commit":{{"asset":{ASSET}}}}}"#)).unwrap();
    assert_eq!(
        commit,
        ExecuteMsg::Commit {
            asset: TokenInfo {
                info: TokenType::Native {
                    denom: DENOM.to_string(),
                },
                amount: Uint128::new(115_000_000),
            },
            transaction_deadline: None,
            belief_price: None,
            max_spread: None,
        }
    );

    let swap = parse(&format!(r#"{{"simple_swap":{{"offer_asset":{ASSET}}}}}"#)).unwrap();
    assert!(matches!(
        swap,
        ExecuteMsg::SimpleSwap {
            belief_price: None,
            max_spread: None,
            allow_high_max_spread: None,
            to: None,
            transaction_deadline: None,
            ..
        }
    ));

    assert_eq!(
        parse(r#"{"claim_creator_excess_liquidity":{}}"#).unwrap(),
        ExecuteMsg::ClaimCreatorExcessLiquidity {
            transaction_deadline: None
        }
    );
    assert_eq!(
        parse(r#"{"claim_failed_distribution":{}}"#).unwrap(),
        ExecuteMsg::ClaimFailedDistribution { recipient: None }
    );
}

#[test]
fn fully_populated_messages_keep_every_field() {
    let swap = parse(&format!(
        r#"{{"simple_swap":{{"offer_asset":{ASSET},"belief_price":"1.5","max_spread":"0.05",
            "allow_high_max_spread":true,"to":"osmo1recipient",
            "transaction_deadline":"1700000000000000000"}}}}"#
    ))
    .unwrap();
    assert_eq!(
        swap,
        ExecuteMsg::SimpleSwap {
            offer_asset: TokenInfo {
                info: TokenType::Native {
                    denom: DENOM.to_string(),
                },
                amount: Uint128::new(115_000_000),
            },
            belief_price: Some(Decimal::percent(150)),
            max_spread: Some(Decimal::percent(5)),
            allow_high_max_spread: Some(true),
            to: Some("osmo1recipient".to_string()),
            transaction_deadline: Some(Timestamp::from_nanos(1_700_000_000_000_000_000)),
        }
    );
}

/// An unknown message name was already an error; keep it that way.
#[test]
fn unknown_message_name_is_rejected() {
    let err = parse(r#"{"no_such_message":{}}"#).unwrap_err();
    assert!(err.contains("unknown variant"), "{err}");
}

// ---------------------------------------------------------------------------
// Senders that are already stored on chain
// ---------------------------------------------------------------------------

/// The router builds its pool swap from this shared type
/// (`router::execution::build_pool_swap_msg`). It carries no
/// `allow_high_max_spread`; the pool must default it.
#[test]
fn router_swap_message_is_accepted() {
    let offer = TokenInfo {
        info: TokenType::Native {
            denom: DENOM.to_string(),
        },
        amount: Uint128::new(42),
    };
    let from_router = pool_factory_interfaces::routing::PoolSwapExecuteMsg::SimpleSwap {
        offer_asset: offer.clone(),
        belief_price: None,
        max_spread: None,
        to: Some("osmo1recipient".to_string()),
        transaction_deadline: None,
    };
    let parsed: ExecuteMsg = from_json(to_json_binary(&from_router).unwrap()).unwrap();
    assert_eq!(
        parsed,
        ExecuteMsg::SimpleSwap {
            offer_asset: offer,
            belief_price: None,
            max_spread: None,
            allow_high_max_spread: None,
            to: Some("osmo1recipient".to_string()),
            transaction_deadline: None,
        }
    );
}

const POOL_ID: u64 = 7;

/// A factory with one registered pool, enough for its admin handlers to
/// run. Built from the same JSON shape `deploy_osmosis.sh` instantiates
/// with, so no factory field has to be spelled out here.
fn factory_with_one_pool() -> (
    cosmwasm_std::OwnedDeps<
        cosmwasm_std::testing::MockStorage,
        cosmwasm_std::testing::MockApi,
        cosmwasm_std::testing::MockQuerier,
    >,
    Addr,
    Addr,
) {
    let mut deps = mock_dependencies();
    let admin = deps.api.addr_make("factory_admin");
    let pool = deps.api.addr_make("creator_pool");
    let config: factory::state::FactoryInstantiate = from_json(
        format!(
            r#"{{
                "factory_admin_address": "{admin}",
                "bluechip_wallet_address": "{admin}",
                "bluechip_denom": "uosmo",
                "fee_quote_denom": "uusdc",
                "pricing_pool_id": 1,
                "commit_threshold_limit_native": "500000000000",
                "commit_fee_bluechip": "0.01",
                "commit_fee_creator": "0.05",
                "max_bluechip_lock_per_pool": "500000000000",
                "creator_excess_liquidity_lock_days": 7,
                "pool_creation_fee": "1000000",
                "gamm_pool_creation_fee": {{"denom": "uusdc", "amount": "20000000"}},
                "emergency_withdraw_delay_seconds": 86400,
                "cw20_token_contract_id": 1,
                "cw721_nft_contract_id": 2,
                "create_pool_wasm_contract_id": 3
            }}"#
        )
        .as_bytes(),
    )
    .unwrap();
    factory::state::FACTORYINSTANTIATEINFO
        .save(deps.as_mut().storage, &config)
        .unwrap();
    factory::state::POOLS_BY_ID
        .save(
            deps.as_mut().storage,
            POOL_ID,
            &factory::pool_struct::PoolDetails {
                pool_id: POOL_ID,
                pool_token_info: [
                    TokenType::Native {
                        denom: DENOM.to_string(),
                    },
                    TokenType::CreatorToken {
                        denom: format!("factory/{pool}/TOKEN"),
                    },
                ],
                creator_pool_addr: pool.clone(),
            },
        )
        .unwrap();
    (deps, admin, pool)
}

/// The single message a factory admin handler forwards to the pool.
fn forwarded(res: Response, pool: &Addr) -> Binary {
    assert_eq!(
        res.messages.len(),
        1,
        "expected exactly one forwarded message"
    );
    match &res.messages[0].msg {
        CosmosMsg::Wasm(WasmMsg::Execute {
            contract_addr,
            msg,
            funds,
        }) => {
            assert_eq!(contract_addr, pool.as_str());
            assert!(funds.is_empty());
            msg.clone()
        }
        other => panic!("expected a WasmMsg::Execute to the pool, got {other:?}"),
    }
}

/// Runs the REAL factory handlers and feeds what they emit to the pool's
/// parser. The factory serializes these from private enums of its own, so
/// this is the only place the two definitions meet before a chain does.
#[test]
fn factory_admin_forwards_are_accepted() {
    use factory::msg::ExecuteMsg as FactoryMsg;

    let (mut deps, admin, pool) = factory_with_one_pool();
    let info = message_info(&admin, &[]);
    let mut run = |msg: FactoryMsg| -> ExecuteMsg {
        let res = factory::execute::execute(deps.as_mut(), mock_env(), info.clone(), msg).unwrap();
        let bin = forwarded(res, &pool);
        from_json(&bin).unwrap_or_else(|e| {
            panic!(
                "pool rejects what the factory sends ({}): {e}",
                String::from_utf8_lossy(bin.as_slice())
            )
        })
    };

    assert_eq!(
        run(FactoryMsg::PausePool { pool_id: POOL_ID }),
        ExecuteMsg::Pause {}
    );
    assert_eq!(
        run(FactoryMsg::UnpausePool { pool_id: POOL_ID }),
        ExecuteMsg::Unpause {}
    );
    assert_eq!(
        run(FactoryMsg::EmergencyWithdrawPool { pool_id: POOL_ID }),
        ExecuteMsg::EmergencyWithdraw {}
    );
    assert_eq!(
        run(FactoryMsg::CancelEmergencyWithdrawPool { pool_id: POOL_ID }),
        ExecuteMsg::CancelEmergencyWithdraw {}
    );

    use factory::pool_struct::RecoveryType as FactoryRecovery;
    for (theirs, ours) in [
        (
            FactoryRecovery::StuckThreshold,
            RecoveryType::StuckThreshold,
        ),
        (
            FactoryRecovery::StuckDistribution,
            RecoveryType::StuckDistribution,
        ),
        (
            FactoryRecovery::StuckReentrancyGuard,
            RecoveryType::StuckReentrancyGuard,
        ),
        (FactoryRecovery::Both, RecoveryType::Both),
    ] {
        assert_eq!(
            run(FactoryMsg::RecoverPoolStuckStates {
                pool_id: POOL_ID,
                recovery_type: theirs,
            }),
            ExecuteMsg::RecoverStuckStates {
                recovery_type: ours
            }
        );
    }
}

/// Same check for the timelocked per-pool config update, the one factory
/// forward that carries a payload with optional fields.
#[test]
fn factory_pool_config_update_is_accepted() {
    use factory::msg::ExecuteMsg as FactoryMsg;

    let (mut deps, admin, pool) = factory_with_one_pool();
    let info = message_info(&admin, &[]);
    let mut env = mock_env();

    factory::execute::execute(
        deps.as_mut(),
        env.clone(),
        info.clone(),
        FactoryMsg::ProposePoolConfigUpdate {
            pool_id: POOL_ID,
            pool_config: factory::pool_struct::PoolConfigUpdate {
                lp_fee: Some(Decimal::permille(5)),
                min_commit_interval: Some(30),
                min_commit_native_pre_threshold: None,
                min_commit_native_post_threshold: Some(Uint128::new(5_000_000)),
            },
        },
    )
    .unwrap();

    env.block.time = env
        .block
        .time
        .plus_seconds(factory::state::ADMIN_TIMELOCK_SECONDS + 1);
    let res = factory::execute::execute(
        deps.as_mut(),
        env,
        info,
        FactoryMsg::ExecutePoolConfigUpdate { pool_id: POOL_ID },
    )
    .unwrap();

    let parsed: ExecuteMsg = from_json(forwarded(res, &pool)).unwrap();
    assert_eq!(
        parsed,
        ExecuteMsg::UpdateConfigFromFactory {
            update: PoolConfigUpdate {
                lp_fee: Some(Decimal::permille(5)),
                min_commit_interval: Some(30),
                min_commit_native_pre_threshold: None,
                min_commit_native_post_threshold: Some(Uint128::new(5_000_000)),
            },
        }
    );
}
