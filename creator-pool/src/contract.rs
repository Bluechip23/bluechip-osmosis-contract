//! Pool contract entry points: instantiate, execute dispatch, swap, migrate.
//!
//! Commit logic lives in [`crate::commit`], admin operations in [`crate::admin`].
//!
//! The pool runs no internal AMM. Swaps and post-threshold
//! commits route through the NATIVE Osmosis pool via `MsgSwapExactAmountIn`
//! and forward the output in a reply; the pool is seeded once the
//! committer distribution has finished, via `MsgCreateBalancerPool` whose
//! reply records the native `pool_id`.

use crate::admin::{
    ensure_not_drained, execute_cancel_emergency_withdraw, execute_claim_failed_distribution,
    execute_emergency_withdraw, execute_pause, execute_recover_stuck_states,
    execute_self_recover_distribution, execute_unpause, execute_update_config_from_factory,
};
use crate::asset::{PoolPairType, TokenInfoPoolExt, TokenType};
use crate::commit::{commit, execute_continue_distribution};
use crate::error::ContractError;
use crate::generic_helpers::validate_pool_threshold_payments;
use crate::liquidity_helpers::execute_claim_creator_excess;
use crate::msg::{ExecuteMsg, MigrateMsg, PoolInstantiateMsg};
use crate::query::query_check_commit;
use crate::state::{
    CommitLimitInfo, ExpectedFactory, PoolAnalytics, PoolDetails, PoolInfo, PoolSpecs, PoolState,
    ThresholdPayoutAmounts, COMMITFEEINFO, COMMIT_LIMIT_INFO, DEFAULT_LP_FEE,
    DEFAULT_SWAP_RATE_LIMIT_SECS, EXPECTED_FACTORY, FAILED_MINTS, GROSS_NATIVE_COMMITTED,
    IS_THRESHOLD_HIT, MAX_LP_FEE, MIN_LP_FEE, NATIVE_RAISED_FROM_COMMIT, PENDING_FACTORY_NOTIFY,
    PENDING_MINT_REPLIES, POOL_ANALYTICS, POOL_ID, POOL_INFO, POOL_PAUSED, POOL_SPECS, POOL_STATE,
    REPLY_ID_CREATE_POOL, REPLY_ID_DISTRIBUTION_MINT_BASE, REPLY_ID_FACTORY_NOTIFY_INITIAL,
    REPLY_ID_FACTORY_NOTIFY_RETRY, REPLY_ID_SWAP_FORWARD, THRESHOLD_PAYOUT_AMOUNTS,
};
use crate::swap_helper::simple_swap;
use cosmwasm_std::{
    entry_point, from_json, to_json_binary, Addr, CosmosMsg, Decimal, DepsMut, Env, MessageInfo,
    Reply, Response, StdError, StdResult, Storage, SubMsg, SubMsgResult, Uint128, WasmMsg,
};
use cw2::set_contract_version;
use osmosis_std::types::osmosis::gamm::poolmodels::balancer::v1beta1::MsgCreateBalancerPoolResponse;
use prost::Message;

/// cw2 contract name.
const CONTRACT_NAME: &str = "bluechip-osmosis-creator-pool";
const CONTRACT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Protobuf type URL for the GAMM create-balancer-pool response.
const CREATE_BALANCER_POOL_RESPONSE_TYPE: &str =
    "/osmosis.gamm.poolmodels.balancer.v1beta1.MsgCreateBalancerPoolResponse";

// ---------------------------------------------------------------------------
// Instantiate
// ---------------------------------------------------------------------------

