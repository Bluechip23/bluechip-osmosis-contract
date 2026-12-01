//! Creator-pool (commit-phase) wire-format types.
//!
//! Shared types (response structs, CommitFeeInfo, PoolConfigUpdate,
//! CommitStatus) live in `pool_core::msg` and are
//! re-exported below so every existing `use crate::msg::X;` import in
//! the creator-pool crate resolves unchanged.
//!
//! Per-contract types — the ExecuteMsg / QueryMsg / MigrateMsg /
//! PoolInstantiateMsg enums and the commit-only response types
//! (FactoryNotifyStatusResponse, PoolCommitResponse, CommitterInfo,
//! LastCommittedResponse) — stay here.
pub use pool_core::msg::*;

use crate::asset::{TokenInfo, TokenType};
use crate::state::RecoveryType;
// Schema-only refs: cited only by `#[returns(...)]` on QueryMsg
// variants. The QueryResponses derive consumes them but rustc still
// flags them as unused without this allow.
use cosmwasm_schema::{cw_serde, QueryResponses};
use cosmwasm_std::{Addr, Binary, Decimal, Timestamp, Uint128};
#[allow(unused_imports)]
use {
    crate::state::{Committing, PoolDetails},
    pool_factory_interfaces::{AllPoolsResponse, PoolStateResponseForFactory},
};

// Unknown fields are REJECTED on every variant. `cw_serde` on its own
// ignores them, so a misspelt optional field — `transaction_deadline`,
// `max_spread`, `to`, `recipient` — would be dropped without an error and
// the caller would get no protection and no warning. With
// `deny_unknown_fields` such a message fails to parse and the transaction
// reverts before any funds move.
//
// Every sender in this workspace emits only the fields declared here: the
// factory's admin forwards (`PoolAdminMsg`, `UpdateConfigFromFactory`) and
// the router's `PoolSwapExecuteMsg::SimpleSwap`. Their exact wire shapes are
// pinned in `testing::msg_wire_tests`, so a new field on a variant has to be
// added here before any caller can send it.
//
// Deliberately NOT applied to the other message enums:
// - `MigrateMsg`: a migrate that fails reverts the factory's whole upgrade
//   batch, so nothing that can fail on parsing is added to that path.
// - `QueryMsg` / `PoolInstantiateMsg`: read-only, or sent only by the
//   factory with a fixed shape; neither carries a caller safety field.
#[cw_serde]
#[serde(deny_unknown_fields)]
pub enum ExecuteMsg {
    // The creator token is a native TokenFactory denom, so selling it is a
    // normal `SimpleSwap` with the creator denom attached as funds.
    SimpleSwap {
        offer_asset: TokenInfo,
        belief_price: Option<Decimal>,
        max_spread: Option<Decimal>,
        #[serde(default)]
        allow_high_max_spread: Option<bool>,
        to: Option<String>,
        transaction_deadline: Option<Timestamp>,
    },
    UpdateConfigFromFactory {
        update: PoolConfigUpdate,
    },
    RecoverStuckStates {
        recovery_type: RecoveryType,
    },
    ContinueDistribution {},
    Pause {},
    Unpause {},
    EmergencyWithdraw {},
    Commit {
        asset: TokenInfo,
        transaction_deadline: Option<Timestamp>,
        belief_price: Option<Decimal>,
        max_spread: Option<Decimal>,
    },
    // Time-locked release of the creator's RAW excess coins earmarked at
    // threshold crossing (see `CreatorExcessLiquidity`). Sends the raw
    // `bluechip_amount` + `token_amount` to the creator once `unlock_time`
    // has passed. Claimable even after an emergency drain.
    ClaimCreatorExcessLiquidity {
        #[serde(default)]
        transaction_deadline: Option<Timestamp>,
    },
    // Re-sends NotifyThresholdCrossed to the factory when the initial
    // notification during threshold-crossing failed and PENDING_FACTORY_NOTIFY
    // is set. Anyone can call: factory's POOL_THRESHOLD_CROSSED
    // idempotency check gates double-processing, so at worst a stray
    // caller burns gas on a no-op. Clears the pending flag on
    // successful reply.
    RetryFactoryNotify {},
    CancelEmergencyWithdraw {},

    // Permissionless distribution restart for the catastrophic case where
    // the admin path is unavailable for an extended period. Available
    // only after PUBLIC_DISTRIBUTION_RECOVERY_WINDOW_SECONDS (7 days)
    // since the last successful batch — the admin's 1h window has many
    // chances to fire first. Restarts the cursor at None and resets
    // failure counters; preserves `distributed_so_far` so dust settlement
    // still mints exactly the post-distribution residual.
    SelfRecoverDistribution {},

