//! Creator-pool (commit-phase) state.
//!
//! Shared structs, Items, and constants — every item referenced by the
//! shared code paths in `pool_core` — live in `pool_core::state`. This
//! glob re-export preserves every existing `use crate::state::X;` import
//! in the creator-pool crate (and its tests) without touching call sites.
//!
//! Symbols re-exported from `pool_core::state` (non-exhaustive list, kept
//! here so a `grep` in this crate finds the definition site):
//!
//! Pool registry:
//! POOL_INFO, POOL_STATE, POOL_FEE_STATE, POOL_SPECS, POOL_ANALYTICS,
//! LIQUIDITY_POSITIONS, OWNER_POSITIONS, NEXT_POSITION_ID, POOL_PAUSED,
//! POOL_PAUSED_AUTO, EMERGENCY_WITHDRAWAL, PENDING_EMERGENCY_WITHDRAW,
//! EMERGENCY_DRAINED, EXPECTED_FACTORY, IS_THRESHOLD_HIT,
//! CREATOR_FEE_POT, USER_LAST_COMMIT
//!
//! Threshold-cross machinery:
//! POST_THRESHOLD_COOLDOWN_UNTIL_BLOCK, POST_THRESHOLD_COOLDOWN_BLOCKS,
//! STUCK_THRESHOLD_RECOVERY_WINDOW_SECONDS,
//! STUCK_DISTRIBUTION_RECOVERY_WINDOW_SECONDS,
//! MAX_CONSECUTIVE_DISTRIBUTION_FAILURES,
//! THRESHOLD_PAYOUT_{CREATOR,BLUECHIP,POOL,COMMIT_RETURN,TOTAL}_BASE_UNITS,
//! SECONDS_PER_DAY, DEFAULT_LP_FEE, MAX_LP_FEE, MIN_LP_FEE,
//! DEFAULT_SWAP_RATE_LIMIT_SECS, POOL_KIND_COMMIT,
//! POOL_COMMITS_QUERY_DEFAULT_LIMIT, POOL_COMMITS_QUERY_MAX_LIMIT,
//! MINIMUM_LIQUIDITY, EMERGENCY_WITHDRAW_DELAY_SECONDS
//!
//! Deposit-verify reply chain:
//! DEPOSIT_VERIFY_CTX, DEPOSIT_VERIFY_REPLY_ID
//!
//! Commit-phase-specific Items / structs / constants follow below.
pub use pool_core::state::*;

use cosmwasm_schema::cw_serde;
use cosmwasm_std::{Addr, Timestamp, Uint128};
use cw_storage_plus::{Item, Map};

// -- Commit-phase-only storage -------------------------------------------

/// Running total of GROSS (pre-fee) native base units committed to
/// the pool pre-threshold. This is the accumulator the threshold check
/// runs against.
pub const GROSS_NATIVE_COMMITTED: Item<Uint128> = Item::new("gross_native_committed");
/// Per-committer cumulative deposit/payment record.
pub const COMMIT_INFO: Map<&Addr, Committing> = Map::new("sub_info");
/// Running total of NET-of-fees bluechip that has actually entered the
/// pool's bank balance from threshold-contributing commits. Equals the
/// contract's bank balance for `bluechip_denom` at threshold-crossing
/// time, modulo the per-commit fee floor.
///
/// `trigger_threshold_payout` reads this directly as
/// `pools_bluechip_seed` with no recovery math — every commit handler
/// stores the post-fee amount and there is no second floor to
/// reconcile. Query responses (`PoolAnalyticsResponse.total_bluechip_raised`)
/// and the `total_bluechip_raised_after` event attribute also expose
/// this net value, so frontends displaying "X bluechip raised toward
/// goal" show the post-fee amount.
///
/// Storage key is `"bluechip_raised"` for cross-version compatibility.
pub const NATIVE_RAISED_FROM_COMMIT: Item<Uint128> = Item::new("bluechip_raised");
/// Per-committer NATIVE (gross, pre-fee) ledger; drained during
/// post-threshold distribution.
pub const COMMIT_LEDGER: cw_storage_plus::Map<&Addr, Uint128> =
    cw_storage_plus::Map::new("commit_native");
