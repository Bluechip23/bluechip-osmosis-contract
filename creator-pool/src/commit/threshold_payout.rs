//! Threshold-crossing payout orchestration.
//!
//! `trigger_threshold_payout` runs once per pool when a commit crosses the
//! `commit_amount_for_threshold_native` target. It does NOT mint anything
//! or create the native pool — both are deferred until every committer has
//! been paid, so nobody can trade ahead of the airdrop. At crossing it:
//! - Schedules the committer distribution batch loop (DISTRIBUTION_STATE).
//! - Secures the GAMM creation-fee coin (swapping the retained native
//!   reserve into it when the fee is non-native) so the swap stays atomic
//!   with the crossing commit.
//! - Records what will be seeded (`PENDING_POOL_SEED`): the raised
//!   bluechip (capped at `max_bluechip_lock_per_pool`) and the matching
//!   pool-seed creator tokens.
//!
//! `build_pool_seed` runs later, as the `ContinueDistribution` call that
//! follows the final batch. It mints the creator / bluechip / pool-seed
//! splits via TokenFactory MsgMint and creates the NATIVE Osmosis GAMM
//! balancer pool as a `SubMsg::reply_on_success(_, REPLY_ID_CREATE_POOL)`;
//! the reply parses the new `pool_id` and stores it. The pool contract
//! holds the resulting `gamm/pool/{id}` LP shares.
//!
//! - When the raised bluechip exceeds the cap, records a time-locked
//!   creator entitlement to the RAW excess coins — the over-cap bluechip
//!   and the proportional creator tokens (`CREATOR_EXCESS_POSITION`),
//!   which REMAIN in the contract's bank balance and are claimed later
//!   via `ClaimCreatorExcessLiquidity`.
//! - Flips `IS_THRESHOLD_HIT` (the load-bearing no-double-mint gate) and
//!   snapshots `THRESHOLD_CROSSED_AT`.
//!
//! The factory-notify SubMsg is held aside and attached as a
//! `reply_on_error` SubMsg so a factory-side failure does NOT revert the
//! pool's threshold-crossing state (retryable via `RetryFactoryNotify`).

use cosmwasm_std::{
    to_json_binary, Addr, BankMsg, Coin, CosmosMsg, Decimal, Env, QuerierWrapper, StdError,
    Storage, SubMsg, Uint128, WasmMsg,
};

use crate::asset::get_native_denom;
use crate::error::ContractError;
use crate::msg::CommitFeeInfo;
use crate::state::{
    CommitLimitInfo, CreatorExcessLiquidity, DistributionState, PoolInfo, ThresholdPayoutAmounts,
    COMMITTER_COUNT, CREATOR_EXCESS_POSITION, DEFAULT_ESTIMATED_GAS_PER_DISTRIBUTION,
    DEFAULT_MAX_GAS_PER_TX, DISTRIBUTION_STATE, IS_THRESHOLD_HIT, REPLY_ID_CREATE_POOL,
    SECONDS_PER_DAY, THRESHOLD_PAYOUT_BLUECHIP_BASE_UNITS,
    THRESHOLD_PAYOUT_COMMIT_RETURN_BASE_UNITS, THRESHOLD_PAYOUT_CREATOR_BASE_UNITS,
    THRESHOLD_PAYOUT_POOL_BASE_UNITS, THRESHOLD_PAYOUT_TOTAL_BASE_UNITS,
};
use pool_core::osmosis_msgs::{
    create_balancer_pool_msg, query_pool_creation_fee_coin, swap_exact_amount_out_msg,
};

/// Safety margin (basis points) on the native amount budgeted for the
/// cross-denom fee swap: the TWAP-derived input is inflated by this
/// much to absorb TWAP-vs-spot drift, the pricing pool's swap
/// fee, and the chain taker fee between commit entry and execution. `MsgSwapExactAmountOut`
/// spends only what the swap actually needs — the margin bounds the
/// worst case, it is not a cost, and any unused reservation is remitted back
/// to the bluechip wallet — so a generous margin is nearly free.
///
/// Set to 20%: the pool-creation fee is small (~$20), and the binding risk is
/// LIVENESS — if the pricing-pool spot legitimately sits more than the margin
/// off its own trailing TWAP (volatility, a shallow pool), the exact-out swap reverts
/// and blocks EVERY crossing on that chain until the pool is arbed back. A tight
/// margin would make that self-inflicted stall (and cheap griefing of it) easy; 20%
/// tolerates realistic deviation while still capping worst-case spend (drawn
/// from the 1% fee reserve, not the seed). Funds are never at risk either way:
/// a swap that would exceed the budget reverts the whole crossing and the
/// crosser retries.
pub(crate) const FEE_SWAP_MARGIN_BPS: u128 = 2_000;

