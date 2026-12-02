use crate::asset::{TokenInfo, TokenType};
use crate::contract::{execute, instantiate};
use crate::msg::CommitFeeInfo;
use crate::msg::{ExecuteMsg, PoolConfigUpdate, PoolInstantiateMsg};
use crate::state::{ThresholdPayoutAmounts, POOL_PAUSED, POOL_SPECS};
use cosmwasm_std::testing::{message_info, mock_dependencies, mock_env, MockApi};
use cosmwasm_std::{
    to_json_binary, Addr, Binary, Coin, ContractResult, Decimal, SystemError, SystemResult,
    Uint128, WasmQuery,
};

/// Install a wasm-mock that answers the factory's
/// `EmergencyWithdrawDelaySeconds {}` query. `execute_emergency_withdraw_initiate`
/// reads the delay at runtime via `query_wasm_smart` so admin can tune
/// it without re-instantiating pools; tests that trigger emergency
/// withdraw must mock that response or the synchronous query errors
/// with `Querier system error: No such contract: factory_addr`.
///
/// Returns the standard 24h delay so tests can assert
/// `effective_after == now + 86400`.
fn install_factory_emergency_delay_mock(
    deps: &mut cosmwasm_std::OwnedDeps<
        cosmwasm_std::testing::MockStorage,
        MockApi,
        cosmwasm_std::testing::MockQuerier,
    >,
    factory_addr: &str,
) {
    let factory_addr_owned = factory_addr.to_string();
    deps.querier.update_wasm(move |query| match query {
        WasmQuery::Smart { contract_addr, .. } if contract_addr == &factory_addr_owned => {
            let resp = pool_factory_interfaces::EmergencyWithdrawDelayResponse {
                delay_seconds: 86_400,
            };
            SystemResult::Ok(ContractResult::Ok(to_json_binary(&resp).unwrap()))
        }
        _ => SystemResult::Err(SystemError::InvalidRequest {
            error: "unmocked wasm query".to_string(),
            request: Binary::default(),
        }),
    });
}

fn mock_instantiate_msg() -> PoolInstantiateMsg {
    // The creator token is now a native TokenFactory denom. The index-1
    // `CreatorToken` slot is a placeholder whose denom the pool ignores —
    // it recomputes `factory/{pool_addr}/{subdenom}` at instantiate. Supply
    // a realistic factory-style placeholder denom.
    // Supply the fixed threshold_payout shape
    // `validate_pool_threshold_payments` accepts (creator=325B,
    // bluechip=25B, pool=350B, commit=500B, total=1.2T).
    let threshold_payout = to_json_binary(&ThresholdPayoutAmounts {
        creator_reward_amount: Uint128::new(325_000_000_000),
        bluechip_reward_amount: Uint128::new(25_000_000_000),
        pool_seed_amount: Uint128::new(350_000_000_000),
        commit_return_amount: Uint128::new(500_000_000_000),
    })
    .unwrap();
    PoolInstantiateMsg {
        pool_id: 1,
        pool_token_info: [
            TokenType::Native {
                denom: "ublue".to_string(),
            },
            TokenType::CreatorToken {
                denom: "factory/creator_pool/ucreator".to_string(),
            },
        ],
        used_factory_addr: Addr::unchecked("factory_addr"),
        threshold_payout: Some(threshold_payout),
        commit_fee_info: CommitFeeInfo {
            bluechip_wallet_address: Addr::unchecked("bluechip_wallet"),
            creator_wallet_address: Addr::unchecked("creator_wallet"),
            commit_fee_bluechip: Decimal::percent(1),
            commit_fee_creator: Decimal::percent(1),
        },
        commit_threshold_limit_native: Uint128::new(1000),
        subdenom: "ucreator".to_string(),
        token_name: "Creator Token".to_string(),
        token_symbol: "UCREATOR".to_string(),
        token_decimals: 6,
        max_bluechip_lock_per_pool: Uint128::new(10000),
        creator_excess_liquidity_lock_days: 7,
        gamm_pool_creation_fee_amount: Uint128::zero(),
    }
}