/// Incrementally-maintained count of DISTINCT committers ever recorded in
/// `COMMIT_LEDGER` toward the threshold. Bumped by exactly one the first
/// time each address appears in the ledger (pre-threshold funding commits
/// and the threshold-crossing commit alike); repeat commits from an
/// already-recorded address do NOT bump it. Initialised to `0` at
/// instantiate.
///
/// This replaces the O(n) `COMMIT_LEDGER.keys(..).count()` scan that used
/// to run inside the atomic threshold-crossing tx (and the admin recovery
/// path) purely to seed the INFORMATIONAL
/// `DistributionState.distributions_remaining`. Distribution TERMINATION is
/// still driven by ledger-emptiness — this counter is informational and is
/// read O(1) to size the initial `distributions_remaining`. It is not
/// decremented as the distribution drains the ledger; the ledger itself is
/// the ground truth for what remains.
pub const COMMITTER_COUNT: Item<u32> = Item::new("committer_count");
/// Re-entrancy/inflight flag set while a threshold-crossing commit is mid-execution.
pub const THRESHOLD_PROCESSING: Item<bool> = Item::new("threshold_processing");
/// Fixed split of creator-token amounts (committers, creator, protocol, pool).
pub const THRESHOLD_PAYOUT_AMOUNTS: Item<ThresholdPayoutAmounts> =
    Item::new("threshold_payout_amounts");
/// Block time at which this pool was instantiated. Starts the clock for
/// `WithdrawCommit`.
pub const POOL_CREATED_AT: Item<Timestamp> = Item::new("pool_created_at");

/// How long a pool must have existed, without crossing its threshold,
/// before committers may withdraw: 18 months (548 days).
pub const COMMIT_WITHDRAW_LOCK_SECONDS: u64 = 548 * 86_400;

/// Per-committer NET (post-fee) bluechip that entered the pool's bank
/// balance from their pre-threshold commits — the amount `WithdrawCommit`
/// refunds. `COMMIT_LEDGER` holds the matching GROSS amounts; the 1% + 5%
/// commit fees were paid out when each commit landed and are not held by
/// the pool, so they are not refundable. Sums to `NATIVE_RAISED_FROM_COMMIT`
/// while the pool is pre-threshold.
pub const COMMIT_NET_LEDGER: cw_storage_plus::Map<&Addr, Uint128> =
    cw_storage_plus::Map::new("commit_net_ledger");

/// Written at threshold crossing, removed when the native pool is created.
/// While present the pool has crossed but is NOT yet seeded: the creator,
/// protocol and pool-seed tokens are unminted and no native pool exists.
/// The seeding runs in the `ContinueDistribution` call that follows the
/// final distribution batch, so no one holds tradable supply (or has an
/// official pool to trade on) before every committer has been paid.
pub const PENDING_POOL_SEED: Item<PendingPoolSeed> = Item::new("pending_pool_seed");

#[cw_serde]
pub struct PendingPoolSeed {
    /// OSMO to seed, fixed at crossing (net raise, capped, less any
    /// native creation-fee shortfall).
    pub seed_osmo: Uint128,
    /// Creator tokens to seed, fixed at crossing.
    pub seed_creator: Uint128,
    /// The GAMM creation-fee coin the contract is holding for the deferred
    /// `MsgCreateBalancerPool`: bought by the crossing's fee swap when the
    /// fee is non-native, or the retained native amount otherwise. `None`
    /// when the chain charged no fee at crossing.
    pub fee_coin_held: Option<cosmwasm_std::Coin>,
    /// Portion of `fee_coin_held` that was funded by the SEED (the
    /// crossing-time shortfall on a native-denominated fee: committers'
    /// raise, not protocol revenue). If the chain fee drops before
    /// seeding, any fee leftover is restored to the seed up to this
    /// amount FIRST; only the remainder is protocol revenue remittable
    /// to the bluechip wallet. Zero on the cross-denom path (the swap is
    /// hard-clamped to the reserve, so the seed never funds the fee).
    /// `serde(default)` keeps any pre-field pending record parseable —
    /// defaulting to zero remits nothing extra (fail-safe: dust stays in
    /// the contract rather than seed funds leaking to the wallet).
    #[serde(default)]
    pub fee_from_seed: Uint128,
}