/// Validate that the four threshold-payout components match the canonical
/// per-pool split (325B + 25B + 350B + 500B = 1.2T base units).
pub fn validate_pool_threshold_payments(
    params: &ThresholdPayoutAmounts,
) -> Result<(), ContractError> {
    if params.creator_reward_amount != Uint128::new(THRESHOLD_PAYOUT_CREATOR_BASE_UNITS) {
        return Err(ContractError::InvalidThresholdParams {
            msg: format!(
                "Creator amount must be {}",
                THRESHOLD_PAYOUT_CREATOR_BASE_UNITS
            ),
        });
    }
    if params.bluechip_reward_amount != Uint128::new(THRESHOLD_PAYOUT_BLUECHIP_BASE_UNITS) {
        return Err(ContractError::InvalidThresholdParams {
            msg: format!(
                "BlueChip amount must be {}",
                THRESHOLD_PAYOUT_BLUECHIP_BASE_UNITS
            ),
        });
    }
    if params.pool_seed_amount != Uint128::new(THRESHOLD_PAYOUT_POOL_BASE_UNITS) {
        return Err(ContractError::InvalidThresholdParams {
            msg: format!("Pool amount must be {}", THRESHOLD_PAYOUT_POOL_BASE_UNITS),
        });
    }
    if params.commit_return_amount != Uint128::new(THRESHOLD_PAYOUT_COMMIT_RETURN_BASE_UNITS) {
        return Err(ContractError::InvalidThresholdParams {
            msg: format!(
                "Commit amount must be {}",
                THRESHOLD_PAYOUT_COMMIT_RETURN_BASE_UNITS
            ),
        });
    }

    let total = params
        .creator_reward_amount
        .checked_add(params.bluechip_reward_amount)?
        .checked_add(params.pool_seed_amount)?
        .checked_add(params.commit_return_amount)?;
    if total != Uint128::new(THRESHOLD_PAYOUT_TOTAL_BASE_UNITS) {
        return Err(ContractError::InvalidThresholdParams {
            msg: format!(
                "Total must equal {} (got {})",
                THRESHOLD_PAYOUT_TOTAL_BASE_UNITS, total
            ),
        });
    }

    Ok(())
}

/// Output of `trigger_threshold_payout`.
///
/// - `factory_notify`: `reply_on_error` SubMsg — a failure there must NOT
///   revert the pool-side threshold-crossing state.
/// - `fee_swap` / `reserve_remit`: see the fields. The crossing emits no
///   mints and no pool creation; `build_pool_seed` does that later.
#[derive(Debug)]
pub struct ThresholdPayoutMsgs {
    pub factory_notify: SubMsg,
    /// Bank-send of any creation-fee reserve LEFTOVER back to the bluechip
    /// wallet. Emitted after `fee_swap`.
    pub reserve_remit: Option<CosmosMsg>,
    /// Cross-denom fee acquisition — `Some` only when the chain's live
    /// pool-creation fee is denominated in a NON-native denom (osmosis-1:
    /// 20 USDC). A `MsgSwapExactAmountOut` that converts the pool's
    /// retained native fee reserve into exactly the fee coin through the
    /// factory's pricing pool. The caller MUST emit this BEFORE
    /// `create_pool` (messages execute in order) so the pool holds the
    /// fee coin when the gamm module charges it. Funded from protocol
    /// revenue (the 1% commit-fee retention) — never from the creator.
    pub fee_swap: Option<CosmosMsg>,
}