#[test]
fn test_pause_unpause() {
    let mut deps = mock_dependencies();
    let msg = mock_instantiate_msg();
    let info = message_info(&Addr::unchecked("factory_addr"), &[]);
    instantiate(deps.as_mut(), mock_env(), info.clone(), msg).unwrap();
    // Simulate post-threshold state so swap/emergency flows are exercisable.
    crate::state::IS_THRESHOLD_HIT
        .save(&mut deps.storage, &true)
        .unwrap();

    // Verify initial state (not paused)
    let is_paused = POOL_PAUSED.load(&deps.storage).unwrap_or(false);
    assert!(!is_paused);

    // Call Pause from factory
    let pause_msg = ExecuteMsg::Pause {};
    execute(deps.as_mut(), mock_env(), info.clone(), pause_msg).unwrap();

    let is_paused = POOL_PAUSED.load(&deps.storage).unwrap();
    assert!(is_paused);

    // Try to swap (should fail)
    let swap_msg = ExecuteMsg::SimpleSwap {
        offer_asset: TokenInfo {
            info: TokenType::Native {
                denom: "ublue".to_string(),
            },
            amount: Uint128::new(100),
        },
        belief_price: Some(Decimal::percent(200)),
        max_spread: None,
        allow_high_max_spread: None,
        to: None,
        transaction_deadline: None,
    };
    let user_info = message_info(&Addr::unchecked("user"), &[Coin::new(100u128, "ublue")]);
    let res = execute(deps.as_mut(), mock_env(), user_info.clone(), swap_msg);

    match res {
        Err(e) => {
            let debug_err = format!("{:?}", e);
            assert!(debug_err.contains("PoolPausedLowLiquidity"));
        }
        Ok(_) => panic!("Swap should have failed"),
    }

    // Call Unpause from factory
    let unpause_msg = ExecuteMsg::Unpause {};
    execute(deps.as_mut(), mock_env(), info.clone(), unpause_msg).unwrap();

    let is_paused = POOL_PAUSED.load(&deps.storage).unwrap();
    assert!(!is_paused);
}

#[test]
fn test_claim_failed_distribution_rejected_when_paused() {
    // A paused pool must reject the distribution-recovery mint path
    // (`ClaimFailedDistribution`), matching the pause gate that
    // `ContinueDistribution` already enforces.
    let mut deps = mock_dependencies();
    let msg = mock_instantiate_msg();
    let info = message_info(&Addr::unchecked("factory_addr"), &[]);
    instantiate(deps.as_mut(), mock_env(), info, msg).unwrap();

    // Seed a claimable failed-mint entry so, absent the pause, the claim
    // would proceed — isolating the pause as the sole cause of rejection.
    crate::state::FAILED_MINTS
        .save(
            &mut deps.storage,
            &Addr::unchecked("claimant"),
            &Uint128::new(1_000),
        )
        .unwrap();

    // Paused ⇒ rejected with the pause error.
    POOL_PAUSED.save(&mut deps.storage, &true).unwrap();
    let claimant = message_info(&Addr::unchecked("claimant"), &[]);
    let err = execute(
        deps.as_mut(),
        mock_env(),
        claimant.clone(),
        ExecuteMsg::ClaimFailedDistribution { recipient: None },
    )
    .unwrap_err();
    match err {
        crate::error::ContractError::PoolPausedLowLiquidity {} => {}
        other => panic!("expected PoolPausedLowLiquidity, got {:?}", other),
    }

    // Unpausing lets the same claim proceed (dispatches the mint SubMsg),
    // proving the pause was the sole blocker.
    POOL_PAUSED.save(&mut deps.storage, &false).unwrap();
    let res = execute(
        deps.as_mut(),
        mock_env(),
        claimant,
        ExecuteMsg::ClaimFailedDistribution { recipient: None },
    )
    .unwrap();
    assert_eq!(
        res.messages.len(),
        1,
        "unpaused claim dispatches exactly one mint SubMsg"
    );
}