/// Cursor + accounting for the post-threshold distribution batch loop.
pub const DISTRIBUTION_STATE: Item<DistributionState> = Item::new("distribution_state");
/// Threshold target, max bluechip lock, and excess-lock duration.
pub const COMMIT_LIMIT_INFO: Item<CommitLimitInfo> = Item::new("commit_config");
/// Creator-side excess liquidity position created when raised bluechip exceeds the per-pool cap.
pub const CREATOR_EXCESS_POSITION: Item<CreatorExcessLiquidity> = Item::new("creator_excess");
/// Timestamp of the most recent threshold-crossing attempt; used by stuck-state recovery.
pub const LAST_THRESHOLD_ATTEMPT: Item<Timestamp> = Item::new("last_threshold_attempt");

/// Target uosmo amount of the native GAMM pool-creation fee that
/// the `x/gamm` module auto-charges when `MsgCreateBalancerPool` runs at
/// threshold-crossing. Threaded in from the factory config's
/// `gamm_pool_creation_fee.amount` via `PoolInstantiateMsg` and pinned at
/// instantiate. This is the ceiling for [`BLUECHIP_FEE_RESERVED`]: the
/// pool retains bluechip out of the protocol's 1% commit fee up to this
/// amount, so the creation fee is funded from the protocol's own fee
/// stream — NOT from the creator, and NOT from the AMM seed. Zero means the
/// gamm fee is waived (e.g. test environments) and no bluechip is retained.
pub const CREATION_FEE_RESERVE_TARGET: Item<Uint128> = Item::new("creation_fee_reserve_target");

/// Running total of bluechip (uosmo) retained IN THE POOL out of
/// the protocol's 1% commit fee toward [`CREATION_FEE_RESERVE_TARGET`].
/// Initialised to zero at instantiate. On every commit the 1% bluechip fee
/// is split: the portion needed to reach the target is added here and STAYS
/// in the pool (never bank-sent), the remainder flows to the live bluechip
/// wallet as before. At threshold-crossing this retained OSMO covers the
/// gamm creation fee; any leftover (`reserved - creation_fee`) is remitted
/// to the bluechip wallet. Bounded above by the target, so the retained
/// amount is always `<= CREATION_FEE_RESERVE_TARGET`.
pub const BLUECHIP_FEE_RESERVED: Item<Uint128> = Item::new("bluechip_fee_reserved");

/// `env.block.time` snapshotted at the moment threshold flipped (set
/// inside `trigger_threshold_payout` immediately after
/// `IS_THRESHOLD_HIT.save(true)`). Threaded into the
/// `NotifyThresholdCrossed` SubMsg payload so the factory records the
/// ORIGINAL crossing time, not the time the (possibly
/// retried-after-failure) notify finally lands. Read by
/// `execute_retry_factory_notify` to keep retries deterministic
/// regardless of delay.
///
/// Storage key is `"threshold_crossed_at"`.
pub const THRESHOLD_CROSSED_AT: Item<Timestamp> = Item::new("threshold_crossed_at");

/// Set to `true` when `NotifyThresholdCrossed` to the factory failed
/// via the `reply_on_error` path during a threshold-crossing commit.
///
/// All pool-side threshold state (`IS_THRESHOLD_HIT`, reserves,
/// committer distribution) still succeeds — only the factory's
/// `POOL_THRESHOLD_CROSSED` registry flag is pending. Any caller can
/// invoke
/// [`crate::msg::ExecuteMsg::RetryFactoryNotify`] to re-send the
/// notification; on success this flag is cleared by the reply
/// handler. Absence or `false` means "either never crossed threshold,
/// or factory notification already succeeded" — the pool's
/// `IS_THRESHOLD_HIT` disambiguates.
pub const PENDING_FACTORY_NOTIFY: Item<bool> = Item::new("pending_factory_notify");