#[cfg_attr(not(feature = "library"), entry_point)]
pub fn instantiate(
    deps: DepsMut,
    env: Env,
    info: MessageInfo,
    msg: PoolInstantiateMsg,
) -> Result<Response, ContractError> {
    let cfg = ExpectedFactory {
        expected_factory_address: msg.used_factory_addr.clone(),
    };
    EXPECTED_FACTORY.save(deps.storage, &cfg)?;
    if info.sender != cfg.expected_factory_address {
        return Err(ContractError::Unauthorized {});
    }

    // Enforce strict pair shape AND ordering: index 0 = Bluechip (Native),
    // index 1 = CreatorToken placeholder.
    let bluechip_side = msg.pool_token_info[0].clone();
    match &bluechip_side {
        TokenType::Native { denom } if !denom.trim().is_empty() => {}
        TokenType::Native { .. } => {
            return Err(ContractError::InvalidPairShape {
                reason: "Bluechip denom must be non-empty".to_string(),
            });
        }
        _ => {
            return Err(ContractError::InvalidPairShape {
                reason: "pool_token_info[0] must be the Bluechip(Native) side — order \
                         matters: bluechip at index 0, creator-token at index 1."
                    .to_string(),
            });
        }
    }
    if !matches!(msg.pool_token_info[1], TokenType::CreatorToken { .. }) {
        return Err(ContractError::InvalidPairShape {
            reason: "pool_token_info[1] must be the CreatorToken placeholder — order \
                     matters: bluechip at index 0, creator-token at index 1."
                .to_string(),
        });
    }
    if msg.subdenom.trim().is_empty() {
        return Err(ContractError::InvalidPairShape {
            reason: "subdenom must be non-empty".to_string(),
        });
    }

    // Deterministic creator-token denom: the pool is `admin`.
    let creator_denom = pool_core::osmosis_msgs::full_denom(&env.contract.address, &msg.subdenom);
    let creator_side = TokenType::CreatorToken {
        denom: creator_denom.clone(),
    };
    let pool_token_info: [TokenType; 2] = [bluechip_side, creator_side];
    pool_token_info[0].check(deps.api)?;
    pool_token_info[1].check(deps.api)?;
    if pool_token_info[0] == pool_token_info[1] {
        return Err(ContractError::DoublingAssets {});
    }

    // Register the TokenFactory denom with the pool as admin.
    let create_denom =
        pool_core::osmosis_msgs::create_denom_msg(&env.contract.address, &msg.subdenom);

    // Register bank Metadata for the freshly created denom so
    // explorers/wallets show the creator's chosen name/symbol and the
    // 6-decimal scaling instead of the raw `factory/{addr}/{sub}` micro
    // denom. Dispatched as a `reply_on_error` SubMsg (swallowed in `reply`)
    // so a metadata edge case can never revert pool creation — the metadata
    // is display-only. Skipped entirely when the symbol is empty (a
    // create message may omit the optional token fields).
    let set_metadata: Option<SubMsg> = if msg.token_symbol.trim().is_empty() {
        None
    } else {
        Some(SubMsg::reply_on_error(
            pool_core::osmosis_msgs::set_denom_metadata_msg(
                &env.contract.address,
                &creator_denom,
                &msg.token_name,
                &msg.token_symbol,
                msg.token_decimals as u32,
            ),
            crate::state::REPLY_ID_SET_DENOM_METADATA,
        ))
    };

    if (msg.commit_fee_info.commit_fee_bluechip + msg.commit_fee_info.commit_fee_creator)
        > Decimal::one()
    {
        return Err(ContractError::InvalidFee {});
    }

    let threshold_payout_amounts = if let Some(params_binary) = msg.threshold_payout {
        let params: ThresholdPayoutAmounts = from_json(params_binary)?;
        validate_pool_threshold_payments(&params)?;
        params
    } else {
        return Err(ContractError::InvalidThresholdParams {
            msg: "Your params could not be validated during pool instantiation.".to_string(),
        });
    };

    set_contract_version(deps.storage, CONTRACT_NAME, CONTRACT_VERSION)?;

    let pool_info = PoolInfo {
        pool_id: msg.pool_id,
        pool_info: PoolDetails {
            contract_addr: env.contract.address.clone(),
            asset_infos: pool_token_info.clone(),
            pool_type: PoolPairType::Xyk {},
        },
        factory_addr: msg.used_factory_addr.clone(),
        token_denom: creator_denom.clone(),
    };

    let pool_specs = PoolSpecs {
        lp_fee: DEFAULT_LP_FEE,
        min_commit_interval: DEFAULT_SWAP_RATE_LIMIT_SECS,
    };

    let commit_config = CommitLimitInfo {
        commit_amount_for_threshold_native: msg.commit_threshold_limit_native,
        max_bluechip_lock_per_pool: msg.max_bluechip_lock_per_pool,
        creator_excess_liquidity_lock_days: msg.creator_excess_liquidity_lock_days,
        min_commit_native_pre_threshold: crate::state::DEFAULT_MIN_COMMIT_NATIVE_PRE_THRESHOLD,
        min_commit_native_post_threshold: crate::state::DEFAULT_MIN_COMMIT_NATIVE_POST_THRESHOLD,
    };

    let pool_state = PoolState {
        pool_contract_address: env.contract.address.clone(),
    };

    GROSS_NATIVE_COMMITTED.save(deps.storage, &Uint128::zero())?;
    COMMITFEEINFO.save(deps.storage, &msg.commit_fee_info)?;
    NATIVE_RAISED_FROM_COMMIT.save(deps.storage, &Uint128::zero())?;
    // Pin the gamm creation-fee reserve target from the factory-
    // supplied amount and start the running reserve at zero. The pool retains
    // bluechip out of the protocol's 1% commit fee up to this target so the
    // fee the gamm module charges when the pool is created is paid from
    // protocol revenue, not the creator or the AMM seed. Zero = fee waived.
    crate::state::CREATION_FEE_RESERVE_TARGET
        .save(deps.storage, &msg.gamm_pool_creation_fee_amount)?;
    crate::state::BLUECHIP_FEE_RESERVED.save(deps.storage, &Uint128::zero())?;
    // O(1) distinct-committer counter: starts at zero, bumped once
    // per newly-seen committer in `COMMIT_LEDGER`.
    crate::state::COMMITTER_COUNT.save(deps.storage, &0u32)?;
    IS_THRESHOLD_HIT.save(deps.storage, &false)?;
    crate::state::POOL_CREATED_AT.save(deps.storage, &env.block.time)?;
    POOL_INFO.save(deps.storage, &pool_info)?;
    POOL_STATE.save(deps.storage, &pool_state)?;
    POOL_SPECS.save(deps.storage, &pool_specs)?;
    THRESHOLD_PAYOUT_AMOUNTS.save(deps.storage, &threshold_payout_amounts)?;
    COMMIT_LIMIT_INFO.save(deps.storage, &commit_config)?;
    POOL_ANALYTICS.save(deps.storage, &PoolAnalytics::default())?;

    // Order matters: `create_denom` (plain message) executes before the
    // metadata SubMsg, so the denom exists when `MsgSetDenomMetadata` runs.
    let mut response = Response::new().add_message(create_denom);
    if let Some(meta_submsg) = set_metadata {
        response = response.add_submessage(meta_submsg);
    }
    Ok(response
        .add_attribute("action", "instantiate")
        .add_attribute("pool_kind", crate::state::POOL_KIND_COMMIT)
        .add_attribute("pool_contract", env.contract.address.to_string())
        .add_attribute("token_denom", creator_denom))
}