#[test]
fn test_emergency_withdraw() {
    let mut deps = mock_dependencies();
    let msg = mock_instantiate_msg();
    let info = message_info(&Addr::unchecked("factory_addr"), &[]);
    let base_env = mock_env();
    instantiate(deps.as_mut(), base_env.clone(), info.clone(), msg).unwrap();
    // Simulate post-threshold state (see mock_instantiate_msg's comment).
    crate::state::IS_THRESHOLD_HIT
        .save(&mut deps.storage, &true)
        .unwrap();
    // execute_emergency_withdraw_initiate queries the factory at runtime
    // for the (admin-tunable) delay; install the mock before triggering it.
    install_factory_emergency_delay_mock(&mut deps, "factory_addr");

    let initiate_res = execute(
        deps.as_mut(),
        base_env.clone(),
        info.clone(),
        ExecuteMsg::EmergencyWithdraw {},
    )
    .unwrap();

    let action = initiate_res
        .attributes
        .iter()
        .find(|a| a.key == "action")
        .unwrap();
    assert_eq!(action.value, "emergency_withdraw_initiated");

    // Pool should be paused immediately on initiation.
    assert!(POOL_PAUSED.load(&deps.storage).unwrap());

    // Calling again before timelock should fail.
    let early_err = execute(
        deps.as_mut(),
        base_env.clone(),
        info.clone(),
        ExecuteMsg::EmergencyWithdraw {},
    )
    .unwrap_err();
    assert!(format!("{}", early_err).contains("timelock not yet elapsed"));

    let mut env_after = base_env.clone();
    env_after.block.time = env_after.block.time.plus_seconds(86_401); // 24 h + 1 s

    let exec_res = execute(
        deps.as_mut(),
        env_after,
        info.clone(),
        ExecuteMsg::EmergencyWithdraw {},
    )
    .unwrap();

    let action = exec_res
        .attributes
        .iter()
        .find(|a| a.key == "action")
        .unwrap();
    assert_eq!(action.value, "emergency_withdraw");

    // Phase-2 drain sweeps the pool's held `gamm/pool/{id}` LP shares to
    // the bluechip wallet. This test never set POOL_ID and holds no LP
    // shares, so the sweep is zero on both sides and no messages are
    // emitted.
    let amount0 = exec_res
        .attributes
        .iter()
        .find(|a| a.key == "amount0")
        .unwrap();
    assert_eq!(amount0.value, "0");

    let amount1 = exec_res
        .attributes
        .iter()
        .find(|a| a.key == "amount1")
        .unwrap();
    assert_eq!(amount1.value, "0");

    // No transfer messages — no LP shares to sweep.
    assert_eq!(exec_res.messages.len(), 0);

    // Pool is permanently drained.
    assert!(pool_core::state::EMERGENCY_DRAINED
        .load(&deps.storage)
        .unwrap());
}

#[test]
fn test_cancel_emergency_withdraw() {
    let mut deps = mock_dependencies();
    let msg = mock_instantiate_msg();
    let info = message_info(&Addr::unchecked("factory_addr"), &[]);
    instantiate(deps.as_mut(), mock_env(), info.clone(), msg).unwrap();
    // Simulate post-threshold state so swap/emergency flows are exercisable.
    crate::state::IS_THRESHOLD_HIT
        .save(&mut deps.storage, &true)
        .unwrap();
    // execute_emergency_withdraw_initiate queries the factory at runtime
    // for the (admin-tunable) delay; install the mock before triggering it.
    install_factory_emergency_delay_mock(&mut deps, "factory_addr");

    // Phase 1: initiate
    execute(
        deps.as_mut(),
        mock_env(),
        info.clone(),
        ExecuteMsg::EmergencyWithdraw {},
    )
    .unwrap();
    assert!(POOL_PAUSED.load(&deps.storage).unwrap());

    // Cancel — pool should be unpaused and no drain occurs.
    let cancel_res = execute(
        deps.as_mut(),
        mock_env(),
        info.clone(),
        ExecuteMsg::CancelEmergencyWithdraw {},
    )
    .unwrap();

    let action = cancel_res
        .attributes
        .iter()
        .find(|a| a.key == "action")
        .unwrap();
    assert_eq!(action.value, "emergency_withdraw_cancelled");

    // Pool unpaused.
    assert!(!POOL_PAUSED.load(&deps.storage).unwrap());
}