/// Reply IDs for SubMsg dispatches. Kept sparse so future features can
/// slot in without renumbering.
pub const REPLY_ID_FACTORY_NOTIFY_INITIAL: u64 = 1;
pub const REPLY_ID_FACTORY_NOTIFY_RETRY: u64 = 2;
/// Reply id for the `MsgSetDenomMetadata` dispatched at instantiate.
/// Wired as `reply_on_error` and swallowed in the reply handler: denom
/// metadata is cosmetic (explorer/wallet display), so a failure to register
/// it must NEVER revert pool creation. 5 slots in below the swap/create
/// ids (3, 4) and well under the distribution-mint base.
pub const REPLY_ID_SET_DENOM_METADATA: u64 = 5;

/// Distribution-mint reply IDs occupy `[REPLY_ID_DISTRIBUTION_MINT_BASE,
/// u64::MAX]`. Each mint dispatched from `process_distribution_batch` (or
/// from `ClaimFailedDistribution`) bumps `NEXT_DIST_MINT_REPLY_ID` and uses
/// the resulting integer as its reply id, so per-mint failure isolation
/// can be wired without colliding with the existing factory-notify ids.
/// 1_000_000 is large enough that a runaway counter (would have to overflow
/// past u64::MAX) won't ever step on the low ids; sparseness leaves
/// headroom for future SubMsg features below the base.
pub const REPLY_ID_DISTRIBUTION_MINT_BASE: u64 = 1_000_000;

/// Monotonic counter used to allocate distribution-mint reply ids.
/// Starts from 0; the actual reply id used is
/// `REPLY_ID_DISTRIBUTION_MINT_BASE + counter`. Persisted across batches
/// so a re-entry on the same pool always observes a fresh id, never a
/// reused one (reuse would alias `PENDING_MINT_REPLIES` entries between
/// dispatches).
pub const NEXT_DIST_MINT_REPLY_ID: Item<u64> = Item::new("next_dist_mint_reply_id");

/// In-flight distribution-mint stash. Keyed by reply id (the same value
/// passed to `SubMsg::reply_always`). The reply handler reads + removes
/// the entry to learn which `(user, amount)` was being minted, then
/// either acknowledges the success or accumulates the amount into
/// `FAILED_MINTS` for the user to claim later.
///
/// Reply IDs are unique-per-mint AND per-pool (each pool has its own
/// `NEXT_DIST_MINT_REPLY_ID`). Same-id collisions across pools are
/// impossible because every pool runs its own contract instance with
/// its own storage namespace.
#[cw_serde]
pub struct PendingMint {
    pub user: Addr,
    pub amount: Uint128,
}

pub const PENDING_MINT_REPLIES: Map<u64, PendingMint> = Map::new("pending_mint_replies");

/// Per-user accumulator of distribution-mint amounts whose dispatch
/// failed (e.g., the recipient is a blocked or module address, or the
/// mint is otherwise rejected by the chain).
///
/// Without this map, a single failing recipient would have reverted the
/// entire batch tx and stalled the distribution. With it, the failing
/// recipient's mint is captured here while every other committer in the
/// batch is paid normally; the failed user can later call
/// `ClaimFailedDistribution` with an alternate recipient address to
/// retrieve their owed amount. Multiple failures across batches
/// accumulate (saturate-safe via `checked_add`).
///
/// Keyed by the originally-intended recipient (the committer), not the
/// claim recipient. This keeps the canonical entitlement tied to the
/// committer's address even if they claim to a different wallet.
pub const FAILED_MINTS: Map<&Addr, Uint128> = Map::new("failed_mints");

/// Permissionless self-recovery window for a stalled distribution.
/// After 7 days of no successful batch progress, ANY caller can invoke
/// `SelfRecoverDistribution` to restart the cursor — eliminating the
/// hard liveness dependency on the factory admin. The standard admin
/// path (`RecoverPoolStuckStates::StuckDistribution`) still works on
/// the shorter `STUCK_DISTRIBUTION_RECOVERY_WINDOW_SECONDS` (1h)
/// window for fast-path recovery.
///
/// 7 days is intentionally long enough that the admin's 1h window
/// has plenty of time to fire first, while still capping the
/// worst-case "all keepers AND the admin are unreachable" liveness
/// gap to a week. Tuning narrower would let opportunistic callers
/// race the admin during legitimate investigation periods; tuning
/// wider weakens the liveness guarantee for no further benefit.
pub const PUBLIC_DISTRIBUTION_RECOVERY_WINDOW_SECONDS: u64 = 7 * 86_400;