// ---------------------------------------------------------------------------
// Execute dispatch
// ---------------------------------------------------------------------------

fn check_pool_not_paused(storage: &dyn Storage) -> Result<(), ContractError> {
    if POOL_PAUSED.may_load(storage)?.unwrap_or(false) {
        return Err(ContractError::PoolPausedLowLiquidity {});
    }
    Ok(())
}

/// Strict gate: hard-rejects whenever the pool is paused for ANY reason
/// and rejects when permanently drained.
///
/// Retained as the canonical "pool must be live and writable" gate for
/// fund-touching handlers. The creator-excess claim intentionally does
/// NOT use it (that claim must survive a drain); kept here so the
/// strict-gate helper stays available and documented.
#[allow(dead_code)]
fn check_pool_writable(storage: &dyn Storage) -> Result<(), ContractError> {
    ensure_not_drained(storage)?;
    check_pool_not_paused(storage)
}

#[cfg_attr(not(feature = "library"), entry_point)]
pub fn execute(
    deps: DepsMut,
    env: Env,
    info: MessageInfo,
    msg: ExecuteMsg,
) -> Result<Response, ContractError> {
    match msg {
        // --- Admin ---
        ExecuteMsg::UpdateConfigFromFactory { update } => {
            execute_update_creator_config_from_factory(deps, env, info, update)
        }
        ExecuteMsg::Pause {} => execute_pause(deps, env, info),
        ExecuteMsg::Unpause {} => execute_unpause(deps, env, info),
        ExecuteMsg::EmergencyWithdraw {} => execute_emergency_withdraw(deps, env, info),
        ExecuteMsg::CancelEmergencyWithdraw {} => {
            execute_cancel_emergency_withdraw(deps, env, info)
        }
        ExecuteMsg::RecoverStuckStates { recovery_type } => {
            execute_recover_stuck_states(deps, env, info, recovery_type)
        }

        // --- Commit & Distribution ---
        ExecuteMsg::Commit {
            asset,
            transaction_deadline,
            belief_price,
            max_spread,
        } => {
            check_pool_not_paused(deps.storage)?;
            commit(
                deps,
                env,
                info,
                asset,
                transaction_deadline,
                belief_price,
                max_spread,
            )
        }
        ExecuteMsg::ContinueDistribution {} => {
            // Permissionless keeper call that sends nothing back to the
            // caller: attached coins would be absorbed into the contract
            // (recoverable only by drain). Reject them.
            cw_utils::nonpayable(&info).map_err(|e| {
                ContractError::Std(StdError::generic_err(e.to_string()))
            })?;
            execute_continue_distribution(deps, env, info)
        }

        // --- Swap (routes through the native pool via reply) ---
        ExecuteMsg::SimpleSwap {
            offer_asset,
            belief_price,
            max_spread,
            allow_high_max_spread,
            to,
            transaction_deadline,
        } => {
            if !query_check_commit(deps.as_ref())? {
                return Err(ContractError::ShortOfThreshold {});
            }
            // A drained pool is terminal: no trading through this contract.
            ensure_not_drained(deps.storage)?;
            crate::commit::distribution::ensure_distribution_complete(deps.storage)?;
            offer_asset.confirm_sent_native_balance(&info)?;
            // A DIRECT SimpleSwap must carry an explicit `belief_price`.
            // The on-chain estimate floor is computed at current (possibly
            // already-front-run) pool state, so it is NOT sandwich-resistant;
            // only a caller-supplied `belief_price` bounds a prior-tx sandwich.
            // The registered multi-hop router is the sole exemption: it swaps
            // with `belief_price: None` but guarantees an end-to-end
            // `minimum_receive` across the whole route, so its per-hop calls
            // are already bounded. Any other null-belief caller is rejected.
            // Fail-closed: if no router is registered, every null-belief swap
            // is refused.
            let mut sender_is_registered_router = false;
            if belief_price.is_none() {
                let factory_addr = POOL_INFO.load(deps.storage)?.factory_addr;
                let registered =
                    crate::swap_helper::query_registered_router(deps.as_ref(), &factory_addr)?;
                if registered.as_ref() != Some(&info.sender) {
                    return Err(ContractError::BeliefPriceRequired {});
                }
                // Verified against the live factory registration above —
                // carried down so pool-core can waive the per-address swap
                // cooldown for router-relayed traffic (all router users
                // would otherwise share one rate-limit slot per pool).
                sender_is_registered_router = true;
            }
            let sender_addr = info.sender.clone();
            let to_addr: Option<Addr> = to
                .map(|to_str| deps.api.addr_validate(&to_str))
                .transpose()?;
            simple_swap(
                deps,
                env,
                info,
                sender_addr,
                offer_asset,
                belief_price,
                max_spread,
                allow_high_max_spread,
                to_addr,
                transaction_deadline,
                None,
                sender_is_registered_router,
            )
        }

        // --- Creator claims ---
        ExecuteMsg::ClaimCreatorExcessLiquidity {
            transaction_deadline,
        } => {
            // The creator-excess earmark is the creator's OWN
            // time-locked coins, and an emergency drain deliberately
            // preserves it (see pool_core::admin core drain). So this claim
            // must remain reachable even after a drain (which also leaves
            // the pool paused). We therefore do NOT gate on
            // `check_pool_writable` (ensure_not_drained + not-paused) here;
            // the handler itself still enforces creator-only + unlock-time.
            execute_claim_creator_excess(deps, env, info, transaction_deadline)
        }

        ExecuteMsg::RetryFactoryNotify {} => {
            // Same rule: permissionless retry, no funds expected.
            cw_utils::nonpayable(&info).map_err(|e| {
                ContractError::Std(StdError::generic_err(e.to_string()))
            })?;
            execute_retry_factory_notify(deps, env, info)
        }
        ExecuteMsg::SelfRecoverDistribution {} => {
            execute_self_recover_distribution(deps, env, info)
        }
        ExecuteMsg::ClaimFailedDistribution { recipient } => {
            execute_claim_failed_distribution(deps, env, info, recipient)
        }
        ExecuteMsg::WithdrawCommit {} => {
            cw_utils::nonpayable(&info).map_err(|e| ContractError::InvalidCommitFunds {
                reason: e.to_string(),
            })?;
            crate::commit::withdraw::execute_withdraw_commit(deps, env, info)
        }
    }
}