    // Withdraw a failed distribution mint. Caller must have a
    // non-zero entry in FAILED_MINTS (the original committer address).
    // Optional `recipient` lets the user route the claim to a fresh
    // wallet — useful when the original recipient is the reason the mint
    // failed (e.g., a blocked or module address). Defaults to
    // `info.sender` so the simple case requires no parameters.
    //
    // Mint is dispatched as a reply_always SubMsg using the same
    // isolation harness as the bulk distribution path: if it fails again
    // (e.g., the alternate recipient is also blocked) the amount is
    // re-stashed into FAILED_MINTS under the original committer address
    // so they can try again with yet another recipient.
    //
    // After an emergency drain this also pays the caller's own
    // still-unprocessed COMMIT_LEDGER row (one-shot, same pro-rata
    // formula as the batch loop), since the batch loop never runs again
    // on a drained pool.
    ClaimFailedDistribution {
        recipient: Option<String>,
    },
    // Withdraw the caller's commit from a pool that has NOT crossed its
    // threshold, once the pool has existed for 18 months. Refunds the
    // caller's net (post-fee) contribution, subtracts their gross
    // contribution from the pool's committed total, and removes them from
    // the ledger. One-shot per committer; closed for good once the pool
    // crosses. Takes no funds.
    WithdrawCommit {},
}

#[cw_serde]
pub enum MigrateMsg {
    /// Tune `PoolSpecs.lp_fee` to `new_fees`. Accepted range:
    /// `MIN_LP_FEE` (0.1% / `Decimal::permille(1)`) up to
    /// `MAX_LP_FEE` (10% / `Decimal::percent(10)`) inclusive. Values
    /// outside this range are rejected at runtime with
    /// `ContractError::LpFeeOutOfRange`. The schema accepts any
    /// `Decimal` so client tooling that wants to encode the bounds
    /// must do so out-of-band; the runtime gate is authoritative.
    UpdateFees { new_fees: Decimal },
    /// No-op variant. Bumps the cw2 stored version on a successful
    /// migrate without touching any other state. Use when the only
    /// change between releases is the wasm code id.
    UpdateVersion {},
}

#[cw_serde]
#[derive(QueryResponses)]
pub enum QueryMsg {
    #[returns(PoolDetails)]
    Pair {},
    #[returns(ConfigResponse)]
    Config {},
    #[returns(SimulationResponse)]
    Simulation { offer_asset: TokenInfo },
    #[returns(FeeInfoResponse)]
    FeeInfo {},
    #[returns(CommitStatus)]
    IsFullyCommited {},
    #[returns(Option<Committing>)]
    CommittingInfo { wallet: String },
    #[returns(PoolCommitResponse)]
    PoolCommits {
        pool_contract_address: Addr,
        min_payment_native: Option<Uint128>,
        after_timestamp: Option<u64>,
        start_after: Option<String>,
        limit: Option<u32>,
    },
    #[returns(PoolStateResponse)]
    PoolState {},
    #[returns(PoolFeeStateResponse)]
    FeeState {},
    // NOTE: the canonical wire name carries an on-chain typo
    // ("last_commited"). The serde alias also accepts the correct
    // spelling so new clients don't have to ship the typo; renaming
    // outright would break every deployed integration.
    #[returns(LastCommittedResponse)]
    #[serde(alias = "last_committed")]
    LastCommited { wallet: String },
    #[returns(PoolInfoResponse)]
    PoolInfo {},
    #[returns(PoolAnalyticsResponse)]
    Analytics {},
    #[returns(PoolStateResponseForFactory)]
    GetPoolState {},
    #[returns(AllPoolsResponse)]
    GetAllPools {},
    #[returns(pool_factory_interfaces::IsPausedResponse)]
    IsPaused {},
    // Reports whether a NotifyThresholdCrossed-to-factory notification
    // is pending retry (see PENDING_FACTORY_NOTIFY / RetryFactoryNotify).
    // Useful for keepers and ops dashboards watching for stuck pools.
    #[returns(FactoryNotifyStatusResponse)]
    FactoryNotifyStatus {},
    // Reports the live state of post-threshold committer payouts so admin
    // dashboards can detect a stalled distribution. Returns `None` when
    // no distribution is active (pre-threshold, or fully completed and
    // cleaned up). Returns `Some(...)` with a computed `is_stalled` flag
    // (true when the per-pool 24h DISTRIBUTION_STALL_TIMEOUT_SECONDS has
    // elapsed since the last batch advanced).
    #[returns(Option<DistributionStateResponse>)]
    DistributionState {},
    // Creator-earnings rollup for dashboards: the locked
    // excess-liquidity claim if one exists (with a `claimable_now` flag
    // computed against block time, emptied by
    // `ExecuteMsg::ClaimCreatorExcessLiquidity`) and threshold-crossing
    // context. (The old per-commit fee pot and `ClaimCreatorFees` no
    // longer exist — creator fees are transferred directly at commit
    // time.)
    // Everything here is already public state — this just saves
    // explorers a raw-storage crawl and gives the creator wallet one
    // call to render an earnings panel.
    #[returns(CreatorEarningsResponse)]
    CreatorEarnings {},
    // The native Osmosis GAMM pool id this contract seeded after the
    // distribution (learned from the MsgCreateBalancerPool reply). `None`
    // until then. Frontends use this to route users' own liquidity
    // add/remove (MsgJoinPool / MsgExitPool) at the native pool and to
    // resolve the LP-share denom `gamm/pool/{id}` for balance display —
    // third-party LP lives on the native pool, not in this contract.
    #[returns(NativePoolIdResponse)]
    NativePoolId {},
    // Emergency-withdraw status: whether a drain is armed (and when it
    // becomes executable / expires) and whether the pool has been drained.
    #[returns(EmergencyWithdrawStatusResponse)]
    EmergencyWithdrawStatus {},
    // When commit withdrawals unlock for this pool and, if `wallet` is
    // given, what that wallet would get back.
    #[returns(CommitWithdrawInfoResponse)]
    CommitWithdrawInfo { wallet: Option<String> },
}