// There is no runtime pool-kind discriminator on the pool side: this
// wasm is the only pool contract, so the kind is implied by the binary
// itself. The `pool_kind` attribute emitted at instantiate exists for
// off-chain indexers, not for on-chain routing.

// -- Commit-phase-only constants -----------------------------------------

/// Default per-distribution gas estimate used to size batch dispatch.
pub const DEFAULT_ESTIMATED_GAS_PER_DISTRIBUTION: u64 = 50_000;
/// Default per-tx gas budget the batch sizer divides by `estimated_gas_per_distribution`.
pub const DEFAULT_MAX_GAS_PER_TX: u64 = 2_000_000;
/// Hard cap on distributions processed per `ContinueDistribution` call.
pub const MAX_DISTRIBUTIONS_PER_TX: u32 = 40;

/// Maximum wall-clock time between successful distribution batches before
/// the pool declares the distribution stalled and requires admin recovery
/// via `RecoverPoolStuckStates`. Sized for the worst case where the
/// distribution keeper is offline: a window of only a couple of hours
/// would leave almost no margin at the default 30-min poll interval and
/// risk bricking a pool on a brief keeper outage. 24h gives operators a
/// full day to react.
pub const DISTRIBUTION_STALL_TIMEOUT_SECONDS: u64 = 86_400;

/// Per-keeper rate limit on `ContinueDistribution`. Prevents a single
/// keeper (or a competing keeper losing the race) from same-block
/// spamming no-op tx that still cost ledger reads and gas. Each
/// `info.sender` must wait
/// [`CONTINUE_DISTRIBUTION_RATE_LIMIT_SECONDS`] between calls; another
/// address can still call sooner, so legitimate keepers rotating
/// through addresses (e.g. a multi-keeper service) aren't blocked.
///
/// Per-address tracker keyed on the caller. The map is append-only
/// with respect to addresses: every distinct keeper that has ever
/// called gets one entry, and entries are never pruned. Long-lived
/// popular pools accumulate one entry per distinct keeper address
/// forever. Storage growth is bounded by the size of the keeper
/// population (a few addresses for typical deployments) and is not
/// on any hot read path; opportunistic pruning can be added later
/// if a deployment ever shows real growth, but it's deliberately not
/// part of the current contract's scope.
pub const LAST_CONTINUE_DISTRIBUTION_AT: cw_storage_plus::Map<&Addr, u64> =
    cw_storage_plus::Map::new("last_continue_distribution_at");

/// 5 seconds between consecutive ContinueDistribution calls from the
/// same address. Tight enough to deflate same-block spam but loose
/// enough that a legitimate keeper polling at any reasonable cadence
/// (every block, every 30s, every 5min) is unaffected on the slow path.
pub const CONTINUE_DISTRIBUTION_RATE_LIMIT_SECONDS: u64 = 5;

// -- Commit-phase-only structs -------------------------------------------

#[cw_serde]
pub struct DistributionState {
    /// True while a distribution is in-flight; false after completion or recovery shutdown.
    pub is_distributing: bool,
    /// Total creator-token amount to be distributed across all committers.
    pub total_to_distribute: Uint128,
    /// Snapshot of total committed native at threshold-cross; denominator for share math.
    pub total_committed_native: Uint128,
    /// Cursor into COMMIT_LEDGER; next batch starts strictly after this key.
    pub last_processed_key: Option<Addr>,
    /// Advisory counter of remaining committers (ground truth is the ledger).
    pub distributions_remaining: u32,
    /// Adaptive estimate of gas consumed per distribution entry.
    pub estimated_gas_per_distribution: u64,
    /// Per-tx gas budget used to derive batch size.
    pub max_gas_per_tx: u64,
    /// Size of the last batch that completed successfully (for adaptive sizing).
    pub last_successful_batch_size: Option<u32>,
    /// Count of consecutive failed batches; triggers stall after threshold.
    pub consecutive_failures: u32,
    /// Block time when distribution started.
    pub started_at: Timestamp,
    /// Block time of the most recent successful batch (used by stall detection).
    pub last_updated: Timestamp,
    /// Running sum of creator-token rewards already minted across all
    /// processed batches. On the final batch we compare this against
    /// `total_to_distribute`; the difference is the per-user
    /// floor-division dust, which is then minted to the creator wallet
    /// in a single deterministic settlement so no minted-supply slot
    /// is left uncirculated. `#[serde(default)]` lets a stored record
    /// that lacks this field deserialize as zero; such an in-progress
    /// distribution completes with no retroactive dust settlement (the
    /// settlement gate in `process_distribution_batch` requires
    /// `distributed_so_far > 0`).
    #[serde(default)]
    pub distributed_so_far: Uint128,
}