/// Creator-pool wrapper around pool-core's
/// `execute_update_config_from_factory`. Applies the creator-pool-only
/// commit-floor knobs, then delegates the shared knobs.
fn execute_update_creator_config_from_factory(
    mut deps: DepsMut,
    env: Env,
    info: MessageInfo,
    update: crate::msg::PoolConfigUpdate,
) -> Result<Response, ContractError> {
    use crate::state::MAX_MIN_COMMIT_NATIVE;

    let pool_info = POOL_INFO.load(deps.storage)?;
    if info.sender != pool_info.factory_addr {
        return Err(ContractError::Unauthorized {});
    }

    let pre = update.min_commit_native_pre_threshold;
    let post = update.min_commit_native_post_threshold;

    if pre.is_some() || post.is_some() {
        let mut commit_config = COMMIT_LIMIT_INFO.load(deps.storage)?;
        if let Some(v) = pre {
            if v.is_zero() || v > MAX_MIN_COMMIT_NATIVE {
                return Err(ContractError::InvalidCommitFloor {
                    field: "min_commit_native_pre_threshold",
                    got: v,
                    max: MAX_MIN_COMMIT_NATIVE,
                });
            }
            commit_config.min_commit_native_pre_threshold = v;
        }
        if let Some(v) = post {
            if v.is_zero() || v > MAX_MIN_COMMIT_NATIVE {
                return Err(ContractError::InvalidCommitFloor {
                    field: "min_commit_native_post_threshold",
                    got: v,
                    max: MAX_MIN_COMMIT_NATIVE,
                });
            }
            commit_config.min_commit_native_post_threshold = v;
        }
        COMMIT_LIMIT_INFO.save(deps.storage, &commit_config)?;
    }

    execute_update_config_from_factory(deps.branch(), env, info, update)
}