#[cw_serde]
pub struct CommitWithdrawInfoResponse {
    /// Pool creation time + 18 months.
    pub unlock_time: Timestamp,
    /// True when a withdrawal would be accepted right now: the unlock time
    /// has passed and the pool has not crossed its threshold.
    pub withdrawals_open: bool,
    /// The wallet's gross amount counted toward the threshold (zero when no
    /// wallet was given or it has no commit).
    pub committed: Uint128,
    /// What `WithdrawCommit` would send the wallet: its net contribution
    /// after the commit fees that were already paid out.
    pub refundable: Uint128,
}

#[cw_serde]
pub struct EmergencyWithdrawStatusResponse {
    /// Set while a withdraw is armed: the drain is executable from this time.
    pub pending_effective_after: Option<Timestamp>,
    /// Set while a withdraw is armed: after this time the armed withdraw can
    /// no longer be executed and must be cancelled and re-initiated.
    pub pending_expires_at: Option<Timestamp>,
    /// True once the pool has been drained (terminal).
    pub drained: bool,
}

#[cw_serde]
pub struct NativePoolIdResponse {
    /// GAMM pool id, or None while the pool is still pre-threshold.
    pub pool_id: Option<u64>,
    /// Convenience: the LP-share denom (`gamm/pool/{id}`) when seeded.
    pub lp_share_denom: Option<String>,
}

#[cw_serde]
pub struct CreatorEarningsResponse {
    /// Creator wallet configured at instantiation — the recipient of
    /// every claim path below.
    pub creator_wallet_address: Addr,
    /// Locked excess-liquidity claim created at threshold crossing when
    /// the seeded bluechip exceeded `max_bluechip_lock_per_pool`.
    /// `None` when no excess exists or it was already claimed.
    pub excess: Option<CreatorExcessEarningsResponse>,
    pub is_threshold_hit: bool,
    /// Block time at which the threshold flipped. `None` pre-threshold.
    pub threshold_crossed_at: Option<Timestamp>,
}

#[cw_serde]
pub struct CreatorExcessEarningsResponse {
    /// Raw bluechip earmarked for the creator (claimed as-is after unlock).
    pub bluechip_amount: Uint128,
    /// Raw creator tokens earmarked for the creator (claimed as-is after unlock).
    pub token_amount: Uint128,
    pub unlock_time: Timestamp,
    /// True once block time has reached `unlock_time`.
    pub claimable_now: bool,
}