#[test]
fn test_cancel_emergency_withdraw_keeps_a_prior_admin_pause() {
    let mut deps = mock_dependencies();
    let msg = mock_instantiate_msg();
    let info = message_info(&Addr::unchecked("factory_addr"), &[]);
    instantiate(deps.as_mut(), mock_env(), info.clone(), msg).unwrap();
    crate::state::IS_THRESHOLD_HIT
        .save(&mut deps.storage, &true)
        .unwrap();
    install_factory_emergency_delay_mock(&mut deps, "factory_addr");

    // The pool is admin-paused for its own reason BEFORE the withdraw.
    execute(
        deps.as_mut(),
        mock_env(),
        info.clone(),
        ExecuteMsg::Pause {},
    )
    .unwrap();
    execute(
        deps.as_mut(),
        mock_env(),
        info.clone(),
        ExecuteMsg::EmergencyWithdraw {},
    )
    .unwrap();

    // Cancelling the withdraw must not lift that earlier pause.
    execute(
        deps.as_mut(),
        mock_env(),
        info.clone(),
        ExecuteMsg::CancelEmergencyWithdraw {},
    )
    .unwrap();
    assert!(POOL_PAUSED.load(&deps.storage).unwrap());
    assert!(pool_core::state::PENDING_EMERGENCY_WITHDRAW
        .may_load(&deps.storage)
        .unwrap()
        .is_none());

    // Only an explicit Unpause reopens the pool.
    execute(deps.as_mut(), mock_env(), info, ExecuteMsg::Unpause {}).unwrap();
    assert!(!POOL_PAUSED.load(&deps.storage).unwrap());
}