#[cw_serde]
pub enum RecoveryType {
    StuckThreshold,
    StuckDistribution,
    StuckReentrancyGuard,
    Both,
}

#[cw_serde]
pub struct Committing {
    /// Pool this commit history is associated with.
    pub pool_contract_address: Addr,
    /// Address that owns this committing record.
    pub committer: Addr,
    /// Cumulative native value committed by this address (gross,
    /// pre-fee — byte-identical to `total_paid_bluechip`, kept for
    /// response-shape stability).
    pub total_paid_native: Uint128,
    /// Cumulative GROSS-of-fees native bluechip committed by this
    /// address — i.e. the `asset.amount` from each commit before the
    /// commit-fee bluechip + creator splits are taken out. This is the
    /// committer's-perspective spend, not the pool-seed-perspective
    /// receipt. The two perspectives diverge by the commit-fee total
    /// per commit:
    ///
    /// - `Committing.total_paid_bluechip` (this field): user spent X
    /// (matches user wallet outflow, what a frontend should show
    /// under "your contribution").
    /// - `NATIVE_RAISED_FROM_COMMIT` (pool-level): pool received
    /// `X * (1 - bluechip_fee - creator_fee)` (matches the bluechip
    /// side of the eventual AMM seed; what `trigger_threshold_payout`
    /// consumes).
    ///
    /// Both views are correct from their own perspectives. The pool-level
    /// "raised toward threshold" total emitted in commit response
    /// attributes (`total_bluechip_raised_after`) reports the NET value
    /// — so a $25,000 threshold pool actually shows ~$23,500 of bluechip
    /// "raised toward goal" at threshold-cross. Per-user `total_paid_*`
    /// reflects gross spend so the user-facing accounting stays
    /// consistent with their wallet.
    pub total_paid_bluechip: Uint128,
    /// Block time of the most recent commit by this address.
    pub last_committed: Timestamp,
    /// Native bluechip on the most recent commit (for rate-limiting/UX).
    /// GROSS, matching `total_paid_bluechip` — see that field's doc for
    /// the gross-vs-net distinction.
    pub last_payment_bluechip: Uint128,
    /// Native value of the most recent commit.
    pub last_payment_native: Uint128,
}

#[cw_serde]
pub struct ThresholdPayoutAmounts {
    /// Creator-token amount minted to the creator wallet at threshold-cross.
    pub creator_reward_amount: Uint128,
    /// Creator-token amount minted to the Bluechip wallet at threshold-cross.
    pub bluechip_reward_amount: Uint128,
    /// Creator-token amount minted to seed the AMM reserves.
    pub pool_seed_amount: Uint128,
    /// Creator-token amount minted to fund the post-threshold committer distribution.
    pub commit_return_amount: Uint128,
}