#[cw_serde]
pub struct DistributionStateResponse {
    pub is_distributing: bool,
    pub distributions_remaining: u32,
    pub last_processed_key: Option<Addr>,
    pub started_at: Timestamp,
    pub last_updated: Timestamp,
    /// Block-time seconds since `last_updated` advanced. Computed at
    /// query time so dashboards don't have to do their own block-time
    /// math.
    pub seconds_since_update: u64,
    /// True when `seconds_since_update > DISTRIBUTION_STALL_TIMEOUT_SECONDS`.
    /// The on-chain handler (`process_distribution_batch`) will reject
    /// every keeper call with `"Distribution timeout - requires manual
    /// recovery"` while this flag is true; admin should call
    /// `RecoverPoolStuckStates::StuckDistribution` to reset the cursor.
    pub is_stalled: bool,
    pub consecutive_failures: u32,
    pub total_to_distribute: Uint128,
    pub total_committed_native: Uint128,
    /// Running sum of creator-token rewards already minted across
    /// processed batches. Lets dashboards compute the residual dust
    /// (`total_to_distribute - distributed_so_far`) that will be
    /// settled to the creator wallet on the final batch.
    pub distributed_so_far: Uint128,
}

#[cw_serde]
pub struct FactoryNotifyStatusResponse {
    pub pending: bool,
}

/// Instantiate message dispatched by the factory to a freshly created pool
/// wasm.
///
/// Flat struct — this is the only pool wasm, so `instantiate` only ever
/// receives this shape. The factory sends it directly via
/// `WasmMsg::Instantiate { code_id: create_pool_wasm_contract_id, ... }`.
#[cw_serde]
pub struct PoolInstantiateMsg {
    pub pool_id: u64,
    /// The pool pair. Index 0 MUST be the bluechip `Native` side. Index 1
    /// is a `CreatorToken` PLACEHOLDER (its denom is ignored) — the pool
    /// creates its own TokenFactory denom at instantiate from `subdenom`
    /// and overwrites this slot with `CreatorToken { denom }`.
    pub pool_token_info: [TokenType; 2],
    pub used_factory_addr: Addr,
    pub threshold_payout: Option<Binary>,
    pub commit_fee_info: CommitFeeInfo,
    /// Commit threshold, denominated in native base units (6 decimals).
    pub commit_threshold_limit_native: Uint128,
    /// TokenFactory subdenom for the creator token. The pool creates
    /// `factory/{pool_contract_addr}/{subdenom}` at instantiate and
    /// becomes its denom admin.
    pub subdenom: String,
    /// Creator-chosen token display name / ticker / decimals. Used at
    /// instantiate to register bank denom `Metadata` (`MsgSetDenomMetadata`)
    /// so explorers/wallets render the creator's name and the 6-decimal
    /// scaling instead of the raw `factory/{addr}/{sub}` micro-denom.
    /// `#[serde(default)]` keeps pre-this-field create messages valid; when
    /// `token_symbol` is empty the pool skips metadata registration.
    #[serde(default)]
    pub token_name: String,
    #[serde(default)]
    pub token_symbol: String,
    #[serde(default)]
    pub token_decimals: u8,
    pub max_bluechip_lock_per_pool: Uint128,
    pub creator_excess_liquidity_lock_days: u64,
    /// uosmo amount of the native GAMM pool-creation fee, set by the
    /// factory from its `gamm_pool_creation_fee.amount` config. Pinned at
    /// instantiate into `CREATION_FEE_RESERVE_TARGET`; the pool retains this
    /// much bluechip out of the protocol's 1% commit fee to cover the fee the
    /// `x/gamm` module charges when the pool is created. Zero disables the
    /// reserve (gamm fee waived). `#[serde(default)]` keeps pre-this-field
    /// factory create messages deserializing with a zero (disabled) reserve.
    #[serde(default)]
    pub gamm_pool_creation_fee_amount: Uint128,
}

#[cw_serde]
pub struct PoolCommitResponse {
    /// Number of `committers` entries in THIS page after filtering by
    /// `pool_contract_address` / `min_payment_native` / `after_timestamp`
    /// and capping at `limit`. NOT a pre-filter total — paginating
    /// callers should treat `committers.len() < limit` as the
    /// end-of-data signal rather than relying on this field.
    pub page_count: u32,
    pub committers: Vec<CommitterInfo>,
}

#[cw_serde]
pub struct CommitterInfo {
    pub wallet: String,
    pub last_payment_bluechip: Uint128,
    pub last_payment_native: Uint128,
    pub last_committed: Timestamp,
    pub total_paid_native: Uint128,
    pub total_paid_bluechip: Uint128,
}

#[cw_serde]
pub struct LastCommittedResponse {
    pub has_committed: bool,
    pub last_committed: Option<Timestamp>,
    pub last_payment_bluechip: Option<Uint128>,
    pub last_payment_native: Option<Uint128>,
}