#[test]
fn test_armed_emergency_withdraw_blocks_unpause_expires_and_is_queryable() {
    use crate::msg::{EmergencyWithdrawStatusResponse, QueryMsg};
    use cosmwasm_std::from_json;

    let mut deps = mock_dependencies();
    let msg = mock_instantiate_msg();
    let info = message_info(&Addr::unchecked("factory_addr"), &[]);
    let env = mock_env();
    instantiate(deps.as_mut(), env.clone(), info.clone(), msg).unwrap();
    crate::state::IS_THRESHOLD_HIT
        .save(&mut deps.storage, &true)
        .unwrap();
    install_factory_emergency_delay_mock(&mut deps, "factory_addr");

    let status = |deps: &cosmwasm_std::OwnedDeps<_, _, _>| -> EmergencyWithdrawStatusResponse {
        from_json(
            crate::query::query(
                deps.as_ref(),
                mock_env(),
                QueryMsg::EmergencyWithdrawStatus {},
            )
            .unwrap(),
        )
        .unwrap()
    };
    assert!(status(&deps).pending_effective_after.is_none());

    execute(
        deps.as_mut(),
        env.clone(),
        info.clone(),
        ExecuteMsg::EmergencyWithdraw {},
    )
    .unwrap();

    // The armed withdraw is visible, with its executable-from and expiry times.
    let st = status(&deps);
    let effective_after = st.pending_effective_after.expect("armed");
    let expires_at = st.pending_expires_at.expect("armed");
    assert_eq!(
        expires_at,
        effective_after.plus_seconds(pool_core::state::EMERGENCY_WITHDRAW_EXECUTION_WINDOW_SECONDS)
    );
    assert!(!st.drained);

    // Unpause cannot reopen a pool with a drain armed.
    let err = execute(
        deps.as_mut(),
        env.clone(),
        info.clone(),
        ExecuteMsg::Unpause {},
    )
    .unwrap_err();
    assert!(matches!(
        err,
        crate::error::ContractError::EmergencyWithdrawPending {}
    ));
    assert!(POOL_PAUSED.load(&deps.storage).unwrap());

    // Past the execution window the armed withdraw can no longer drain.
    let mut late = env.clone();
    late.block.time = expires_at.plus_seconds(1);
    let err = execute(
        deps.as_mut(),
        late.clone(),
        info.clone(),
        ExecuteMsg::EmergencyWithdraw {},
    )
    .unwrap_err();
    assert!(matches!(
        err,
        crate::error::ContractError::EmergencyWithdrawExpired { .. }
    ));
    assert!(!status(&deps).drained);

    // Cancel + re-initiate restarts the notice period; draining inside the
    // new window works, and the drained pool can never be unpaused.
    execute(
        deps.as_mut(),
        late.clone(),
        info.clone(),
        ExecuteMsg::CancelEmergencyWithdraw {},
    )
    .unwrap();
    execute(
        deps.as_mut(),
        late.clone(),
        info.clone(),
        ExecuteMsg::EmergencyWithdraw {},
    )
    .unwrap();
    let mut drain_env = late.clone();
    drain_env.block.time = status(&deps).pending_effective_after.unwrap();
    execute(
        deps.as_mut(),
        drain_env.clone(),
        info.clone(),
        ExecuteMsg::EmergencyWithdraw {},
    )
    .unwrap();
    assert!(status(&deps).drained);
    let err = execute(deps.as_mut(), drain_env, info, ExecuteMsg::Unpause {}).unwrap_err();
    assert!(matches!(
        err,
        crate::error::ContractError::EmergencyDrained {}
    ));
}

#[test]
fn test_pre_seed_drain_sweeps_the_held_foreign_fee_coin() {
    // Drained between crossing and pool creation: the creation-fee coin
    // bought at crossing (a foreign denom on osmosis-1) will never be
    // spent, and the core drain only sweeps the pool's own two denoms. It
    // must go to the drain recipient rather than be stranded.
    use crate::state::{PendingPoolSeed, PENDING_POOL_SEED};
    const USDC: &str = "uusdc";

    let mut deps = mock_dependencies();
    let msg = mock_instantiate_msg();
    let info = message_info(&Addr::unchecked("factory_addr"), &[]);
    let mut env = mock_env();
    instantiate(deps.as_mut(), env.clone(), info.clone(), msg).unwrap();
    crate::state::IS_THRESHOLD_HIT
        .save(&mut deps.storage, &true)
        .unwrap();
    install_factory_emergency_delay_mock(&mut deps, "factory_addr");
    PENDING_POOL_SEED
        .save(
            &mut deps.storage,
            &PendingPoolSeed {
                seed_osmo: Uint128::new(1_000),
                seed_creator: Uint128::new(1_000),
                fee_coin_held: Some(Coin::new(20_000_000u128, USDC)),
                fee_from_seed: Uint128::zero(),
            },
        )
        .unwrap();
    deps.querier.bank.update_balance(
        env.contract.address.clone(),
        vec![Coin::new(20_000_000u128, USDC)],
    );

    execute(
        deps.as_mut(),
        env.clone(),
        info.clone(),
        ExecuteMsg::EmergencyWithdraw {},
    )
    .unwrap();
    env.block.time = pool_core::state::PENDING_EMERGENCY_WITHDRAW
        .load(&deps.storage)
        .unwrap();
    let res = execute(deps.as_mut(), env, info, ExecuteMsg::EmergencyWithdraw {}).unwrap();

    let recipient = pool_core::state::EMERGENCY_WITHDRAWAL
        .load(&deps.storage)
        .unwrap()
        .recipient;
    let swept = res.messages.iter().any(|m| {
        matches!(
            &m.msg,
            cosmwasm_std::CosmosMsg::Bank(cosmwasm_std::BankMsg::Send { to_address, amount })
                if to_address == recipient.as_str()
                    && amount == &vec![Coin::new(20_000_000u128, USDC)]
        )
    });
    assert!(
        swept,
        "held fee coin must be sent to the drain recipient: {:?}",
        res.messages
    );
}