/// Re-sends `NotifyThresholdCrossed` to the factory when the initial
/// notification failed. Permissionless; the factory's idempotency check
/// gates double-processing.
pub fn execute_retry_factory_notify(
    deps: DepsMut,
    _env: Env,
    _info: MessageInfo,
) -> Result<Response, ContractError> {
    let pending = PENDING_FACTORY_NOTIFY
        .may_load(deps.storage)?
        .unwrap_or(false);
    if !pending {
        return Err(ContractError::NoPendingFactoryNotify);
    }

    let pool_info = POOL_INFO.load(deps.storage)?;
    let crossed_at = crate::state::THRESHOLD_CROSSED_AT.load(deps.storage)?;
    let notify = SubMsg::reply_always(
        CosmosMsg::Wasm(WasmMsg::Execute {
            contract_addr: pool_info.factory_addr.to_string(),
            msg: to_json_binary(
                &pool_factory_interfaces::FactoryExecuteMsg::NotifyThresholdCrossed {
                    pool_id: pool_info.pool_id,
                    crossed_at: Some(crossed_at),
                },
            )?,
            funds: vec![],
        }),
        REPLY_ID_FACTORY_NOTIFY_RETRY,
    );

    Ok(Response::new()
        .add_submessage(notify)
        .add_attribute("action", "retry_factory_notify")
        .add_attribute("pool_id", pool_info.pool_id.to_string())
        .add_attribute("crossed_at", crossed_at.to_string()))
}

/// Parse `MsgCreateBalancerPoolResponse.pool_id` from the create-pool
/// reply, preferring the typed `msg_responses` entry and falling back to
/// the deprecated `data` field.
fn parse_created_pool_id(result: &SubMsgResult) -> StdResult<u64> {
    let response = result
        .clone()
        .into_result()
        .map_err(StdError::generic_err)?;
    let bytes: Vec<u8> = response
        .msg_responses
        .iter()
        .find(|r| r.type_url == CREATE_BALANCER_POOL_RESPONSE_TYPE)
        .map(|r| r.value.to_vec())
        .or_else(|| {
            #[allow(deprecated)]
            response.data.as_ref().map(|d| d.to_vec())
        })
        .ok_or_else(|| {
            StdError::generic_err("create-pool reply: no MsgCreateBalancerPoolResponse in reply")
        })?;
    let decoded = MsgCreateBalancerPoolResponse::decode(bytes.as_slice())
        .map_err(|e| StdError::generic_err(format!("create-pool reply: decode failed: {}", e)))?;
    // A real gamm create always returns a nonzero pool id. Reject a
    // present-but-empty / field-absent response that proto3-decodes to 0:
    // latching POOL_ID = 0 would silently brick every later swap. Because the
    // create-pool SubMsg is reply_on_success, erroring here reverts the whole
    // pool-seeding transaction atomically, so it can simply be retried.
    if decoded.pool_id == 0 {
        return Err(StdError::generic_err(
            "create-pool reply: decoded pool_id is 0 (empty/invalid MsgCreateBalancerPoolResponse)",
        ));
    }
    Ok(decoded.pool_id)
}