/// Default minimum pre-threshold commit: 115 OSMO (base units, 6 decimals —
/// ~$4–5 at 2026 prices). An anti-dust floor: pre-threshold commits create
/// `COMMIT_LEDGER` entries that the post-crossing distribution must walk, so
/// the floor bounds how cheaply an attacker can bloat that queue. Used at
/// pool instantiate; admin-tunable per-pool via the standard 48h
/// `ProposeConfigUpdate` flow on the factory.
pub const DEFAULT_MIN_COMMIT_NATIVE_PRE_THRESHOLD: Uint128 = Uint128::new(115_000_000);
/// Default minimum post-threshold commit: 25 OSMO (base units). Looser than
/// pre-threshold because post-threshold commits are AMM swaps that don't add
/// to `COMMIT_LEDGER` and therefore can't bloat the distribution queue; the
/// lower floor preserves UX for small trades.
pub const DEFAULT_MIN_COMMIT_NATIVE_POST_THRESHOLD: Uint128 = Uint128::new(25_000_000);
/// Inclusive upper bound on either commit-floor knob: 25,000 OSMO (base
/// units). Sized to be far above any plausible legitimate floor while
/// preventing an admin (or compromised admin key) from setting the floor so
/// high that the pool effectively rejects all commits. The factory's
/// `PoolConfigUpdate::validate()` and the pool's apply path both enforce this.
pub const MAX_MIN_COMMIT_NATIVE: Uint128 = Uint128::new(25_000_000_000);

fn default_min_commit_native_pre_threshold() -> Uint128 {
    DEFAULT_MIN_COMMIT_NATIVE_PRE_THRESHOLD
}
fn default_min_commit_native_post_threshold() -> Uint128 {
    DEFAULT_MIN_COMMIT_NATIVE_POST_THRESHOLD
}

#[cw_serde]
pub struct CommitLimitInfo {
    /// Native-denominated threshold target (base units of the chain's
    /// native asset, 6 decimals): once total GROSS native committed reaches
    /// this, the pool seeds. No oracle values a commit — its value toward
    /// the threshold is its attached amount. (The fee-route TWAP the
    /// factory reads in `CommitContext` budgets only the GAMM creation-fee
    /// swap; see `commit.rs`.)
    pub commit_amount_for_threshold_native: Uint128,
    /// Max native bluechip locked into pool reserves; remainder becomes creator excess.
    pub max_bluechip_lock_per_pool: Uint128,
    /// Lock duration (days) on the creator-excess liquidity position.
    pub creator_excess_liquidity_lock_days: u64,
    /// Per-pool minimum pre-threshold commit in native base units.
    /// Initialised to `DEFAULT_MIN_COMMIT_NATIVE_PRE_THRESHOLD` at
    /// instantiate; tunable through `PoolConfigUpdate.min_commit_native_pre_threshold`.
    /// `#[serde(default = ...)]` lets a stored record that lacks this
    /// field deserialize as the launch default — purely defensive,
    /// since v1 chain state always includes it.
    #[serde(default = "default_min_commit_native_pre_threshold")]
    pub min_commit_native_pre_threshold: Uint128,
    /// Per-pool minimum post-threshold commit in native base units.
    /// Same shape as `min_commit_native_pre_threshold`.
    #[serde(default = "default_min_commit_native_post_threshold")]
    pub min_commit_native_post_threshold: Uint128,
}

/// Time-locked creator entitlement to the RAW excess coins held by the
/// contract (OSMO from crossing; tokens once the pool has been seeded).
///
/// When the raised bluechip exceeds `max_bluechip_lock_per_pool`, the pool
/// is seeded with only `max_bluechip_lock` OSMO + the non-earmarked
/// creator tokens; the excess bluechip and the proportional excess creator
/// tokens REMAIN in the contract's bank balance, earmarked here. After
/// `unlock_time` the creator claims these exact raw amounts via
/// `ClaimCreatorExcessLiquidity` — a `BankMsg::Send` of `bluechip_amount`
/// (bluechip denom) + `token_amount` (creator denom). No LP-share math is
/// involved.
#[cw_serde]
pub struct CreatorExcessLiquidity {
    /// Creator wallet entitled to claim the excess once unlocked.
    pub creator: Addr,
    /// Raw bluechip earmarked for the creator (`raised -
    /// max_bluechip_lock_per_pool`). Held in the contract's bank balance.
    pub bluechip_amount: Uint128,
    /// Raw creator tokens earmarked for the creator
    /// (`pool_seed_amount * excess_bluechip / raised`). Held in the
    /// contract's bank balance (minted to the contract in full, only the
    /// non-earmarked remainder was seeded into the pool).
    pub token_amount: Uint128,
    /// Earliest block time at which the creator may claim this excess.
    pub unlock_time: Timestamp,
}