#[test]
fn test_update_config_all() {
    let mut deps = mock_dependencies();
    let msg = mock_instantiate_msg();
    let info = message_info(&Addr::unchecked("factory_addr"), &[]);
    instantiate(deps.as_mut(), mock_env(), info.clone(), msg).unwrap();
    // Simulate post-threshold state so swap/emergency flows are exercisable.
    crate::state::IS_THRESHOLD_HIT
        .save(&mut deps.storage, &true)
        .unwrap();

    let update = PoolConfigUpdate {
        lp_fee: Some(Decimal::percent(5)), // was 0.3%
        min_commit_interval: Some(60),     // was something else
        ..Default::default()
    };

    let exec_msg = ExecuteMsg::UpdateConfigFromFactory { update };
    execute(deps.as_mut(), mock_env(), info.clone(), exec_msg).unwrap();

    // Verify updates
    let specs = POOL_SPECS.load(&deps.storage).unwrap();
    assert_eq!(specs.lp_fee, Decimal::percent(5));
    assert_eq!(specs.min_commit_interval, 60);
}

#[test]
fn test_unauthorized_admin_actions() {
    let mut deps = mock_dependencies();
    let msg = mock_instantiate_msg();
    let info = message_info(&Addr::unchecked("factory_addr"), &[]);
    instantiate(deps.as_mut(), mock_env(), info.clone(), msg).unwrap();
    // Simulate post-threshold state so swap/emergency flows are exercisable.
    crate::state::IS_THRESHOLD_HIT
        .save(&mut deps.storage, &true)
        .unwrap();

    let hacker = message_info(&Addr::unchecked("hacker"), &[]);

    let err = execute(
        deps.as_mut(),
        mock_env(),
        hacker.clone(),
        ExecuteMsg::Pause {},
    )
    .unwrap_err();
    assert!(format!("{:?}", err).contains("Unauthorized"));

    // Emergency Withdraw
    let err = execute(
        deps.as_mut(),
        mock_env(),
        hacker.clone(),
        ExecuteMsg::EmergencyWithdraw {},
    )
    .unwrap_err();
    assert!(format!("{:?}", err).contains("Unauthorized"));

    // Update Config
    let update = PoolConfigUpdate {
        lp_fee: Some(Decimal::percent(100)),
        min_commit_interval: None,
        ..Default::default()
    };
    let err = execute(
        deps.as_mut(),
        mock_env(),
        hacker.clone(),
        ExecuteMsg::UpdateConfigFromFactory { update },
    )
    .unwrap_err();
    assert!(format!("{:?}", err).contains("Unauthorized"));
}

// ─────────────────────────────────────────────────────────────────────
// Instantiate-time pair validation
//
// Defense-in-depth: the factory pre-validates pool_token_info via
// `validate_pool_token_info` before issuing the instantiate; the pool's
// own `instantiate` re-checks the same invariants so a directly-issued
// instantiate (bypassing the factory) can't produce a malformed pool.
// These tests exercise that second layer.
// ─────────────────────────────────────────────────────────────────────