#[allow(clippy::too_many_arguments)]
pub fn trigger_threshold_payout(
    storage: &mut dyn Storage,
    // Live chain querier — used to read the ACTUAL x/poolmanager
    // pool-creation fee at crossing so the seed reservation is
    // self-correcting. Kept as a separate borrow from `storage`
    // (distinct `DepsMut` fields) the same way the swap path passes
    // `deps.storage` + `&deps.querier` to the liquidity breaker.
    querier: &QuerierWrapper,
    pool_info: &PoolInfo,
    commit_config: &CommitLimitInfo,
    payout: &ThresholdPayoutAmounts,
    fee_info: &CommitFeeInfo,
    // Live-resolved bluechip protocol-wallet (returned by the factory's
    // `CommitContext` query at the entry point). Recipient of the
    // 25k-base-unit bluechip-share mint.
    bluechip_wallet: &Addr,
    // LP fee (`PoolSpecs.lp_fee`) reused as the native GAMM pool's swap_fee.
    lp_fee: Decimal,
    // TWAP-valued native budget for a cross-denom fee swap, from the same
    // CommitContext query (the factory prices the fee coin at the pricing
    // pool's arithmetic TWAP). `None` when the fee is native-denominated.
    fee_swap_budget: Option<Uint128>,
    // Live factory fee/route context, from the same CommitContext query:
    // the configured gamm creation-fee coin (fallback when the chain
    // params query is unavailable), and the pricing pool + USD quote
    // denom that define the swap route for a non-native fee denom.
    fee_cfg: Option<&Coin>,
    pricing_pool_id: u64,
    fee_quote_denom: &str,
    env: &Env,
) -> Result<ThresholdPayoutMsgs, ContractError> {
    // No-double-mint invariant — STRUCTURALLY enforced here. This is the
    // single load-bearing path that mints the 1.2T splits and seeds the
    // native pool; running it twice would re-mint and re-seed.
    if IS_THRESHOLD_HIT.may_load(storage)?.unwrap_or(false) {
        return Err(ContractError::StuckThresholdProcessing);
    }

    // Factory notification goes out as a `reply_on_error` SubMsg. On
    // failure the pool's `reply` sets PENDING_FACTORY_NOTIFY=true.
    let factory_notify = SubMsg::reply_on_error(
        CosmosMsg::Wasm(WasmMsg::Execute {
            contract_addr: pool_info.factory_addr.to_string(),
            msg: to_json_binary(
                &pool_factory_interfaces::FactoryExecuteMsg::NotifyThresholdCrossed {
                    pool_id: pool_info.pool_id,
                    crossed_at: Some(env.block.time),
                },
            )?,
            funds: vec![],
        }),
        crate::state::REPLY_ID_FACTORY_NOTIFY_INITIAL,
    );

    // Runtime sanity check that the four payout components add up.
    let total = payout
        .creator_reward_amount
        .checked_add(payout.bluechip_reward_amount)?
        .checked_add(payout.pool_seed_amount)?
        .checked_add(payout.commit_return_amount)?;

    if total != Uint128::new(THRESHOLD_PAYOUT_TOTAL_BASE_UNITS) {
        return Err(ContractError::ThresholdPayoutCorruption);
    }

    // NO tokens are minted here. The creator / protocol / pool-seed splits
    // are minted by `build_pool_seed`, in the transaction that creates the
    // native pool, after the committer distribution has finished — so
    // nobody holds tradable supply ahead of the committers. The
    // commit-return split is minted per-committer during distribution.
    // Post-threshold committer distribution setup (unchanged — independent
    // of the pool venue). Distinct-committer count is read O(1) from the
    // incrementally-maintained `COMMITTER_COUNT` rather than the
    // unbounded `COMMIT_LEDGER.keys(..).count()` scan. At crossing the
    // ledger is full (nothing distributed yet), so the counter equals the
    // ledger size exactly — the crossing handler recorded the crosser
    // before calling this.
    let committer_count = COMMITTER_COUNT.may_load(storage)?.unwrap_or(0);

    if committer_count > 0 {
        let dist_state = DistributionState {
            is_distributing: true,
            total_to_distribute: payout.commit_return_amount,
            total_committed_native: commit_config.commit_amount_for_threshold_native,
            last_processed_key: None,
            distributions_remaining: committer_count,
            estimated_gas_per_distribution: DEFAULT_ESTIMATED_GAS_PER_DISTRIBUTION,
            max_gas_per_tx: DEFAULT_MAX_GAS_PER_TX,
            last_successful_batch_size: None,
            consecutive_failures: 0,
            started_at: env.block.time,
            last_updated: env.block.time,
            distributed_so_far: cosmwasm_std::Uint128::zero(),
        };
        DISTRIBUTION_STATE.save(storage, &dist_state)?;
    }

    // NATIVE_RAISED_FROM_COMMIT is stored net-of-fees; read directly.
    let pools_bluechip_seed = crate::state::NATIVE_RAISED_FROM_COMMIT.load(storage)?;

    // Creation-fee reserve context. The pool's ACTUAL OSMO bank
    // balance at this point is `pools_bluechip_seed + reserved` (net commits
    // plus the bluechip fee retained toward the gamm creation fee). When
    // `MsgCreateBalancerPool` runs, the `x/gamm` module auto-charges
    // `creation_fee` from that balance IN ADDITION to the coins seeded into
    // the pool, so the pool must hold `>= seed_osmo + creation_fee` OSMO or
    // the create bricks the tx. `reserved` is the OSMO earmarked to cover it.
    let reserved = crate::state::BLUECHIP_FEE_RESERVED
        .may_load(storage)?
        .unwrap_or_default();
    // Resolve the creation fee to charge against from the CHAIN'S
    // LIVE `x/poolmanager` pool-creation fee, not the factory-configured
    // guess. The `x/gamm` module deducts this exact COIN when
    // `MsgCreateBalancerPool` runs, so pinning the seed reservation to the
    // live value makes the crossing self-correcting: a mis-set factory
    // config OR a post-deployment governance change to the fee can no
    // longer leave the pool unable to cover the create (which, as a
    // `reply_on_success` SubMsg, would otherwise revert the whole crossing
    // and strand the pool below threshold). Fallback order when the live
    // params query is unavailable (a chain build without the query, or
    // test mocks): the factory's live `gamm_pool_creation_fee` config
    // (rides the CommitContext query), then the instantiate-time
    // `CREATION_FEE_RESERVE_TARGET` interpreted as a native-denom amount.
    let bluechip_denom_for_fee = get_native_denom(&pool_info.pool_info.asset_infos)?;
    let configured_target = crate::state::CREATION_FEE_RESERVE_TARGET
        .may_load(storage)?
        .unwrap_or_default();
    let fee_coin: Option<Coin> = query_pool_creation_fee_coin(querier)
        .or_else(|| fee_cfg.cloned())
        .or_else(|| {
            if configured_target.is_zero() {
                None
            } else {
                Some(Coin {
                    denom: bluechip_denom_for_fee.clone(),
                    amount: configured_target,
                })
            }
        })
        .filter(|c| !c.amount.is_zero());

    // Resolve how much NATIVE denom the fee consumes from the pool's
    // balance, and whether a swap must acquire the fee coin first.
    //
    // - Fee denominated in the native denom (osmo-test-5: 1 OSMO): the
    //   gamm module charges it straight from the pool's native balance —
    //   `native_fee_charge` is the fee amount, no swap.
    // - Fee denominated in the USD quote denom (osmosis-1: 20 USDC): the
    //   pool holds no USDC, so a `MsgSwapExactAmountOut` through the
    //   factory's pricing pool (which trades native/fee_quote by
    //   definition) converts retained native into EXACTLY the fee coin
    //   before the create executes. The native budget is the factory's
    //   TWAP valuation of the fee plus `FEE_SWAP_MARGIN_BPS`, hard-clamped
    //   to `BLUECHIP_FEE_RESERVED`; exact-out spends only what the swap
    //   needs, so the margin is a bound, not a cost. Funding source: the
    //   1% commit-fee retention (protocol revenue) ONLY — the clamp makes
    //   committer/creator funds unreachable even under a manipulated TWAP.
    //   (The unspent gap `max_in - actual` stays in the contract's bank
    //   balance as unearmarked dust — bounded by the 20% margin on a ~$20
    //   fee, accepted.)
    // - Any other fee denom is unroutable here: fail with an actionable
    //   error naming the config knob rather than letting the gamm module
    //   revert opaquely at charge time.
    let (native_fee_charge, fee_swap): (Uint128, Option<CosmosMsg>) = match &fee_coin {
        None => (Uint128::zero(), None),
        Some(fee) if fee.denom == bluechip_denom_for_fee => (fee.amount, None),
        Some(fee) if fee.denom == fee_quote_denom && pricing_pool_id != 0 => {
            // Fail closed if the factory sent a non-native fee without its
            // TWAP budget — mis-budgeting here would either revert the
            // create (opaque) or overdraw the reserve.
            let base_in = fee_swap_budget.ok_or_else(|| {
                ContractError::InvalidThresholdParams {
                    msg: format!(
                        "non-native pool-creation fee '{}' arrived without a fee-swap                          budget from the factory",
                        fee.denom
                    ),
                }
            })?;
            // HARD CLAMP to the retained reserve: `MsgSwapExactAmountOut`
            // draws from the pool contract's ENTIRE bank balance up to
            // `token_in_max_amount`, so an unclamped budget would let a
            // manipulated pricing-pool TWAP route committer seed funds out
            // through the fee swap. Clamped, the swap can spend at most the
            // 1%-retention reserve (protocol revenue); if that cannot cover
            // the live price, the swap fails inside x/gamm and the whole
            // crossing reverts — retryable once pre-threshold commits top
            // the reserve back up. Seed funds are never reachable.
            let max_in = base_in
                .multiply_ratio(10_000u128 + FEE_SWAP_MARGIN_BPS, 10_000u128)
                .checked_add(Uint128::one())?
                .min(reserved);
            if max_in.is_zero() {
                // NOTE the cure carefully: when the remaining gap to the
                // threshold is below the pre-threshold minimum commit,
                // non-crossing top-up commits are impossible — but a
                // LARGER crossing commit still works, because up to 1% of
                // its gross excess is retained toward the reserve before
                // this code runs (the rest of the excess is refunded, fee
                // free — see `execute_commit_logic`).
                return Err(ContractError::InvalidThresholdParams {
                    msg: format!(
                        "creation-fee reserve is empty but the live pool-creation fee is \
                         non-native ({}); the crossing cannot fund the fee swap yet — \
                         retry with a larger commit (up to 1% of its excess tops up the \
                         reserve in the same transaction; the rest is refunded) or after \
                         further pre-threshold commits",
                        fee.denom
                    ),
                });
            }
            let swap = swap_exact_amount_out_msg(
                &pool_info.pool_info.contract_addr,
                pricing_pool_id,
                &bluechip_denom_for_fee,
                max_in,
                fee,
            );
            (max_in, Some(swap))
        }
        Some(fee) => {
            return Err(ContractError::InvalidThresholdParams {
                msg: format!(
                    "pool-creation fee is denominated in '{}', which is neither the native \
                     denom ('{}') nor the pricing quote denom ('{}', pricing pool {}); update \
                     the factory's gamm_pool_creation_fee / pricing config so the crossing \
                     can acquire the fee coin",
                    fee.denom, bluechip_denom_for_fee, fee_quote_denom, pricing_pool_id
                ),
            });
        }
    };
    let creation_fee = native_fee_charge;

    // Compute the coins seeding the native pool. The bluechip side is
    // capped at `max_bluechip_lock_per_pool`; the creator side is reduced
    // proportionally so the seeded ratio stays 50/50 at the raise price.
    //
    // On over-cap the excess is time-locked to the creator as RAW
    // coins, NOT as a slice of the pool's LP shares.
    // The pool is seeded with `max_bluechip_lock` OSMO +
    // `(pool_seed_amount - excess_creator_tokens)` creator tokens; the
    // earmarked excess coins REMAIN in the contract's bank balance:
    //   - excess OSMO: `pools_bluechip_seed - max_bluechip_lock` was
    //     received from commits and is simply not handed to the pool seed;
    //   - excess creator tokens: `pool_seed_amount` is minted to the
    //     contract IN FULL above, and only `seed_creator` of it is passed
    //     to `MsgCreateBalancerPool`, so `excess_creator_tokens` stays put.
    // Neither is sent anywhere at crossing; the creator claims the raw
    // coins after `unlock_time` via `ClaimCreatorExcessLiquidity`.
    let (base_seed_osmo, seed_creator) =
        if pools_bluechip_seed > commit_config.max_bluechip_lock_per_pool {
            let excess_bluechip = pools_bluechip_seed
                .checked_sub(commit_config.max_bluechip_lock_per_pool)
                .map_err(StdError::overflow)?;

            // Creator tokens earmarked in proportion to the over-raise:
            // `pool_seed_amount * excess_bluechip / pools_bluechip_seed`.
            let excess_creator_tokens = payout
                .pool_seed_amount
                .multiply_ratio(excess_bluechip, pools_bluechip_seed);

            CREATOR_EXCESS_POSITION.save(
                storage,
                &CreatorExcessLiquidity {
                    creator: fee_info.creator_wallet_address.clone(),
                    bluechip_amount: excess_bluechip,
                    token_amount: excess_creator_tokens,
                    unlock_time: env.block.time.plus_seconds(
                        commit_config.creator_excess_liquidity_lock_days * SECONDS_PER_DAY,
                    ),
                },
            )?;

            // The pool is seeded with the NON-earmarked creator tokens so the
            // earmarked `excess_creator_tokens` stays in the contract for the
            // creator's later raw claim.
            let seed_creator = payout
                .pool_seed_amount
                .checked_sub(excess_creator_tokens)
                .map_err(StdError::overflow)?;
            (commit_config.max_bluechip_lock_per_pool, seed_creator)
        } else {
            (pools_bluechip_seed, payout.pool_seed_amount)
        };

    // The SEED always yields the uncovered creation-fee shortfall,
    // so both the brick invariant and the creator earmark stay consistent.
    // NOTE: with the cross-denom arm's `max_in <= reserved` clamp above,
    // `shortfall` is structurally zero for a swapped (non-native) fee; this
    // path is live only for a NATIVE-denominated chain fee, where it is
    // bounded by the actual fee amount — no TWAP amplification.
    // The pool holds `pools_bluechip_seed + reserved` OSMO and the gamm
    // module auto-charges `creation_fee` ON TOP of the seeded coins. Whatever
    // the retained `reserved` does not cover — `shortfall = creation_fee -
    // reserved`, which is ZERO in the normal case where the reserve filled to
    // the fee — is subtracted from `seed_osmo` unconditionally:
    //   - `seed_osmo + creation_fee <= balance` always holds ⇒ no brick; and
    //   - in the over-cap case the earmarked `excess_bluechip` is left FULLY
    //     backed by the contract's post-crossing OSMO balance, so the
    //     creator's later raw claim can always be paid.
    // The protocol bears any shortfall via a smaller seed contribution — it
    // is NEVER drawn from the creator's earmarked excess. (Applying the
    // subtraction only when it would otherwise brick was subtly wrong: on a
    // large over-raise the fee could be silently covered by the excess OSMO,
    // over-recording the earmark and stranding the creator's claim.)
    let shortfall = creation_fee.saturating_sub(reserved);
    let seed_osmo = base_seed_osmo.saturating_sub(shortfall);

    // If the creation fee consumes the entire OSMO seed, the
    // pool would try to create a balancer pool with a zero-amount side,
    // which the gamm module rejects (reverting the whole crossing). This
    // is only reachable when the net raise is smaller than the chain's
    // pool-creation fee — an economic impossibility for a real threshold
    // (a $25k raise dwarfs the ~1000 OSMO fee) that no seed adjustment can
    // fix. Surface it as an explicit, actionable error instead of an
    // opaque gamm failure so operators see the true cause (fee ≥ raise,
    // i.e. the threshold is mis-sized relative to the chain fee).
    if seed_osmo.is_zero() {
        return Err(ContractError::InvalidThresholdParams {
            msg: format!(
                "pool-creation fee ({}) meets or exceeds the raised bluechip seed ({}); \
                 the commit threshold is too small relative to the chain's pool-creation fee",
                creation_fee, base_seed_osmo
            ),
        });
    }

    // Record what the deferred pool creation will seed. The native pool is
    // NOT created in this transaction: `build_pool_seed` creates it once the
    // committer ledger is empty. The fee coin for that later
    // `MsgCreateBalancerPool` is already secured here — bought by `fee_swap`
    // below for a non-native fee, or sitting in the retained native reserve.
    crate::state::SEED_LIQUIDITY.save(storage, &(seed_osmo, seed_creator))?;
    crate::state::PENDING_POOL_SEED.save(
        storage,
        &crate::state::PendingPoolSeed {
            seed_osmo,
            seed_creator,
            fee_coin_held: fee_coin.clone(),
            // Non-zero only on the native-fee shortfall path: this part
            // of the held fee is committers' raise, not protocol
            // revenue. The deferred seeding restores it to the seed
            // before remitting any fee leftover to the wallet.
            fee_from_seed: shortfall,
        },
    )?;

    // Remit any creation-fee reserve LEFTOVER back to the bluechip
    // wallet. After the gamm module charges `creation_fee`, the retained
    // `reserved` has `reserved - creation_fee` to spare (zero in the
    // shortfall edge); that surplus is the protocol's fee income and is
    // returned to the live bluechip wallet. Emitted by the caller AFTER
    // `fee_swap` (see `ThresholdPayoutMsgs::reserve_remit`).
    let leftover = reserved.saturating_sub(creation_fee);
    let reserve_remit = if leftover.is_zero() {
        None
    } else {
        Some(CosmosMsg::Bank(BankMsg::Send {
            to_address: bluechip_wallet.to_string(),
            amount: vec![Coin {
                denom: get_native_denom(&pool_info.pool_info.asset_infos)?,
                amount: leftover,
            }],
        }))
    };

    // Mark the reserve complete. The creation fee has now been
    // handled (covered at creation + any surplus remitted), so post-threshold
    // commits must NOT keep retaining bluechip toward the target. Pinning
    // `BLUECHIP_FEE_RESERVED` at the target makes `room == 0` in
    // `reserve_bluechip_fee` from here on, so every post-threshold commit
    // sends its full 1% bluechip fee to the wallet. (In the shortfall edge
    // `reserved < target`; pinning to the target still correctly stops
    // further retention — no funds move here, this is a bookkeeping flag.)
    crate::state::BLUECHIP_FEE_RESERVED.save(storage, &creation_fee)?;

    // Set IS_THRESHOLD_HIT only after all mint + seed work is scheduled.
    IS_THRESHOLD_HIT.save(storage, &true)?;
    crate::state::THRESHOLD_CROSSED_AT.save(storage, &env.block.time)?;

    let _ = (lp_fee, bluechip_wallet);
    Ok(ThresholdPayoutMsgs {
        factory_notify,
        reserve_remit,
        fee_swap,
    })
}