/// SubMsg reply handler.
#[cfg_attr(not(feature = "library"), entry_point)]
pub fn reply(deps: DepsMut, env: Env, msg: Reply) -> StdResult<Response> {
    match msg.id {
        REPLY_ID_CREATE_POOL => {
            // The native GAMM balancer pool was just created (after the
            // committer distribution finished); record its id so swaps / post-threshold commits can
            // route `MsgSwapExactAmountIn` through it.
            let pool_id = parse_created_pool_id(&msg.result)?;
            POOL_ID.save(deps.storage, &pool_id)?;
            Ok(Response::new()
                .add_attribute("action", "native_pool_created")
                .add_attribute("pool_id", pool_id.to_string())
                .add_attribute("block_time", env.block.time.seconds().to_string()))
        }
        REPLY_ID_SWAP_FORWARD => pool_core::swap::handle_swap_forward_reply(deps, env, msg),
        crate::state::REPLY_ID_SET_DENOM_METADATA => {
            // Denom metadata is display-only; a failure to register
            // it must never brick pool creation. `reply_on_error` only fires
            // on failure, so simply acknowledge it and move on (the denom and
            // all pool state are already committed).
            let reason = match msg.result {
                SubMsgResult::Err(e) => e,
                SubMsgResult::Ok(_) => return Ok(Response::new()),
            };
            Ok(Response::new()
                .add_attribute("action", "set_denom_metadata_failed")
                .add_attribute("reason", reason))
        }
        REPLY_ID_FACTORY_NOTIFY_INITIAL => {
            let err = match msg.result {
                SubMsgResult::Err(e) => e,
                SubMsgResult::Ok(_) => return Ok(Response::new()),
            };
            PENDING_FACTORY_NOTIFY.save(deps.storage, &true)?;
            Ok(Response::new()
                .add_attribute("action", "factory_notify_deferred")
                .add_attribute("reason", err)
                .add_attribute("block_time", env.block.time.seconds().to_string()))
        }
        REPLY_ID_FACTORY_NOTIFY_RETRY => match msg.result {
            SubMsgResult::Ok(_) => {
                PENDING_FACTORY_NOTIFY.save(deps.storage, &false)?;
                Ok(Response::new()
                    .add_attribute("action", "factory_notify_retry_succeeded")
                    .add_attribute("block_time", env.block.time.seconds().to_string()))
            }
            SubMsgResult::Err(e) => Ok(Response::new()
                .add_attribute("action", "factory_notify_retry_failed")
                .add_attribute("reason", e)
                .add_attribute("block_time", env.block.time.seconds().to_string())),
        },
        id if id >= REPLY_ID_DISTRIBUTION_MINT_BASE
            && PENDING_MINT_REPLIES.has(deps.storage, id) =>
        {
            let pending = PENDING_MINT_REPLIES
                .load(deps.storage, msg.id)
                .map_err(|e| {
                    StdError::generic_err(format!(
                        "distribution-mint reply load failed for id {}: {}",
                        msg.id, e
                    ))
                })?;
            PENDING_MINT_REPLIES.remove(deps.storage, msg.id);

            match msg.result {
                SubMsgResult::Ok(_) => Ok(Response::new()
                    .add_attribute("action", "distribution_mint_succeeded")
                    .add_attribute("user", pending.user.to_string())
                    .add_attribute("amount", pending.amount.to_string())
                    .add_attribute("reply_id", msg.id.to_string())),
                SubMsgResult::Err(e) => {
                    FAILED_MINTS.update::<_, StdError>(
                        deps.storage,
                        &pending.user,
                        |existing| {
                            let prior = existing.unwrap_or_default();
                            prior
                                .checked_add(pending.amount)
                                .map_err(|o| StdError::generic_err(o.to_string()))
                        },
                    )?;
                    Ok(Response::new()
                        .add_attribute("action", "distribution_mint_isolated_failure")
                        .add_attribute("user", pending.user.to_string())
                        .add_attribute("amount", pending.amount.to_string())
                        .add_attribute("reply_id", msg.id.to_string())
                        .add_attribute("reason", e)
                        .add_attribute("block_time", env.block.time.seconds().to_string()))
                }
            }
        }
        other => Err(StdError::generic_err(
            pool_core::generic::unknown_reply_id_msg(pool_core::state::POOL_KIND_COMMIT, other),
        )),
    }
}