#[test]
fn instantiate_rejects_doubling_assets() {
    // Both legs set to the bluechip Native side. The pool
    // OVERWRITES index 1 with the CreatorToken denom it derives from
    // `subdenom`, so a `DoublingAssets` (index0 == index1) shape is
    // structurally unreachable — a Native at index 1 is instead
    // rejected earlier by the pair-shape guard. Either way the malformed
    // pair is refused.
    let mut msg = mock_instantiate_msg();
    msg.pool_token_info[1] = msg.pool_token_info[0].clone();
    let mut deps = mock_dependencies();
    let info = message_info(&Addr::unchecked("factory_addr"), &[]);
    let err = instantiate(deps.as_mut(), mock_env(), info, msg).unwrap_err();
    let s = format!("{:?}", err);
    assert!(
        s.contains("CreatorToken placeholder") || s.contains("DoublingAssets"),
        "expected malformed-pair rejection, got: {:?}",
        err
    );
}

#[test]
fn instantiate_rejects_reversed_pair() {
    // Index 0 must be Bluechip(Native) and index 1 must be CreatorToken.
    // Swap them and the pool should reject — the threshold/swap math
    // hard-codes reserve0=bluechip, reserve1=creator-token.
    let mut msg = mock_instantiate_msg();
    msg.pool_token_info.swap(0, 1);
    let mut deps = mock_dependencies();
    let info = message_info(&Addr::unchecked("factory_addr"), &[]);
    let err = instantiate(deps.as_mut(), mock_env(), info, msg).unwrap_err();
    let s = format!("{:?}", err);
    assert!(
        s.contains("pool_token_info must be") || s.contains("order matters"),
        "expected reversed-pair rejection, got: {:?}",
        err
    );
}

#[test]
fn instantiate_rejects_two_native_legs() {
    // Two Native legs (no CreatorToken) → must be rejected at the
    // `match (...)` arm in instantiate even though both are valid
    // TokenTypes individually.
    let mut msg = mock_instantiate_msg();
    msg.pool_token_info[1] = TokenType::Native {
        denom: "uatom".to_string(),
    };
    let mut deps = mock_dependencies();
    let info = message_info(&Addr::unchecked("factory_addr"), &[]);
    let err = instantiate(deps.as_mut(), mock_env(), info, msg).unwrap_err();
    let s = format!("{:?}", err);
    assert!(
        s.contains("pool_token_info must be") || s.contains("order matters"),
        "expected pair-shape rejection, got: {:?}",
        err
    );
}

#[test]
fn instantiate_rejects_empty_bluechip_denom() {
    let mut msg = mock_instantiate_msg();
    msg.pool_token_info[0] = TokenType::Native {
        denom: "   ".to_string(),
    };
    let mut deps = mock_dependencies();
    let info = message_info(&Addr::unchecked("factory_addr"), &[]);
    let err = instantiate(deps.as_mut(), mock_env(), info, msg).unwrap_err();
    let s = format!("{:?}", err);
    // The bluechip index-0 empty-denom guard now fires in `instantiate`
    // before the shared `TokenType::check`, emitting the bluechip-specific
    // "Bluechip denom must be non-empty" message.
    assert!(
        s.contains("Bluechip denom must be non-empty")
            || s.contains("Native denom must be non-empty"),
        "expected empty-denom rejection, got: {:?}",
        err
    );
}

#[test]
fn instantiate_rejects_creator_token_addr_mismatch() {
    // TODO(phase1-migration): the original assertion checked that
    // `CreatorToken.contract_addr` equalled the separate `token_address`
    // field — a CW20-era guard that no longer exists. The pool now
    // recomputes `factory/{pool_addr}/{subdenom}` and ignores the
    // placeholder denom, so there is no addr-mismatch path to reject.
    // Repurposed to the nearest surviving instantiate guard: an empty
    // `subdenom` is rejected so a buggy factory can't create a pool with a
    // malformed creator denom.
    let mut msg = mock_instantiate_msg();
    msg.subdenom = "   ".to_string();
    let mut deps = mock_dependencies();
    let info = message_info(&Addr::unchecked("factory_addr"), &[]);
    let err = instantiate(deps.as_mut(), mock_env(), info, msg).unwrap_err();
    let s = format!("{:?}", err);
    assert!(
        s.contains("subdenom must be non-empty"),
        "expected empty-subdenom rejection, got: {:?}",
        err
    );
}