/// Messages that open the pool once the committer distribution is done:
/// the creator / protocol / pool-seed mints followed by the
/// `MsgCreateBalancerPool` SubMsg (its reply stores `POOL_ID`).
///
/// Everything is atomic: if the create fails the mints revert with it and
/// `PENDING_POOL_SEED` stays in place for a retry.
///
/// The creation fee was secured at crossing, but the chain's LIVE fee is
/// re-read here because it is what `x/gamm` will actually charge:
/// - native fee larger than the amount held → the difference comes out of
///   the OSMO seed (same rule the crossing applies);
/// - non-native fee the contract does not hold enough of (the fee was
///   raised or re-denominated between crossing and seeding) → fail with an
///   actionable error; anyone can bank-send the missing coins to this
///   contract and retry.
#[allow(clippy::too_many_arguments)]
pub fn build_pool_seed(
    storage: &mut dyn Storage,
    querier: &QuerierWrapper,
    env: &Env,
    pool_info: &PoolInfo,
    fee_info: &CommitFeeInfo,
    payout: &ThresholdPayoutAmounts,
    bluechip_wallet: &Addr,
    lp_fee: Decimal,
) -> Result<(Vec<CosmosMsg>, SubMsg, Option<CosmosMsg>), ContractError> {
    let pending = crate::state::PENDING_POOL_SEED.load(storage)?;
    let bluechip_denom = get_native_denom(&pool_info.pool_info.asset_infos)?;

    let live_fee: Option<Coin> = query_pool_creation_fee_coin(querier)
        .or_else(|| pending.fee_coin_held.clone())
        .filter(|c| !c.amount.is_zero());

    let mut seed_osmo = pending.seed_osmo;
    match &live_fee {
        None => {}
        Some(fee) if fee.denom == bluechip_denom => {
            let held = pending
                .fee_coin_held
                .as_ref()
                .filter(|c| c.denom == bluechip_denom)
                .map(|c| c.amount)
                .unwrap_or_default();
            seed_osmo = seed_osmo.saturating_sub(fee.amount.saturating_sub(held));
        }
        Some(fee) => {
            let held = querier
                .query_balance(env.contract.address.clone(), fee.denom.clone())
                .map(|c| c.amount)
                .unwrap_or_default();
            if held < fee.amount {
                return Err(ContractError::InvalidThresholdParams {
                    msg: format!(
                        "the pool-creation fee is now {}{} but this contract holds only {}; \
                         send the missing {} to {} and call ContinueDistribution again",
                        fee.amount, fee.denom, held, fee.denom, env.contract.address
                    ),
                });
            }
        }
    }
    if seed_osmo.is_zero() {
        return Err(ContractError::InvalidThresholdParams {
            msg: "pool-creation fee meets or exceeds the OSMO seed".to_string(),
        });
    }

    // Whatever part of the fee coin secured at crossing the chain will NOT
    // charge now (the fee was lowered, removed or re-denominated since) is
    // split by PROVENANCE: the `fee_from_seed` portion (a crossing-time
    // native-fee shortfall) came from committers' raise and is restored
    // to the seed; only the remainder is protocol fee revenue remitted
    // to the bluechip wallet. Without the split, a chain-governance fee
    // decrease between crossing and seeding would leak raise funds to
    // the protocol wallet.
    let fee_surplus_remit: Option<CosmosMsg> = match &pending.fee_coin_held {
        None => None,
        Some(held) => {
            let charged_now = live_fee
                .as_ref()
                .filter(|f| f.denom == held.denom)
                .map(|f| f.amount)
                .unwrap_or_default();
            let mut surplus = held.amount.saturating_sub(charged_now);
            if held.denom == bluechip_denom && !pending.fee_from_seed.is_zero() {
                let seed_restore = surplus.min(pending.fee_from_seed);
                seed_osmo = seed_osmo.checked_add(seed_restore)?;
                surplus = surplus.saturating_sub(seed_restore);
            }
            if held.denom != bluechip_denom {
                // Never promise more of a foreign coin than is actually here.
                let balance = querier
                    .query_balance(env.contract.address.clone(), held.denom.clone())
                    .map(|c| c.amount)
                    .unwrap_or_default();
                surplus = surplus.min(balance.saturating_sub(charged_now));
            }
            if surplus.is_zero() {
                None
            } else {
                Some(CosmosMsg::Bank(BankMsg::Send {
                    to_address: bluechip_wallet.to_string(),
                    amount: vec![Coin {
                        denom: held.denom.clone(),
                        amount: surplus,
                    }],
                }))
            }
        }
    };

    let pool_addr = &pool_info.pool_info.contract_addr;
    let mints = vec![
        mint_tokens(
            pool_addr,
            &pool_info.token_denom,
            &fee_info.creator_wallet_address,
            payout.creator_reward_amount,
        ),
        mint_tokens(
            pool_addr,
            &pool_info.token_denom,
            bluechip_wallet,
            payout.bluechip_reward_amount,
        ),
        // Minted to the pool contract in full; only `seed_creator` goes
        // into the pool, any remainder is the creator's earmarked excess.
        mint_tokens(
            pool_addr,
            &pool_info.token_denom,
            &env.contract.address,
            payout.pool_seed_amount,
        ),
    ];

    // Breaker reference = what is ACTUALLY seeded.
    crate::state::SEED_LIQUIDITY.save(storage, &(seed_osmo, pending.seed_creator))?;

    let create_pool = SubMsg::reply_on_success(
        create_balancer_pool_msg(
            pool_addr,
            &Coin {
                denom: bluechip_denom,
                amount: seed_osmo,
            },
            &Coin {
                denom: pool_info.token_denom.clone(),
                amount: pending.seed_creator,
            },
            lp_fee,
        ),
        REPLY_ID_CREATE_POOL,
    );

    crate::state::PENDING_POOL_SEED.remove(storage);
    Ok((mints, create_pool, fee_surplus_remit))
}

/// Build a TokenFactory `MsgMint` that mints `amount` of the creator
/// token `denom` and credits `recipient`. `pool_addr` is the pool
/// contract — the denom admin — which is the required `sender`.
pub fn mint_tokens(pool_addr: &Addr, denom: &str, recipient: &Addr, amount: Uint128) -> CosmosMsg {
    pool_core::osmosis_msgs::mint_msg(pool_addr, denom, amount, recipient)
}