// ---------------------------------------------------------------------------
// Migrate
// ---------------------------------------------------------------------------

#[entry_point]
pub fn migrate(deps: DepsMut, _env: Env, msg: MigrateMsg) -> Result<Response, ContractError> {
    // Refuse to migrate onto another contract's storage (or storage with
    // no cw2 record at all): every pool instantiated from this code writes
    // its cw2 name, so a missing or different name means this is not a
    // creator-pool and its state must not be reinterpreted as one. Mirrors
    // the factory's migrate guard.
    let stored_version = cw2::get_contract_version(deps.storage).map_err(|e| {
        ContractError::Std(StdError::generic_err(format!(
            "migrate: no readable cw2 contract version ({e}); refusing to migrate"
        )))
    })?;
    if stored_version.contract != CONTRACT_NAME {
        return Err(ContractError::Std(StdError::generic_err(format!(
            "migrate: contract name mismatch — stored \"{}\", expected \"{}\"; \
             refusing to migrate onto foreign storage",
            stored_version.contract, CONTRACT_NAME
        ))));
    }

    // Reject downgrades.
    {
        let stored_semver: semver::Version =
            stored_version.version.parse().map_err(|e: semver::Error| {
                ContractError::StoredVersionInvalid {
                    version: stored_version.version.clone(),
                    msg: e.to_string(),
                }
            })?;
        let current_semver: semver::Version =
            CONTRACT_VERSION.parse().map_err(|e: semver::Error| {
                ContractError::CurrentVersionInvalid {
                    version: CONTRACT_VERSION.to_string(),
                    msg: e.to_string(),
                }
            })?;
        if stored_semver > current_semver {
            return Err(ContractError::DowngradeRefused {
                stored: stored_semver.to_string(),
                current: current_semver.to_string(),
            });
        }
    }

    match msg {
        MigrateMsg::UpdateFees { new_fees } => {
            // Same rule as the config path: once the native pool exists its
            // swap fee is fixed, so only the stored copy would change.
            if POOL_ID.may_load(deps.storage)?.is_some() {
                return Err(ContractError::LpFeeFixedAfterPoolCreation {});
            }
            if new_fees > MAX_LP_FEE || new_fees < MIN_LP_FEE {
                return Err(ContractError::LpFeeOutOfRange {
                    got: new_fees,
                    min: MIN_LP_FEE,
                    max: MAX_LP_FEE,
                });
            }
            POOL_SPECS.update(deps.storage, |mut specs| -> StdResult<_> {
                specs.lp_fee = new_fees;
                Ok(specs)
            })?;
        }
        MigrateMsg::UpdateVersion {} => {}
    }

    // Backfill for pools instantiated from code that predates
    // `POOL_CREATED_AT`: without a value, `WithdrawCommit` and
    // `CommitWithdrawInfo` would error forever, silently voiding the
    // advertised 18-month committer exit on migrated pools. Stamping
    // migration time is CONSERVATIVE — the pool is strictly older, so the
    // exit unlocks no earlier than promised. (`COMMIT_NET_LEDGER` is
    // deliberately NOT backfilled here: synthesizing net amounts risks
    // wrong refunds; `execute_withdraw_commit` instead refuses when a
    // gross row exists without a net row, so pre-migration committers on
    // such pools fail closed rather than withdraw zero.)
    if crate::state::POOL_CREATED_AT.may_load(deps.storage)?.is_none() {
        crate::state::POOL_CREATED_AT.save(deps.storage, &_env.block.time)?;
    }

    set_contract_version(deps.storage, CONTRACT_NAME, CONTRACT_VERSION)?;

    Ok(Response::new()
        .add_attribute("action", "migrate")
        .add_attribute("version", CONTRACT_VERSION))
}
