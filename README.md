# BlueChip

**Fund a creator. Get their token. Trade it on Osmosis.**

BlueChip lets a community launch a token for a creator: a musician, a
streamer, a writer, a project. Supporters pay OSMO into the creator's pool.
When the pool reaches its goal, every supporter receives the creator's
token, the creator is paid, and the token starts trading on Osmosis.

It runs entirely on the Osmosis blockchain as a set of smart contracts (the
code in this repository). Nobody holds the money in a bank account; the
rules below are enforced by the code.

> **Live on Osmosis mainnet since December 2026.** Contract addresses are in
> [The live deployment](#the-live-deployment).

This README has two parts:

- **[Part 1 — How BlueChip works](#part-1--how-bluechip-works)**, in plain
  English. No coding knowledge needed.
- **[Part 2 — Technical reference](#part-2--technical-reference)**: the exact
  rules, code, queries, constants and deployment, for developers and
  reviewers.

---

## Contents

**Part 1 — How BlueChip works**

- [The short version](#the-short-version)
- [Words you'll see](#words-youll-see)
- [How a launch works, step by step](#how-a-launch-works-step-by-step)
- [Where the money and tokens go](#where-the-money-and-tokens-go)
- [If you're a supporter](#if-youre-a-supporter)
- [If you're a creator](#if-youre-a-creator)
- [If you want to buy or sell the token](#if-you-want-to-buy-or-sell-the-token)
- [If you want to provide liquidity](#if-you-want-to-provide-liquidity)
- [What keeps your money safe, and the limits](#what-keeps-your-money-safe-and-the-limits)
- [Common questions](#common-questions)
- [Where to use BlueChip](#where-to-use-bluechip)
- [The live deployment](#the-live-deployment)

**Part 2 — Technical reference**

- [Contracts](#contracts) · [How OSMO is used](#how-osmo-is-used) ·
  [Lifecycle](#lifecycle) · [Who owns the initial liquidity?](#who-owns-the-initial-liquidity-no-one) ·
  [How the liquidity pool is paid for](#how-the-liquidity-pool-is-paid-for) ·
  [Threshold overshoot](#threshold-overshoot-the-crossing-commit-is-capped) ·
  [Excess liquidity](#excess-liquidity-above-the-lock-cap) ·
  [Sandwich / MEV protection](#sandwich--mev-protection) ·
  [Other protections](#other-protections) ·
  [The fee-route TWAP](#the-fee-route-twap-the-only-price-that-values-anything) ·
  [What the pool reads from the chain](#what-the-pool-reads-from-the-chain) ·
  [Token economics](#token-economics) ·
  [Who can do what, and how fast](#who-can-do-what-and-how-fast) ·
  [Batched distribution](#batched-distribution) · [Key queries](#key-queries) ·
  [Key constants](#key-constants) · [How this is validated](#how-this-is-validated) ·
  [Development](#development) · [Links](#links)

---

# Part 1 — How BlueChip works

## The short version

Think of it as crowdfunding where the reward is the creator's token.

1. **A creator pool opens** with a funding goal of **500,000 OSMO**.
2. **Supporters chip in** OSMO. This is called a *commit*. The minimum is
   115 OSMO.
3. **The goal is reached.** Nothing can be traded yet.
4. **Every supporter receives tokens**, in proportion to what they put in.
   500,000 tokens are shared between them.
5. **Trading opens.** The money raised and more of the creator's tokens go
   into a trading pool on Osmosis, and anyone can buy, sell, or add
   liquidity.

If a pool never reaches its goal, supporters can take back 94% of what they
put in once the pool is 18 months old.

```
 1. CREATE      2. FUND            3. GOAL REACHED     4. PAY SUPPORTERS    5. TRADING OPENS
 creator pool → supporters      →  no more funding  →  tokens sent out   →  Osmosis pool created,
 is set up      commit OSMO        commits counted     in batches           buy / sell / add liquidity
```

---

## Words you'll see

| Word | What it means |
|---|---|
| **OSMO** | The Osmosis blockchain's own currency. Everything in BlueChip is paid in OSMO. |
| **Creator pool** | One creator's BlueChip contract. It collects commits, tracks the goal, pays supporters, and later runs trades. Every creator has their own. |
| **Commit** | Sending OSMO to a creator pool. Before the goal, it funds the launch. After the goal, it buys the token. |
| **Goal** (or *threshold*) | How much OSMO a pool must raise before its token launches: 500,000 OSMO for pools created under the current settings. |
| **Creator token** | The token a pool creates for its creator. Each pool has exactly 1,200,000 of them. |
| **Trading pool** | A standard Osmosis pool holding OSMO and the creator token, where people trade one for the other. BlueChip creates it automatically. Developers call it the *GAMM pool* or *native pool*. |
| **Liquidity** | The OSMO and tokens sitting in the trading pool that make trading possible. People who add liquidity are *liquidity providers* (LPs) and earn a share of trading fees. |
| **Slippage** | How far the price is allowed to move between when you click and when your trade happens. If it moves further, the trade is cancelled. |
| **Keeper** | An automated helper that sends supporters their tokens. Anyone can do its job; it has no special powers. |
| **Factory** | The main BlueChip contract that creates creator pools and keeps the official list of them. |
| **Multisig** | A wallet that needs several people to sign before it can act. The BlueChip admin is a multisig. |

---

## How a launch works, step by step

### Step 1 — A creator pool is created

Anyone can create a pool. It costs a 1 OSMO fee, and one wallet can create
at most one pool an hour. The creator picks the token's **name** and
**symbol**. Everything else (the goal, the fees, how tokens are split) comes
from BlueChip's settings at that moment and is **fixed for that pool
forever**, even if BlueChip changes its settings later.

The wallet that creates the pool becomes the **creator wallet** for good.
It receives the creator's fees and tokens, and nothing can change it later.

### Step 2 — Supporters fund it

Supporters commit OSMO. On every commit:

- **1%** goes to BlueChip (part of it is set aside to pay Osmosis's fee for
  creating the trading pool later),
- **5%** goes straight to the creator, right away,
- **94%** stays in the pool, to become the trading pool's starting
  liquidity.

The **whole** commit counts toward the goal and toward your share of the
tokens. Commit 1,000 OSMO and 1,000 OSMO counts, even though 60 OSMO went
to fees.

The minimum commit is **115 OSMO**. A wallet can commit at most once every
13 seconds (this only stops accidental double-clicks and spam). **A commit
cannot be cancelled.** The only way back is the
[18-month rule](#if-the-goal-is-never-reached).

### Step 3 — The goal is reached

The commit that reaches the goal only counts what is needed. Say 400 OSMO
is left to raise and you send 1,000: 400 counts, the other 600 comes
straight back to you, and fees are only charged on the 400. (In a rare
case, a sliver of the extra is kept toward the trading pool's creation
fee; see [overshoot](#threshold-overshoot-the-crossing-commit-is-capped).)

At this moment **no tokens exist yet and nothing can be traded**. The pool
records the final list of supporters and gets ready to pay them.

### Step 4 — Supporters are paid

The pool creates each supporter's tokens and sends them out, 40 supporters
per transaction. A keeper does this automatically, and anyone else can
trigger it too. You don't need to do anything to receive yours.

**Trading cannot start until every supporter has been paid.** Until then
there is no trading pool, and the creator and BlueChip hold no tokens. So
nobody, the creator included, can sell before the supporters have theirs.

### Step 5 — Trading opens

Right after the last supporter is paid, one transaction:

- gives the creator **325,000** tokens,
- gives BlueChip **25,000** tokens,
- puts the raised OSMO and **350,000** tokens into a brand-new **Osmosis
  trading pool**.

From then on anyone can buy, sell, or add liquidity, on BlueChip or in any
Osmosis app. If anything in that transaction fails, all of it is undone and
it can be tried again.

---

## Where the money and tokens go

For a pool that raises its full 500,000 OSMO goal:

**The OSMO**

| | Amount |
|---|---|
| Supporters commit | 500,000 OSMO |
| BlueChip fee (1%), part of it used for the trading pool's creation fee | 5,000 OSMO |
| Creator fee (5%), paid to the creator as each commit arrives | 25,000 OSMO |
| **Goes into the trading pool** | **470,000 OSMO** |

**The tokens** (1,200,000 per pool, never more)

| Who | Tokens | Share | When |
|---|---|---|---|
| Supporters | 500,000 | 41.7% | Step 4, split by how much each committed |
| Creator | 325,000 | 27.1% | Step 5 |
| Trading pool (starting liquidity) | 350,000 | 29.2% | Step 5 |
| BlueChip | 25,000 | 2.1% | Step 5 |

Your share as a supporter is simple: **(what you committed ÷ the goal) ×
500,000.** Commit 5,000 OSMO into a 500,000 OSMO pool and you get 1% of the
supporter tokens: 5,000 tokens.

**About the price.** Supporters effectively pay **1 OSMO per token** (500,000
OSMO for 500,000 tokens, fees included). The trading pool opens with 470,000
OSMO against 350,000 tokens, so its first price is about **1.34 OSMO per
token**. After that the market decides. Nothing in BlueChip sets, supports
or guarantees the price, and it can go down as well as up.

---

## If you're a supporter

**What you get:** your share of the 500,000 supporter tokens, sent to your
wallet automatically once the goal is reached.

**What it costs:** 6% of each commit (1% to BlueChip, 5% to the creator),
taken when you commit. You still get tokens for the full amount.

**Before you commit, know this:**

- **Your OSMO is locked.** A commit cannot be cancelled. If the goal is
  reached, the commit is final.
- **The creator's tokens are not locked up.** The creator receives 325,000
  tokens when trading opens and can sell them straight away. That can push
  the price down.
- **Creators can commit to their own pool** and receive supporter tokens
  like anyone else.
- **The price can fall below what you paid.** Trading starts around 1.34
  OSMO per token, but after that it is up to the market.

### If the goal is never reached

Once a pool is **18 months old** (548 days from when it was created, not
from when you committed) and has still not reached its goal, you can
withdraw:

- You get back **94%** of what you committed, in OSMO. The 6% fees were
  paid out when you committed and are not refunded.
- It's all or nothing: your whole position comes back in one go.
- You lose your place on the supporter list. If the pool reaches its goal
  later, you get no tokens.
- The pool stays open. Others can keep committing, and you can commit
  again.
- **Nobody can block it**, not even the BlueChip admin by pausing the pool.

### Committing after the goal

Once trading is open, a commit becomes a **purchase**: the 6% fees are taken
(so the creator still earns 5%), and the rest buys tokens at the market
price. The minimum is 25 OSMO, and you get no supporter airdrop for it.
If you just want the token as
cheaply as possible, use a swap instead (next sections).

---

## If you're a creator

**What you earn:**

- **5% of every commit, paid instantly**, before and after the goal.
- **325,000 tokens** when trading opens.
- A few leftover token units from rounding supporters' shares.

**What you should know:**

- **Your settings are permanent.** The goal, fees and token split are fixed
  when your pool is created, and so is the **creator wallet** (the wallet
  that created the pool). Create your pool from a wallet you will control
  for the long term.
- **You don't pay for the trading pool.** Osmosis charges a fee to create a
  trading pool (20 USDC today). BlueChip's 1% fee covers it.
- **You can't withdraw the raised OSMO or the trading pool's starting
  liquidity.** It belongs to no one (see
  [providing liquidity](#if-you-want-to-provide-liquidity)).
- **Your token shows your name and symbol** in wallets and explorers. It
  has 6 decimals, like OSMO.

---

## If you want to buy or sell the token

Once trading is open, there are three ways to trade:

| Way | Fees | Notes |
|---|---|---|
| **Swap** through the BlueChip pool | No BlueChip fee. Only the trading pool's 0.3% fee (which goes to liquidity providers) and any Osmosis network fee | Buy or sell |
| **Commit** to the BlueChip pool | 6% (1% BlueChip, 5% creator), then the same swap | Buy only. The way to buy *and* support the creator |
| **Trade directly on Osmosis**, in any Osmosis app | Same as a swap | It's a standard Osmosis pool, so any Osmosis app can trade it |

To swap one creator's token for another's in one step, BlueChip's **router**
chains the trades through OSMO for you (up to 3 hops).

**Price protection.** Every trade through BlueChip comes with a maximum
slippage (0.5% unless you change it, at most 5%, or 10% if you explicitly
allow it on a swap). If the price moves more than that before your trade
lands, the trade is cancelled and your funds stay with you.

BlueChip's protections (price checks, pause, safety brake) only apply to
trades made **through BlueChip**. A trade made directly on Osmosis follows
Osmosis's own rules.

---

## If you want to provide liquidity

Anyone can add OSMO and a creator token to a pool's trading pool once
trading is open.

- **You earn a share of the 0.3% fee on every trade**, in proportion to
  your share of the pool. Fees are added to the pool, so your share grows
  with trading volume, and you collect them when you withdraw.
- **Your liquidity is yours.** You can remove it at any time. It never
  passes through the BlueChip contract.
- **Where:** the *Provide Liquidity* button on the
  [BlueChip explorer](https://bluechipsblockexplorer.com), or any Osmosis
  app.
- **You add both sides at the current price.** To add 100 OSMO, you also
  add the matching amount of the creator token.
- **Risk:** when the price moves, you end up holding more of whichever side
  fell in value (often called *impermanent loss*). Swap fees can offset
  this, but not always.

**The starting liquidity belongs to no one.** The OSMO and tokens BlueChip
puts into the trading pool at launch are held by the creator pool contract
itself. No creator, supporter or trader can withdraw them. The only ways
they can move are the admin's emergency withdrawal and a contract upgrade
(see [the limits](#the-limits-what-the-admin-can-do)).

---

## What keeps your money safe, and the limits

### What protects you

- **No outside price feed decides your share.** The goal is a fixed amount
  of OSMO, and your share is based only on how much OSMO you committed.
- **All or nothing.** Reaching the goal, and opening the trading pool, each
  happen in a single transaction. If any part fails, everything is undone
  and nothing is lost.
- **Supporters first.** No trading pool exists, and the creator and
  BlueChip hold no tokens, until every supporter has been paid.
- **A fixed supply.** Every pool has exactly 1,200,000 tokens. The code has
  no way to create more.
- **Locked starting liquidity.** Nobody can withdraw the trading pool's
  starting liquidity (see the limits below for the exceptions).
- **Price protection** on every trade through BlueChip.
- **A safety brake.** If the OSMO side of a trading pool falls below 25% of
  what it started with (a sign of something going badly wrong), BlueChip
  refuses swaps and commits through that pool until it recovers. Trading
  directly on Osmosis carries on.
- **48 hours' notice on settings changes.** Changes to BlueChip's settings,
  to an individual pool's settings, and upgrades to pool code are announced
  on-chain and can only take effect 48 hours later.
- **Typos are refused.** A request to a creator pool with a misspelt option
  fails before any funds move, instead of silently dropping the protection you asked for.
- **Tested against the real chain.** Besides 300+ automated tests, the
  contracts are tested against a real copy of Osmosis running locally (see
  [How this is validated](#how-this-is-validated)).

### The limits: what the admin can do

BlueChip is run by an admin **multisig** (a wallet that needs 2 of its 4
signers to act). It can:

| The admin can | How fast | What it means |
|---|---|---|
| **Pause** a pool | Immediately | Stops commits, swaps and token payouts. Does **not** stop the 18-month withdrawal, the creator's claims, or trading directly on Osmosis |
| **Emergency-withdraw** a pool | 24 hours after announcing it (can be set between 6 hours and 7 days) | Sends the pool's liquidity to BlueChip's protocol wallet. Only possible **after** a pool has reached its goal. Supporters still get any tokens owed to them |
| **Change BlueChip's settings** | 48 hours | New goal, fees and splits apply only to pools created afterwards. The protocol wallet and the fee-payment route apply to all pools |
| **Upgrade pool code** | 48 hours | New code can change any rule |
| **Upgrade the factory itself** | **No delay** | New factory code could remove the delays above |

So in the end you are trusting the people behind the multisig not to misuse
these powers. The delays give everyone time to see a change coming, except
for factory upgrades.

Other things to know:

- **Trading directly on Osmosis skips BlueChip's protections** (price
  checks, pause, safety brake).
- **Funding depends on one Osmosis pool working.** Before its goal, a pool
  uses an Osmosis OSMO/USDC pool's price to set aside the 20 USDC creation
  fee. If that price can't be read, new commits are refused until it can.
  Money already committed is not at risk; funding just waits. Trading is
  never affected.
- **Only send tokens with a commit or a swap.** Tokens attached to other
  actions, or sent straight to a pool's address, stay in the contract and
  are not given back.
- **Watch out for copies.** Anyone can deploy a copy of this code. Only
  pools listed by the official factory are real. The BlueChip explorer only
  shows official pools.

---

## Common questions

**Can the creator run off with the money?**
No. The creator gets 5% of each commit as it arrives, and 325,000 tokens
when trading opens. The rest of the raised OSMO goes into the trading pool,
and the creator has no way to withdraw it.

**Why can't I trade right after the goal is reached?**
Because supporters are paid first. Trading opens in the same transaction
that finishes paying the last supporter.

**What if the keeper stops?**
Anyone can send supporters their tokens; the keeper is a convenience, not
a gatekeeper. If payouts stall, the admin can restart them after an hour,
and anyone can after 7 days. Nobody gets paid twice.

**What if my token payout fails?**
It's saved for you, and you can claim it yourself at any time, to your own
wallet or another one.

**Is there an oracle, or an outside price feed?**
Nothing decides how much OSMO a pool needs or how many tokens you get from
a price. The only price BlueChip reads is the OSMO/USDC price used to set
aside the trading pool's ~20 USDC creation fee, and it is capped so it can
only ever spend BlueChip's own fee money, never supporters' funds.

**Can the goal or fees change after I commit?**
Not for that pool. A pool's goal, fees and token split are fixed when it is
created.

**How do I know a pool is real?**
Check that the official factory lists it (the explorer does this for you).
Developers can use the factory's `pool_by_address` query.

---

## Where to use BlueChip

- **[BlueChip explorer](https://bluechipsblockexplorer.com)**: browse pools,
  create one, commit, buy, sell, and provide liquidity.
- **Any Osmosis app**: once a pool's trading opens, its token can be traded
  and provided as liquidity there like any Osmosis token.
- **Your own website**: creators and communities can add BlueChip buttons
  (see the integration guide on the explorer).

---

## The live deployment

On Osmosis mainnet (`osmosis-1`), deployed December 2026:

| Contract | Address | Code ID |
|---|---|---|
| Factory | `osmo13e4026ryv93zasye5p2sp3rrmtq2n89vz5dq7mdyy28z3ushquqsyqg3y4` | 1904 |
| Router | `osmo1dj65w2zj2y5pam55zmdr6tteusecdkfvmg6krg947eq4n64k9dgsl5528h` | 1903 |
| Creator pools | One address per creator. Find them in the explorer or the factory's `pools` query | 1906 |
| Admin multisig | `osmo1ejzfu7fspj5ygqdq4kzr63af2r88taw4ks5an3` | |
| Protocol wallet (as deployed) | `osmo1zdnw3vdn4ekaxyjg29tq5djl7la6l343zrx3dg` | |

Launch settings: 500,000 OSMO goal, 1% + 5% commit fees, 1 OSMO pool
creation fee, 24-hour emergency-withdraw delay, OSMO/USDC pricing pool
#3499. The admin can change these with 48 hours' notice, so check the
factory's live config for current values (`{ "factory": {} }`).

---
---

# Part 2 — Technical reference

Everything below is the exact behaviour of the contracts, for developers,
integrators and reviewers.

> Reviewing the code? Start with `packages/pool-core/src/osmosis_msgs.rs`
> (every native message the system builds lives there), then
> `creator-pool/src/commit.rs` (the commit dispatcher), then
> `creator-pool/src/commit/threshold_payout.rs` (the crossing and the
> pool seeding).

The protocol has **no in-house AMM, no CW20, no LP-position NFT, and no
price oracle**. Chain-native modules do the heavy lifting:

| Concern | Implementation |
|---|---|
| Creator token | **TokenFactory** denom `factory/{pool}/{sub}` |
| AMM venue | **GAMM** balancer pool (`gamm/pool/{id}`) |
| Swaps | **poolmanager** `MsgSwapExactAmountIn` |
| LP position | the pool contract holds its GAMM LP shares directly |
| Commit threshold | **native OSMO base units**. No price feed values a commit; the only price that values anything is the [fee-route TWAP](#the-fee-route-twap-the-only-price-that-values-anything) that budgets the GAMM creation-fee swap ([everything the pool reads from the chain](#what-the-pool-reads-from-the-chain)) |

---

## Contracts

```
factory/          Creates & registers every pool. Owns global config
                  (48h timelock). Serves the per-commit CommitContext
                  (live protocol wallet + GAMM-creation-fee budget).
creator-pool/     One instance per creator. Commit ledger → threshold
                  crossing → committer distribution → pool opens →
                  trading. Denom admin of its own TokenFactory token;
                  holds its GAMM LP shares.
router/           Multi-hop swaps (≤3 hops) across registered pools.
packages/
  pool-core/      Shared library: the Osmosis message builders
                  (osmosis_msgs.rs), swap orchestration + slippage
                  (swap.rs), cooldown/deadline primitives (generic.rs),
                  emergency-withdraw + pause (admin.rs), shared state.
  pool-factory-interfaces/  Wire-format types the three contracts speak.
  easy-addr/      Test-only address helper.
```

`pool-core` contains no AMM math — it is the typed surface for
TokenFactory / GAMM / poolmanager and the swap/reply plumbing.

---

## How OSMO is used

`bluechip_denom` is the chain's native asset, **`uosmo`**, pinned in factory
config and enforced on every pool (`validate_pool_token_info`). OSMO is:

- the **only** asset a commit may attach (`must_pay` strict),
- the unit the **commit threshold is denominated in** — a commit's value
  toward the threshold IS its attached OSMO, with no conversion,
- the **pairing side** of every creator pool (`asset_infos[0]` is always the
  `Native` OSMO side, `asset_infos[1]` the creator TokenFactory side),
- the denom the **GAMM pool-creation-fee reserve** is retained in (the fee
  itself is charged in whatever coin x/poolmanager params name — 20 alloyed
  USDC on osmosis-1 — and the pool swaps its OSMO retention into that coin
  at crossing when they differ; see
  [how the pool is paid for](#how-the-liquidity-pool-is-paid-for)), and
- the reserve the creator's over-cap excess is paid out in.

The commit *threshold* is **500,000 OSMO** at launch
(`commit_threshold_limit_native = 500000000000`, 6-dec base units), tunable
through the factory's 48h config flow (a retune applies to pools created
after it). No oracle prices a commit or the threshold, so no external feed or
thin-liquidity price can change *how much* OSMO a pool needs to cross.
Exactly one thing in the protocol is valued with a price: the ~20 USDC GAMM
creation-fee swap at crossing, budgeted from the pricing pool's 600s
arithmetic TWAP in `factory/src/fee_twap.rs`. That read runs inside every
**pre-threshold** commit (via the factory's `CommitContext` query) whenever
the creation fee — the chain's live one or the one in the factory config —
is in the quote coin rather than OSMO, and it fails closed: if the TWAP query errors, or the price exceeds the plausibility
ceiling, pre-threshold commits and crossings on every pool revert until the
pricing pool recovers or the factory config is re-pointed. Post-threshold
commits skip it. See
[the fee-route TWAP](#the-fee-route-twap-the-only-price-that-values-anything),
and [what the pool reads from the chain](#what-the-pool-reads-from-the-chain)
for the other, non-valuing reads a swap makes.

---

## Lifecycle

A pool moves through these stages. Before the threshold the only user action
is `Commit` (plus `WithdrawCommit`, once a pool is 18 months old and still
has not crossed); trading opens only after every committer's payout has been
processed.

```
 Stage 0        Stage 1              Stage 2               Stage 3                    Stage 4
 CREATE    →    PRE-THRESHOLD   →    CROSSING (atomic) →   DISTRIBUTION          →    TRADING
 factory.       Commit (funding)     queue airdrop,        pay committers in          Commit (buy)
 Create         OSMO-valued ledger   secure GAMM fee       batches, then mint the     + SimpleSwap
                                     (no mints, no pool)   rest + create GAMM pool
```

### Stage 0 — Create (factory, permissionless)

Anyone may create a pool (flat OSMO fee + 1h/address rate limit). The creator
supplies only the pair shape and the token's name/symbol/decimals; every
economic knob comes from factory config.

```json
{ "create": {
  "pool_msg": { "pool_token_info": [
    { "bluechip": { "denom": "uosmo" } },
    { "creator_token": { "denom": "WILL_BE_CREATED_BY_FACTORY" } }
  ] },
  "token_info": { "name": "My Creator Token", "symbol": "MYTOKEN", "decimal": 6 }
} }
```

The factory instantiates the pool; the **pool** then creates its own
TokenFactory denom at instantiate and registers bank metadata so explorers
show the creator's chosen name/symbol (not a raw micro-denom):

```rust
// creator-pool/src/contract.rs — instantiate
let creator_denom = pool_core::osmosis_msgs::full_denom(&env.contract.address, &msg.subdenom);
// factory/{pool_addr}/{subdenom}
let create_denom = pool_core::osmosis_msgs::create_denom_msg(&env.contract.address, &msg.subdenom);
// register name/symbol/6-dec display — dispatched reply_on_error so a
// metadata edge case can never revert pool creation (it's display-only).
let set_metadata = SubMsg::reply_on_error(
    pool_core::osmosis_msgs::set_denom_metadata_msg(/* name, symbol, decimals */),
    REPLY_ID_SET_DENOM_METADATA,
);
```

The pool contract is the denom **admin**, which is what lets it mint during
distribution and when the pool opens. No message in this code transfers that
admin role or burns tokens, so the supply only changes along the mint paths
described below.

A pool can only be instantiated by the address its instantiate message names
as its factory, and that address is then the pool's factory for good (the
only sender its admin messages accept):

```rust
if info.sender != cfg.expected_factory_address { return Err(ContractError::Unauthorized {}); }
```

This binds a pool to whoever created it; it does not stop someone
instantiating their own copy of the code under their own "factory". What
makes a pool official is that the real factory created it and lists it in
its registry (see the note on `Everybody` instantiate permission under
[who can do what](#who-can-do-what-and-how-fast)).

These are fixed for the pool at this moment and never re-read from the
factory's config: the threshold, the seed cap, the creator-excess lock, the
two commit fee rates, the token split, and the **creator wallet**, which is
the address that sent `Create`. No message changes the creator wallet later.

Three per-pool settings start from defaults and can be changed afterwards
through the factory's 48h per-pool config flow: the two minimum commits, the
cooldown, and (only before the native pool exists) the swap fee.

What the pool reads live from the factory each time it is needed: the
protocol wallet, the creation-fee context, the registered router and the
emergency-withdraw delay.

### Stage 1 — Pre-threshold (funding)

Each `Commit` attaches OSMO, has fees split off, and is recorded in a
ledger. The gross OSMO accrues toward the threshold; the net enters the
pool's balance toward the seed.

```json
{ "commit": {
  "asset": { "info": { "bluechip": { "denom": "uosmo" } }, "amount": "115000000" },
  "transaction_deadline": null, "belief_price": null, "max_spread": null
} }
```

```rust
// creator-pool/src/commit.rs — one factory round-trip for live context
// (protocol wallet + gamm-fee budget). The threshold needs NO valuation:
// a commit's value toward it IS its attached native amount.
let threshold_already_hit = IS_THRESHOLD_HIT.load(deps.storage)?;
let commit_ctx = get_commit_context(
    deps.as_ref(),
    &pool_info.factory_addr,
    !threshold_already_hit,   // post-threshold commits skip the fee budget
)?;
let commit_value = asset.amount;
let live_bluechip_wallet = commit_ctx.bluechip_wallet;   // live, so wallet rotations apply
```

Fees are split for **every** commit path (1% protocol + 5% creator). The
fee base is the whole commit, except on a crossing commit that overshoots,
where it is only the portion that fills the threshold (see
[overshoot](#threshold-overshoot-the-crossing-commit-is-capped)):

```rust
let (commit_fee_bluechip_amt, commit_fee_creator_amt) = calculate_commit_fees(fee_base, &fee_info)?;
```

The net enters the pool's OSMO balance and the committer is recorded twice:
the **gross** amount (what counts toward the threshold and sizes the airdrop)
and the **net** amount (what the pool actually holds for them, which is what
[`WithdrawCommit`](#withdrawing-from-a-pool-that-never-crossed) refunds):

```rust
super::record_committer(deps.storage, &sender, commit_value)?;   // COMMIT_LEDGER (gross) + O(1) distinct-committer count
COMMIT_NET_LEDGER.update(deps.storage, &sender, ..)?;            // the same committer's NET contribution
GROSS_NATIVE_COMMITTED.save(deps.storage, &new_total)?;          // GROSS OSMO toward the threshold
NATIVE_RAISED_FROM_COMMIT.update(..)?;                           // NET OSMO held toward the seed
```

Each of the two fees is rounded **down** to the base unit, so the net is
never less than 94% of the commit.

Commits are floored (min **115 OSMO** pre / **25 OSMO** post, admin-tunable
per pool up to 25,000 OSMO). The floor applies to the OSMO **attached**, so
when the remaining gap is smaller than the floor the crossing commit must
still attach at least the floor; the part that is not needed is refunded
(see [overshoot](#threshold-overshoot-the-crossing-commit-is-capped)). The
attached amount must equal the amount named in the message exactly, in OSMO
only. Direct calls are spaced by a **13s per-wallet cooldown** (admin-tunable
per pool, 0–24h) — a spam throttle, not a trading control (see
[Sandwich / MEV protection](#sandwich--mev-protection)).
Pre-threshold, `SimpleSwap`, `ContinueDistribution` and every claim path
reject — only `Commit` works. A commit cannot be cancelled; the one exit is
[`WithdrawCommit`](#withdrawing-from-a-pool-that-never-crossed), available
only once a pool has gone 18 months without crossing.

### Stage 2 — Threshold crossing (one atomic transaction)

When a commit pushes `GROSS_NATIVE_COMMITTED` to the target,
`trigger_threshold_payout` runs. It is a **one-shot** event guarded by four
independent gates (dispatcher latch, two handler entry gates, and the
load-bearing `IS_THRESHOLD_HIT` check):

```rust
// creator-pool/src/commit/threshold_payout.rs
if IS_THRESHOLD_HIT.may_load(storage)?.unwrap_or(false) {
    return Err(ContractError::StuckThresholdProcessing);   // never cross twice
}
```

The crossing deliberately does **not** open trading. It mints nothing to the
creator, the protocol or the pool, and it creates no native pool. Those
happen in [Stage 3](#stage-3--distribution-then-the-pool-opens), after every
committer has been paid, so nobody holds tradable supply — and there is no
official pool to trade on — ahead of the people who funded the launch.

The crossing does four things:

**(1) Queue the committer airdrop** (`DISTRIBUTION_STATE`) — paid in batches
(see [distribution](#batched-distribution)).

**(2) Secure the GAMM creation fee.** On osmosis-1 the fee is charged in
alloyed USDC, so the crossing swaps the retained OSMO reserve into exactly
the fee coin and holds it for the later pool creation (see
[how the pool is paid for](#how-the-liquidity-pool-is-paid-for)). Doing the
swap here keeps it atomic with the crossing commit: if it cannot clear, the
whole crossing reverts and can be retried.

**(3) Fix what will be seeded** (`PENDING_POOL_SEED`): the OSMO and creator
token amounts for the pool, and — if the pool's cap is below its net raise —
the creator's time-locked excess (see
[excess](#excess-liquidity-above-the-lock-cap)).

**(4) Notify the factory** (`NotifyThresholdCrossed`, one-shot + idempotent).
It's dispatched `reply_on_error` so a factory hiccup can't revert the
crossing; a permissionless `RetryFactoryNotify` re-sends it.

The same transaction also pays the crossing commit's own 1% + 5% fees,
refunds the part of that commit the threshold did not need, and sends the
protocol wallet whatever part of the creation-fee reserve is no longer
needed. If any step fails, the whole commit reverts and the pool is still
pre-threshold.

### Stage 3 — Distribution, then the pool opens

`ContinueDistribution` (permissionless; the keeper calls it) mints each
committer's share in batches. When the ledger is empty, **the next
`ContinueDistribution` call opens the pool** in one atomic transaction:

```rust
// creator-pool/src/commit/threshold_payout.rs — build_pool_seed
mint_tokens(pool, denom, &creator_wallet, payout.creator_reward_amount);   // 325,000 → creator
mint_tokens(pool, denom, bluechip_wallet, payout.bluechip_reward_amount);  //  25,000 → protocol
mint_tokens(pool, denom, &pool_contract,  payout.pool_seed_amount);        // 350,000 → pool (to seed)
SubMsg::reply_on_success(
    create_balancer_pool_msg(&pool_contract, &coin_osmo, &coin_creator, lp_fee), // 50/50 constant product
    REPLY_ID_CREATE_POOL,
);
```

The reply records the new pool id so swaps can route:

```rust
// creator-pool/src/contract.rs — reply
REPLY_ID_CREATE_POOL => {
    let pool_id = parse_created_pool_id(&msg.result)?;   // decode MsgCreateBalancerPoolResponse
    POOL_ID.save(deps.storage, &pool_id)?;
}
```

If the GAMM creation fails, the three mints revert with it and the call can
simply be retried. The live creation fee is re-read at this point because it
is what the chain will actually charge: a larger OSMO-denominated fee comes
out of the OSMO seed, and a non-native fee the contract no longer holds
enough of (the chain raised or re-denominated it since the crossing) fails
with an error naming the coin to send to the pool contract. If the chain now
charges less than was secured at crossing, the unneeded part is sent to the
protocol wallet in the same transaction (after first restoring to the seed
any part of the held fee that came out of the seed at crossing; see
[fee changes on the chain](#the-fee-route-twap-the-only-price-that-values-anything)).

Until that call succeeds, `SimpleSwap` and post-threshold `Commit` revert
with `DistributionInProgress`, and `{ "native_pool_id": {} }` returns
`pool_id: null`.

### Stage 4 — Active trading

- **`SimpleSwap`** routes through the native pool via `MsgSwapExactAmountIn`;
  the output is forwarded to the receiver in the reply.
- **`Commit` still works** — post-threshold it's a market **buy**: the net
  OSMO (after the same 1%+5% fees) is swapped for the creator token. These
  commits pass `include_fee_budget: false` to the factory, so a
  pricing-pool outage can never block trading-phase commits.

```rust
// creator-pool/src/commit/post_threshold.rs — the swap leg
let swap_msg = swap_exact_amount_in_msg(&pool_contract, pool_id, &token_in, &creator_denom, token_out_min_amount);
let swap_submsg = SubMsg::reply_on_success(swap_msg, REPLY_ID_SWAP_FORWARD)
    .with_payload(to_json_binary(&payload)?);
```

The two entry points differ in cost and effect:

- `SimpleSwap` works in both directions and the contract takes **no fee** on
  it. The trader pays only what Osmosis charges inside the swap: this pool's
  swap fee (0.3% by default) and any chain-level taker fee.
- A post-threshold `Commit` is buy-only and still pays the 6% commit fees
  first, so it is the "support the creator" way to buy. It records no ledger
  entry and earns no airdrop; the tokens bought go to the sender. It needs
  the factory to answer the `CommitContext` query (for the live protocol
  wallet), so it fails while the factory is unreachable; `SimpleSwap` with a
  `belief_price` makes no factory call.

Third parties can also trade the pool **directly on Osmosis** — it's a normal
native GAMM pool. The contract's `SimpleSwap` is just one convenience venue on
top of it, and none of this contract's guards (pause, cooldown, breaker,
slippage floors) apply to a trade made on the pool directly.

---

## Who owns the initial liquidity? (No one.)

When the pool opens (after the distribution) the pool contract creates the
GAMM pool and receives its `gamm/pool/{id}` **LP shares into its own
balance**. There is **no liquidity-deposit or liquidity-withdraw entry
point** on the creator pool — the execute surface is commit / swap /
distribution / claims / admin, and nothing else:

```rust
// creator-pool/src/msg.rs — ExecuteMsg has NO Deposit/Withdraw/RemoveLiquidity variants
SimpleSwap { .. }  Commit { .. }  ContinueDistribution {}  ClaimCreatorExcessLiquidity { .. }
Pause {}  Unpause {}  EmergencyWithdraw {}  RecoverStuckStates { .. }  /* ... */
```

So the seed liquidity is **held by the pool contract** and belongs to no
user: no creator, committer or trader can withdraw it, and trading fees
accrue to the held position. It is **not** burned or unconditionally
permanent, and it should not be described that way. Two admin-controlled
paths can move it:

- the two-phase **emergency withdraw**, which after its delay sends the
  contract's `gamm/pool/{id}` shares to the protocol wallet, where they are
  ordinary redeemable LP shares (or, if it runs before the pool has opened,
  sends the raised OSMO itself); and
- a **code migration** of the pool (via the factory's 48h upgrade flow) or of
  the factory itself (via its chain-level migrate admin), which can replace
  the code that enforces every rule above.

See [who can do what, and how fast](#who-can-do-what-and-how-fast) for the
exact authorities and delays.

Anyone else can add or remove **their own** liquidity on the same pool
directly on Osmosis (`MsgJoinPool` / `MsgExitPool`). That liquidity is theirs
and never passes through this contract; `{ "native_pool_id": {} }` returns
the pool id and the LP-share denom to use.

---

## How the liquidity pool is paid for

Creating a GAMM pool costs the chain's `PoolCreationFee` (an
`x/poolmanager` param — **20 alloyed USDC** on osmosis-1,
governance-adjustable), charged *on top of* the seeded coins when
`MsgCreateBalancerPool` executes (after the distribution). Neither the creator nor the committers pay
it directly — it's funded from the **protocol's own 1% commit fee**, retained
in-pool during funding up to a live target:

```rust
// creator-pool/src/commit.rs — only retain toward the fee while
// pre-threshold; once crossed the full 1% always goes to the wallet.
let bluechip_fee_to_wallet = if threshold_already_hit {
    commit_fee_bluechip_amt
} else {
    reserve_bluechip_fee(              // fills BLUECHIP_FEE_RESERVED toward the live target
        deps.storage,
        commit_fee_bluechip_amt,
        gamm_fee_cfg.as_ref(),
        &bluechip_denom,
        &fee_quote_denom,
        fee_swap_budget,
    )?
};
```

The target the reserve fills toward is live, not fixed. When the chain
charges the fee in OSMO, the target is the fee itself. When the fee is in the
quote coin (USDC), it is the factory's TWAP valuation of that fee plus the
same 20% margin the swap is allowed, plus one base unit. The reserve only
grows, and only before the threshold; once it reaches the target the whole 1%
goes to the protocol wallet again.

At crossing the contract resolves the fee **coin** from the **live chain
param** (not a stale config guess), so ordinary drift in the fee amount or
a mis-set config amount does not break the crossing (a fee in an
unsupported denom still does; see
[fee changes on the chain](#the-fee-route-twap-the-only-price-that-values-anything)):

```rust
// creator-pool/src/commit/threshold_payout.rs — cross-denom fee resolution
let fee_coin: Option<Coin> = query_pool_creation_fee_coin(querier) // authoritative x/poolmanager param
    .or_else(|| fee_cfg.cloned())                                  // live factory config (CommitContext)
    .or_else(|| /* instantiate-time native-denom fallback */)
    .filter(|c| !c.amount.is_zero());
```

The fee's **denom** decides how it is paid. On chains that charge it in the
native denom (osmo-test-5: 1 OSMO) the module deducts it straight from the
pool's OSMO balance. On **osmosis-1 the fee is 20 alloyed USDC** — the pool
holds no USDC, so the crossing first emits a `MsgSwapExactAmountOut` through
the factory's pricing pool (which trades OSMO against the fee-quote denom by
definition), converting the retained OSMO reserve into *exactly* the fee
coin, which the contract holds until the pool is created after the
distribution; exact-out leaves zero USDC dust once the fee is charged. The
swap's spend cap is the factory's
[fee-route TWAP](#the-fee-route-twap-the-only-price-that-values-anything) valuation plus a
20% margin, **hard-clamped to the retained reserve**:

```rust
// creator-pool/src/commit/threshold_payout.rs — HARD CLAMP to the reserve:
// MsgSwapExactAmountOut draws from the pool's ENTIRE bank balance up to
// token_in_max_amount, so an unclamped budget would let a manipulated
// pricing-pool TWAP route committer seed funds out through the fee swap.
let max_in = base_in
    .multiply_ratio(10_000u128 + FEE_SWAP_MARGIN_BPS, 10_000u128)
    .checked_add(Uint128::one())?
    .min(reserved);
```

Clamped, the swap can spend at most the 1%-retention reserve — protocol fee
revenue, never committer or seed funds. Because the swap is exact-out it
normally spends less than its cap. The reserve above the cap is sent to the
protocol wallet at crossing; the unspent part of the cap itself (normally a
fraction of a ~$20 fee) stays in the pool contract's OSMO balance. It is
neither seeded nor remitted. Any other fee denom fails with an
actionable config error instead of an opaque gamm revert. Either way the
funding source is the same: **the 1% commit-fee retention — protocol
revenue, never the creator.**

The seed is then sized so `seed_osmo + creation_fee ≤ balance` always holds
(a native-fee shortfall is absorbed by a smaller seed, never the creator's
escrow), and any reserve surplus is remitted back to the protocol wallet.
The amounts are fixed here and used when the pool is created. If
the fee ever met or exceeded the whole raise, the crossing fails with a clear,
actionable error rather than an opaque gamm revert:

```rust
if seed_osmo.is_zero() {
    return Err(ContractError::InvalidThresholdParams { msg: format!(
        "pool-creation fee ({}) meets or exceeds the raised bluechip seed ({}); \
         the commit threshold is too small relative to the chain's pool-creation fee",
        creation_fee, base_seed_osmo
    ) });
}
```

The whole-tx OSMO conservation invariant
(`seed_osmo + creation_fee + leftover + earmark == raised_net + reserved`) is
pinned by a property test in
`creator-pool/src/testing/invariant_tests.rs`.

---

## Threshold overshoot (the crossing commit is capped)

The crossing commit only counts what's needed to reach the target. The 1% + 5%
commit fees are charged on that **threshold portion only**; the gross
**excess is refunded** fee-free to the committer in the same tx — you cannot
over-raise the recorded total, and overshooting costs nothing extra. The one
bounded exception: if the gamm creation-fee reserve is still short at
crossing, up to 1% of the excess is retained toward it (never more than the
remaining room), which keeps the "retry with a larger commit" rescue for an
under-funded reserve cheap.

```rust
// creator-pool/src/commit.rs (dispatcher): fees on the gap only
let fee_base = if crossing_with_excess { value_to_threshold } else { amount };
let gross_excess = amount.checked_sub(fee_base)?;
// ... up to commit_fee_bluechip × gross_excess may be retained toward the reserve
let excess_refund = gross_excess.checked_sub(excess_retained)?;

// creator-pool/src/commit/threshold_crossing.rs
if !excess_refund.is_zero() {
    messages.push(get_bank_transfer_to_msg(&sender, &bluechip_denom, excess_refund)?);
}
```

**The gap is measured when the commit executes, not when it is signed.**
While a pool is younger than 18 months the committed total can only rise, so
a commit that overshoots can only ever have *more* refunded than its sender
expected. After 18 months
[`WithdrawCommit`](#withdrawing-from-a-pool-that-never-crossed) can lower the
total. If another committer's withdrawal lands just before your commit, the
gap is larger than the one you saw, and more of your commit — possibly all of
it — is counted and bears the 6% fees instead of being refunded. `Commit` has
no field that caps the counted amount, so on a pool past its withdrawal
unlock time attach only what you are prepared to have counted.

`GROSS_NATIVE_COMMITTED` is pinned to exactly the target at crossing —

```rust
GROSS_NATIVE_COMMITTED.save(deps.storage, &commit_config.commit_amount_for_threshold_native)?;
```

— so the committer ledger provably sums to the threshold and the
500,000-token airdrop can never over-mint.

---

## Excess liquidity above the lock cap

`max_bluechip_lock_per_pool` caps how much of the raised OSMO is seeded into
the GAMM pool. The cap is in **OSMO base units, not dollars**. The mainnet
launch config sets it equal to the commit threshold, so the entire net raise
is seeded alongside all 350,000 pool-allocation tokens and this excess path
is not triggered; it only applies if the cap is configured below a pool's
net raise. In that case, anything
above the cap — plus the proportional creator tokens — is **time-locked to
the creator**, not seeded and not lost:

```rust
// creator-pool/src/commit/threshold_payout.rs
if pools_bluechip_seed > commit_config.max_bluechip_lock_per_pool {
    let excess_bluechip = pools_bluechip_seed.checked_sub(commit_config.max_bluechip_lock_per_pool)?;
    let excess_creator_tokens = payout.pool_seed_amount.multiply_ratio(excess_bluechip, pools_bluechip_seed);
    CREATOR_EXCESS_POSITION.save(storage, &CreatorExcessLiquidity {
        creator: fee_info.creator_wallet_address.clone(),
        bluechip_amount: excess_bluechip,           // RAW OSMO, kept in the contract
        token_amount:    excess_creator_tokens,     // RAW creator tokens, minted-but-not-seeded
        unlock_time: env.block.time.plus_seconds(
            commit_config.creator_excess_liquidity_lock_days * SECONDS_PER_DAY),
    })?;
    // pool is seeded with max_bluechip_lock_per_pool OSMO + the non-earmarked creator tokens.
}
```

The earmarked OSMO **stays in the contract's bank balance** from the
crossing; the earmarked tokens are minted to the contract when the pool
opens. The creator claims both once, after `unlock_time` and after the pool
has opened:

```json
{ "claim_creator_excess_liquidity": { "transaction_deadline": null } }
```

The claim is creator-only, one-shot, and — deliberately — **survives an
emergency drain** (the earmark is the creator's own coins, so the drain
excludes it via `saturating_sub`). If the pool is drained before it ever
opened, the earmarked tokens were never minted and only the OSMO part is
paid.

---

## Sandwich / MEV protection

Every native swap carries a `token_out_min_amount` floor, derived as the more
protective of two independent floors:

```rust
// packages/pool-core/src/swap.rs
// token_out_min = max( estimate_floor , belief_floor )
```

- **`belief_floor`** = `(offer / belief_price) · (1 − max_spread)`, from a
  caller-supplied `belief_price` (an off-chain quote the attacker can't move).
  This is the real anti-sandwich guard: it's fixed at submit time, so a
  front-run that moves the pool makes the swap **revert** instead of filling
  at the worse price.
- **`estimate_floor`** = `estimated_out · (1 − max_spread)`, from the
  poolmanager quote at current state. This is a **liveness / zero-quote
  guard, NOT anti-sandwich** — it's computed against the (possibly already
  front-run) pool, so on its own it only stops dispatching against a stale or
  zero quote.

`max_spread` is the tolerance applied to both floors. It defaults to
**0.5%** when omitted and is capped at **5%**. A `SimpleSwap` may raise the
cap to **10%** by also sending `allow_high_max_spread: true`; commits
cannot. A value above the cap is rejected, and so is a `belief_price` of
zero. If both floors come out at zero — no usable estimate and no
`belief_price` — the swap is refused rather than sent with no minimum.
Pre-threshold commits do not swap, so `belief_price` and `max_spread` have
no effect on them.

**Deadline.** `Commit`, `SimpleSwap` and `ClaimCreatorExcessLiquidity` accept
an optional `transaction_deadline` (a block timestamp, in nanoseconds). The
message is rejected if it executes after that time, which bounds how long a
signed transaction can sit unconfirmed. Leaving it out means no deadline.

Because the estimate floor is not sandwich-resistant, **post-threshold
commits require an explicit `belief_price`** (there's no end-to-end
`minimum_receive` backstop on that path, unlike the router):

```rust
// creator-pool/src/commit/post_threshold.rs
if belief_price.is_none() {
    return Err(ContractError::BeliefPriceRequired {});
}
```

The reference frontend takes a live `Simulation` quote at submit time and sets
`belief_price = offer / expected_out`. A direct `SimpleSwap` with
`belief_price: null` is likewise rejected — with one exception: the
**registered router**, verified against the live factory registration, may
swap null-belief because it pins each hop's `max_spread` to the 5% cap and
enforces an end-to-end `minimum_receive` instead (a `minimum_receive` of 0 is
rejected). The same registration also exempts the router from the per-address
13s swap cooldown — every hop of a route arrives at the pool as the router,
so all router users would otherwise share one rate-limit slot per pool.
Direct callers keep the cooldown.

Be precise about what the cooldown is: it applies only to a wallet calling
this contract's `Commit` / `SimpleSwap` directly. It does **not** limit a
swap sent through the router (one hop is enough), a trade made directly on
the native Osmosis pool, or a user spreading calls across several wallets.
It throttles accidental double-submits and cheap spam against this
contract; it is not a limit on how often anyone can trade the token and
must not be relied on as one.

**Post-crossing circuit breaker.** Before any contract-routed swap or
post-threshold commit, a relative liquidity breaker compares the live GAMM
pool to what was seeded and **reverts that transaction** if the **OSMO side**
is below 25% of its seed (a drain signal). It is one-directional on purpose:
the creator-token side shrinking means buyers pushed the price up, which is
the pool working, so it never trips the breaker. It is a per-transaction
check, not a latched pause: nothing is written, the caller's funds come back
through normal tx failure, and the next transaction re-evaluates the live
pool on its own. There is no auto-pause for the multisig to reset, and the committer
distribution (`ContinueDistribution`) is never blocked by it. Only an explicit
admin `Pause` halts the pool.

What the breaker is **not**:

- It checks reserves **before** the trade only. A trade that starts above
  the floor may finish below it; the next contract-routed trade is the one
  that gets refused.
- It **fails open** if the liquidity query errors or no seed snapshot
  exists; the trade's own minimum-out still applies.
- It covers this contract's venue only. Trades, LP joins and LP exits made
  **directly on the native Osmosis pool** never run it (or the admin pause).
- It compares against the launch seed forever. The OSMO side falling to
  25% of its seed corresponds to roughly a 16x price **drop**; from then on
  this contract's swap and commit venue stays closed until OSMO-side depth
  returns (buyers or outside LPs). Native trading continues regardless.

```rust
// packages/pool-core/src/swap.rs — Err(LiquidityBelowSeedFloor) reverts the
// swap; no pause flag is touched.
enforce_liquidity_breaker(storage, querier, pool_id, bluechip_denom)?;
```

---

## Other protections

- **Fail-closed fee budgeting** — the only price that values anything in the
  protocol is the
  [fee-route TWAP](#the-fee-route-twap-the-only-price-that-values-anything), and it fails
  closed: a query error, a zero or unparseable price, or a price above the
  plausibility ceiling reverts the pre-threshold commit; the route is
  **live-probed** at factory instantiate and at every config propose/apply.
  Post-threshold commits skip the budget entirely, so a pricing-pool outage
  can never block trading.
- **Arithmetic** — checked/`Uint256` arithmetic throughout;
  `overflow-checks = true` in release. There is no reentrancy lock: the
  handlers only message chain modules (bank, TokenFactory, GAMM,
  poolmanager), none of which call back into the contract.
- **Strict fund handling** — `must_pay` on every commit/swap rejects
  multi-denom or wrong-amount attachments, and `WithdrawCommit`,
  `ContinueDistribution` and `RetryFactoryNotify` reject any attached coins.
  The remaining messages (the two claims, `SelfRecoverDistribution` and the
  admin forwards) do **not** inspect attached funds: coins attached to them,
  or sent to the pool by a plain bank transfer, stay in the contract and
  nothing pays them back. Never attach funds to those calls.
- **Strict messages** — a pool rejects any execute message that carries a
  field it does not define. A misspelt `transaction_deadline`, `max_spread`
  or `to` fails the transaction before funds move, instead of being dropped
  and leaving the caller without the protection they asked for. Optional
  fields may still be left out. (Pool queries, and the factory's and
  router's own messages, still ignore unknown fields.)
- **One-shot crossing** — four independent gates + the factory idempotency
  flag; `NotifyThresholdCrossed` is callable only by the registered pool,
  once.
- **Distribution isolation** — each per-committer mint is a `reply_always`
  SubMsg; a single failing recipient lands in `FAILED_MINTS` (claimable via
  `ClaimFailedDistribution`, to the committer's own address or, with the
  optional `recipient`, to another wallet) instead of reverting the batch.
  Stalls recover via admin (`RecoverPoolStuckStates`, 1h) or anyone
  (`SelfRecoverDistribution`, 7d).
- **Rate limits & spam** — 13s per-wallet cooldown on DIRECT commit/swap
  calls only (router-routed swaps, native Osmosis trades and additional
  wallets are not limited, so this is a spam throttle, not a trading
  limit); 5s per-caller `ContinueDistribution` cooldown; 1h/address
  pool-creation limit + flat OSMO creation fee.
- **Admin & governance** — every privileged factory entry point is
  admin-gated. Config, pool-config, router-registration and pool-upgrade
  changes are **48h propose→apply** with no early-apply and no silent
  overwrite of a pending proposal; `bluechip_denom` is **immutable** on a
  live factory; both contracts' `migrate` refuse semver downgrades and
  foreign storage (cw2 name mismatch). **Not everything is behind 48h** —
  pause, unpause and stuck-state recovery are immediate, and the emergency
  drain runs on its own shorter delay. The full table is in
  [who can do what, and how fast](#who-can-do-what-and-how-fast).
- **Router** — every hop's pool is validated against the factory registry (and
  its declared pair against the pool's real sides) before funds move; a route
  through a pre-threshold pool is rejected up front.

---

## The fee-route TWAP (the only price that values anything)

**No oracle prices the threshold** — it is native-denominated, so no commit
is ever "valued". Exactly one price in the protocol sizes funds, in
`factory/src/fee_twap.rs`, and it sizes exactly one thing: the native budget
for the ~$20 cross-denom GAMM creation-fee swap at threshold crossing. It is a
chain-module read (`x/twap` on the factory's `pricing_pool_id`), so there is
no keeper and no external feed — but it IS a live dependency: every
pre-threshold commit executes it through the factory's `CommitContext` query,
so a pricing-pool outage blocks ledger-phase commits and crossings (not
trading) until the pool recovers or the multisig re-points
`pricing_pool_id`:

```rust
// factory/src/fee_twap.rs — arithmetic TWAP over the trailing 600s window.
let resp = TwapQuerier::new(&deps.querier)
    .arithmetic_twap_to_now(
        config.pricing_pool_id,
        // base = fee denom, quote = native → price is native per fee unit.
        config.fee_quote_denom.clone(),
        config.bluechip_denom.clone(),
        Some(osmosis_std::shim::Timestamp { seconds: start as i64, nanos: 0 }),
    )?;
```

Where the creation fee is in OSMO itself (osmo-test-5, with a factory config
that names no quote-coin fee), there is nothing to convert and the TWAP is
not read. Swaps also read this pool's
own market — a quote and its reserves — but only to protect the trade being
made, never to value funds; those reads are listed under
[what the pool reads from the chain](#what-the-pool-reads-from-the-chain).

Every failure **fails closed** — a pre-threshold commit that cannot budget
the fee safely reverts rather than mis-budgeting:

| Gate | Rule |
|---|---|
| Query error | propagates; the commit reverts |
| Zero / unparseable price | rejected |
| Plausibility ceiling | price > 1,000 uosmo per fee unit rejected (`MAX_NATIVE_PER_FEE_UNIT` — OSMO at $0.001, ~40x below spot, so real moves have huge headroom) |
| Rounding | budget = **ceil**(fee × price) — never undershoots by a base unit |
| Window | 600s trailing (`FEE_TWAP_WINDOW_SECONDS`) |

**What the TWAP can and cannot affect.** It never changes *how much* OSMO a
pool needs: the threshold is a fixed native amount. It **can** affect
*whether and when* a pool funds or crosses, because it fails closed:

- A TWAP query error, a zero/unparseable price, or a price above the
  ceiling reverts every **pre-threshold commit** on every pool, including
  the crossing commit, until the pricing pool recovers or the multisig
  re-points the route (a 48h change).
- An under-budgeted fee swap (spot far from the 600s TWAP, or too little
  depth in the pricing pool) reverts the **crossing** atomically; it can be
  retried later.
- The pricing pool is therefore a liveness dependency for the funding
  phase. Pick a deep one: a thin pool is cheap to push outside these bounds.

**What a manipulated TWAP can spend.** For the cross-denom fee swap the
pool hard-clamps the spend to its retained 1% fee reserve
(`BLUECHIP_FEE_RESERVED`), so committer and seed funds are not reachable
through that swap. The bound is the reserve, **not** "$20": the reserve
grows toward the TWAP-sized budget, the price ceiling admits a budget of up
to 20,000 OSMO for a 20-USDC fee, and the reserve can hold up to the
protocol's whole 1% of the raise (5,000 OSMO at a 500,000 OSMO threshold)
plus up to 1% of a crosser's excess. Unused reserve is remitted to the
protocol wallet, not refunded to committers.

**Fee changes on the chain.** The factory sizes the budget against
**max(configured fee, live x/poolmanager fee)**, which absorbs ordinary
drift in a supported fee. It does not make pools immune to every change:

- A fee in a denom that is neither OSMO nor the configured quote denom makes
  commits and crossings revert until the factory config is updated.
- Only the **first** coin of the chain's fee list is read.
- A fee charged in **OSMO itself** that exceeds the retained reserve is
  covered by reducing the OSMO seeded into the pool — the one case where a
  fee shortfall comes out of committer-funded liquidity.
- If the chain's fee list is emptied but the factory config still names a
  fee, a crossing still buys the configured coin and it stays unspent in
  the pool contract (about $20 of protocol revenue per pool).
- If the chain lowers, zeroes or re-denominates its fee between a pool's
  crossing and its opening, the part of the held fee coin that is no longer
  charged is handed back by where it came from when the pool opens: any
  part that was taken out of the OSMO seed at crossing (the OSMO-fee
  shortfall case above) is put back into the seed first, and only the rest,
  which was protocol fee revenue, goes to the protocol wallet. A raised or
  re-denominated fee the contract cannot cover blocks the opening until
  someone sends the missing coins to the pool contract.

The budget is served via the same `CommitContext` query every commit
already makes. Post-threshold commits pass
`include_fee_budget: false` — they never fund a fee swap, so a pricing-pool
outage cannot block trading. The route is live-probed at factory
**instantiate** and at every config **propose/apply**, so a dead or
misconfigured route is refused before it can matter.

Integrators read the same context the pools use:

```json
{ "pool_factory_query": { "commit_context": {} } }
// → { "timestamp", "bluechip_wallet", "gamm_pool_creation_fee",
//     "fee_swap_budget_native", "pricing_pool_id", "fee_quote_denom" }
```

> The factory's `pricing_pool_id` / `fee_quote_denom` are **not** a price
> source for the threshold. They exist only as the cross-denom fee-swap
> route used at threshold crossing to acquire a USDC-denominated GAMM
> creation fee.

---

## What the pool reads from the chain

Apart from the messages it is sent and the block time, everything the pool
contract reads from outside its own storage is a query to a chain module or
to the factory. There is no off-chain feed and no keeper-supplied value.

| Read | Query | Used by | If it fails |
|---|---|---|---|
| Creation-fee budget: OSMO per fee coin, 600s TWAP of the pricing pool | `x/twap` arithmetic TWAP, through the factory's `CommitContext` | every pre-threshold commit, when the creation fee (live or configured) is in the quote coin | the commit reverts |
| Live pool-creation fee coin | `x/poolmanager` params | the crossing, and the call that opens the pool | falls back to the factory's configured fee at crossing, and to the coin secured at crossing when the pool opens |
| Expected output of a swap on **this** pool | `x/poolmanager` `EstimateSwapExactAmountIn` | every `SimpleSwap` and post-threshold commit (the estimate floor); the `simulation` query | in a swap it is treated as zero, so only the caller's `belief_price` floor applies, and a swap whose floor would be zero is refused; the `simulation` query returns an error |
| **This** pool's reserves | `x/poolmanager` `TotalPoolLiquidity` | the circuit breaker; the `pool_state` / `pool_info` queries | the breaker is skipped for that transaction; the queries report zero |
| **This** pool's spot price | `x/poolmanager` `SpotPrice` | the `simulation` query only, to report `spread_amount` | `spread_amount` is reported as zero |
| The pool contract's own balances | `x/bank` balance | the call that opens the pool (is a non-OSMO fee coin still held, and how much is surplus); the emergency drain (what there is to sweep) | treated as zero |
| Factory context | `CommitContext`, `RegisteredRouter`, `EmergencyWithdrawDelaySeconds`, `BluechipWalletAddress` | commits; null-`belief_price` swaps; arming a drain; the recipient of a drain and of the protocol's tokens when the pool opens | commits, null-belief swaps and arming revert; the recipient falls back to the protocol wallet recorded when the pool was created |

Only the first row puts a value on anything using a price from a *different*
market. The estimate, the reserves and the spot price are this pool's own
state on Osmosis, read to protect or describe a trade on that same pool. The
contract does no AMM math of its own: what a swap pays is decided by the GAMM
pool. The contract only sets the minimum output it will accept and forwards
what the pool returns.

---

## Token economics

Each pool's supply is **1,200,000** creator tokens (6-dec ⇒
`1_200_000_000_000` base units). **Nothing is minted at crossing.** The
committers' **500,000 are minted first, in distribution batches**; the
remaining **700,000** (creator, protocol, pool seed) are minted in the
transaction that opens the pool, after the last batch. The split is
validated against canonical constants at config, instantiate, and runtime,
and the current code has no other mint path:

| Recipient | Tokens | % | Notes |
|---|---|---|---|
| Committers | 500,000 | ~41.7% | pro-rata by OSMO committed; airdropped in batches |
| Creator | 325,000 | ~27.1% | minted when the pool opens, after the committer distribution; not vested |
| Protocol wallet | 25,000 | ~2.1% | minted when the pool opens; live-resolved recipient |
| Pool seed | 350,000 | ~29.2% | minted when the pool opens; seeds the GAMM pool (held by the pool contract) |

```
Commit (1000 OSMO)
  ├─ 1%  (10)  → protocol wallet (pre-threshold, part of it is held in the pool toward the GAMM creation fee)
  ├─ 5%  (50)  → creator wallet
  └─ 94% (940) → ledger (pre-threshold)  |  AMM buy (post-threshold)
```

Committer reward: `user_tokens = (user_osmo / total_osmo) × 500,000`; floor-
division dust is settled to the creator on the final batch (not after an
emergency drain). Creator tokens are
**not vested** and creators may commit to their own pools — weigh that when
choosing pool parameters.

### Where a 500,000 OSMO launch goes

With the mainnet launch config (1% + 5% fees, seed cap = threshold) and
evenly divisible commits:

| Flow | Amount |
|---|---|
| Gross commits | 500,000 OSMO |
| Protocol fee (1%), part of it retained to pay the GAMM creation fee | 5,000 OSMO |
| Creator fee (5%), paid to the creator as each commit lands | 25,000 OSMO |
| **Seeded into the native pool** | **470,000 OSMO + 350,000 tokens** |
| Creator excess | none (the cap equals the threshold) |
| Creator tokens, minted when the pool opens | 325,000 |
| Protocol tokens, minted when the pool opens | 25,000 |
| Committer tokens, minted in batches before the pool opens | 500,000 |

**Opening price.** The pool is created 50/50 from the two seeded amounts, so
its first price is simply `seeded OSMO ÷ seeded tokens`. With the launch
config that is 470,000 ÷ 350,000 ≈ **1.343 OSMO per token**, while committers
received theirs at 500,000 OSMO ÷ 500,000 tokens = **1 OSMO per token**,
commit fees included. (When the seed cap is below the net raise, the token
side is reduced in the same proportion, so the opening price is unchanged.)
Nothing in the contract sets or defends a price after that. The pool is an
ordinary constant-product market with the swap fee above, no exit fee and no
pool governor, so its parameters cannot be changed once it exists.

Things a committer should know before funding:

- **A commit is locked in for 18 months.** It cannot be cancelled. If the
  pool has still not reached its threshold 18 months (548 days) after it
  was created, each committer can take back their **net** contribution
  with `WithdrawCommit` — 94% of what they committed, because the 1% and
  5% fees were paid out when each commit landed and are not held by the
  pool. See
  [withdrawing from a pool that never crossed](#withdrawing-from-a-pool-that-never-crossed).
  Once a pool crosses, commits are final.
- The creator's 325,000 tokens are not vested. They are minted in the same
  transaction that opens the pool, after every committer's payout has been
  processed, so nobody can trade on the official pool before that
  transaction. It does not make the first trade simultaneous: the opening
  call is permissionless, and whoever submits it can place a swap right
  behind it in the same transaction.
- An emergency drain between the crossing and the pool opening is terminal:
  the pool is never created and the creator / protocol / pool-seed tokens
  are never minted. Committers can still claim their airdrop.
- If `max_bluechip_lock_per_pool` is ever configured **below** a pool's net
  raise, the difference and a proportional share of the 350,000 pool tokens
  go to the creator after the lock period instead of into liquidity (see
  [Excess liquidity above the lock cap](#excess-liquidity-above-the-lock-cap)).
  These values are snapshotted per pool at creation; check them for the
  specific pool you are funding.

### Withdrawing from a pool that never crossed

```json
{ "withdraw_commit": {} }
```

- **When:** only while the pool has **not** crossed its threshold, and only
  once the pool is at least 18 months old (`COMMIT_WITHDRAW_LOCK_SECONDS`,
  548 days from the pool's creation — not from the individual commit).
- **What you get:** your net contribution, in OSMO. The 6% commit fees are
  not refunded.
- **What it changes:** your gross contribution is subtracted from the
  amount committed toward the threshold, and you are removed from the
  ledger, so you would receive no airdrop if the pool later crosses. It is
  one call for your whole position; there is no partial withdrawal.
- **The pool stays open.** Others can keep committing, you can commit
  again, and the pool can still cross. After it crosses, withdrawal is
  closed for good.
- **Nothing can block it.** It needs no factory query, so a broken fee
  route does not affect it, and it is deliberately not stopped by an admin
  pause.
- **Pools upgraded from older code.** Pools created by code that predates
  the withdrawal feature get their 18-month clock started at the upgrade
  (later than their real creation, so never earlier than promised). A
  commit made before the upgrade has no recorded net amount, so
  `WithdrawCommit` refuses it with an explicit error instead of refunding
  zero. Every pool created by the live mainnet code (1906) has both from
  the start.

```json
{ "commit_withdraw_info": { "wallet": "osmo1..." } }
// { unlock_time, withdrawals_open, committed, refundable }
```

The small part of the protocol's 1% fee that the pool retains toward the
GAMM creation fee is protocol revenue, not committer funds. It stays in
the pool contract if everyone withdraws.

---

## Who can do what, and how fast

`ADMIN_MULTISIG` is both the factory's in-contract admin and its chain-level
(wasmd) migrate admin. Each pool's chain-level admin is the factory.

| Action | Who | Delay | Notes |
|---|---|---|---|
| Pause / unpause a pool | factory admin | **none** | Unpause is refused while an emergency withdraw is armed, and on a drained pool |
| Recover stuck pool state | factory admin | **none** | cursor/flag resets only; moves no funds |
| Emergency withdraw — arm | factory admin | **none** | pauses the pool immediately; post-threshold pools only |
| Emergency withdraw — drain | factory admin | **6h–7d after arming (24h default)** | must execute within 7 days of becoming executable, otherwise cancel and re-arm; sends the pool's LP shares and residual balances to the protocol wallet. Before the pool has opened there are no LP shares, so this is the raised OSMO itself plus any held creation-fee coin |
| Emergency withdraw — cancel | factory admin | none | restores the pause state from before arming; a `Pause` sent while the withdraw was armed is not kept |
| Factory config (fees, threshold, wallet, fee route, delays, pool code id) | factory admin | **48h**, apply within 7d | threshold/fees/caps apply to pools created afterwards; wallet and fee route apply to existing pools too |
| Per-pool config (min commits, cooldown, swap fee) | factory admin | **48h**, apply within 7d | the swap fee can only be changed before the pool's native pool is created |
| Register router | factory admin | **48h**, apply within 7d | |
| Upgrade pools to new code | factory admin | **48h** to start (within 7d) | later batches of a started upgrade have **no** expiry; paused pools are skipped until unpaused |
| Router config (admin, factory) | router admin | **48h** | no apply expiry |
| Migrate the **factory** itself | chain-level migrate admin (`ADMIN_MULTISIG`) | **none on-chain** | new factory code can change or remove every delay in this table |

**What a pause stops.** A pause (and arming an emergency withdraw, which
pauses) stops `Commit` in every phase, `SimpleSwap`, `ContinueDistribution`
— both the batches and the call that opens the pool — and
`ClaimFailedDistribution`. It does **not** stop `WithdrawCommit`,
`ClaimCreatorExcessLiquidity`, `RetryFactoryNotify`,
`SelfRecoverDistribution` (a cursor reset that mints nothing), any query, or
anything done directly on the native Osmosis pool. After a drain the pool
stays paused for good, and `ClaimFailedDistribution` is let through again so
committers can still collect. Whatever the reason for the pause, the error
returned reads "paused due to low liquidity".

Reading this table honestly:

- The 48h timelocks are enforced by the factory's own code. Whoever can
  migrate the factory can replace that code, so the outer trust boundary is
  the multisig (a 2-of-4 SDK multisig at launch), which is a signing
  threshold and **not** a time delay.
- The protocol wallet that receives fees and any emergency drain is
  configured separately from the admin multisig (the deployed value is in
  [the live deployment](#the-live-deployment)). The admin can rotate it
  through the 48h config flow, so check the live factory config for the
  current value.
- A drain is terminal: the pool stays paused and closed to swaps. The
  creator's time-locked excess (if any), already-failed distribution mints,
  and any committer airdrop not yet distributed all remain claimable
  afterwards (`ClaimCreatorExcessLiquidity`, `ClaimFailedDistribution`).
  If the drain happens before the pool opened, the pool is never created,
  the creator / protocol / pool-seed tokens are never minted, and only the
  OSMO part of any creator excess is payable.
- Pending changes: `{ "pending_changes": {} }` on the factory returns the
  pending config, router and upgrade proposals plus the **first 100**
  pending per-pool config updates (no pagination). An armed emergency
  withdraw is read from the pool with `{ "emergency_withdraw_status": {} }`.
  The router's pending config is only visible in its events/raw state.
- Storing the creator-pool code with `Everybody` instantiate permission
  means anyone can instantiate their own copy pointing at their own
  "factory". Such instances are not in the official factory's registry and
  the official router will not route through them, but they are real
  contracts — verify a pool through the factory's `pool_by_address` query.

---

## Batched distribution

The crossing **queues** the 500k airdrop; it pays nobody directly. The
protocol keeper (`keepers/`, `npm run distribution-keeper`) — the protocol's
**only** standing off-chain job — calls the permissionless
`ContinueDistribution` until the ledger drains (40 recipients per
transaction, in address order, 5s per-caller cooldown). There is no keeper
bounty. Each committer receives `floor(their OSMO × 500,000 ÷ threshold)`
tokens; the few base units lost to rounding are minted to the creator with
the final batch. Once the ledger is empty, one further `ContinueDistribution`
call opens the pool (below); the keeper makes it as part of the same loop.

If a pool is emergency-drained before the distribution has finished, the
batch loop never runs again, but nobody loses their airdrop: each remaining
committer claims their own share with `ClaimFailedDistribution` (the same
call that retries a failed mint).

**Nothing can be traded until the distribution finishes.** While any
committer is still waiting, no native pool exists, the creator and protocol
hold no tokens, and `SimpleSwap` / post-threshold `Commit` (and router
routes through the pool) revert with `DistributionInProgress`. When the
ledger is empty, the next `ContinueDistribution` call mints the remaining
splits and creates the pool; trading opens for everyone in that transaction.
The distribution state stays visible (`is_distributing: true`, zero
remaining) until that call succeeds, including after an admin or
self-service recovery restart, so the keeper and
`scripts/continue_distribution.sh` keep calling until the pool has opened
and need no special handling.

If the keeper lags, the launch simply waits until someone (anyone) calls
`ContinueDistribution`; a batch stalled for more than 24h needs the admin
(`RecoverPoolStuckStates`, once an hour has passed without progress or after
five consecutive empty batches) or anyone (`SelfRecoverDistribution`, after
7d) to restart it first. A restart only resets the cursor; nobody is paid
twice, because each ledger row is deleted as it is paid. The pool-opening
call itself is not subject to the stall timeout.

Committers who have already received tokens could in principle trade them
between themselves or create their own pool before the official one opens;
the contract cannot prevent transfers of a token someone holds. What it
guarantees is that no official liquidity, creator supply or protocol supply
exists until every committer has been paid.

```json
{ "continue_distribution": {} }
```

---

## Key queries

```json
{ "is_fully_commited": {} }
// "fully_committed"  |  { "in_progress": { "raised": "...", "target": "500000000000" } }

{ "simulation": { "offer_asset": { "info": { "bluechip": { "denom": "uosmo" } }, "amount": "1000000" } } }
// { return_amount, spread_amount, commission_amount } — quoted from the native pool (once it exists)

{ "native_pool_id": {} }
// { pool_id, lp_share_denom } — both null until the pool has opened

{ "creator_earnings": {} }
// creator wallet, locked excess (+ claimable_now), is_threshold_hit, threshold_crossed_at

{ "distribution_state": {} }        // live airdrop cursor + is_stalled; null once the pool has opened
{ "emergency_withdraw_status": {} } // armed drain (executable-from / expires-at) + drained flag
{ "commit_withdraw_info": { "wallet": "osmo1..." } } // 18-month unlock time + what the wallet would get back
{ "analytics": {} }                 // volume/commit/swap counters for indexers

{ "pool_state": {} }                // live reserves of the native pool, read from x/poolmanager (zero before it opens)
{ "committing_info": { "wallet": "osmo1..." } }  // that wallet's commit record, or null
{ "last_commited": { "wallet": "osmo1..." } }    // has_committed + last payment (`last_committed` is accepted too)
{ "pool_commits": { "pool_contract_address": "osmo1...", "min_payment_native": null,
                    "after_timestamp": null, "start_after": null, "limit": 30 } }  // paged committer list (limit ≤ 100)
{ "fee_info": {} }                  // the two commit fee rates + the creator and protocol wallets recorded at creation
{ "factory_notify_status": {} }     // whether the crossing notification to the factory is waiting for a retry
{ "is_paused": {} }                 // true while paused, including an armed or executed emergency withdraw
{ "pair": {} }                      // the two assets and the pool contract address
```

`simulation` quotes with `x/poolmanager`'s `EstimateSwapExactAmountIn`, so
`return_amount` already has the pool's swap fee taken out; `commission_amount`
is always zero and `spread_amount` is the gap to the pool's spot price. A
commit record is removed when its owner uses `WithdrawCommit`.

Factory: `{ "pools": { "start_after": null, "limit": 30 } }` pages the registry;
`{ "pool_by_address": { "pool_addr": "osmo1..." } }` is the authoritative
lookup the router uses; `{ "creator_token_info": { "pool_id": 1 } }` returns
the denom + on-chain total supply; `{ "pending_changes": {} }` exposes the
pending timelocked config / router / upgrade proposals and the first 100
pending per-pool config updates.

---

## Key constants

| Parameter | Value | Where |
|---|---|---|
| Commit threshold | 500,000 OSMO (`500000000000`, 6-dec native base units; expected to be retuned over time via the 48h config flow — applies to pools created after the change) | factory config |
| Token supply per pool | 1,200,000 (500k committers minted in batches first; 325k creator / 25k protocol / 350k pool seed minted when the pool opens) | `THRESHOLD_PAYOUT_*_BASE_UNITS` |
| Commit fees | 1% protocol + 5% creator | commits only |
| GAMM swap fee (LP) | 0.3% default (0.1%–10% bounds); adjustable only **before** the native pool is created, fixed afterwards | `DEFAULT_LP_FEE` → pool `swap_fee` |
| Min commit (pre / post) | 115 OSMO / 25 OSMO (ceiling 25,000 OSMO) | `DEFAULT_MIN_COMMIT_NATIVE_*` |
| Circuit-breaker floor | OSMO side at 25% of its seed (creator-token side not checked) | `BREAKER_FLOOR_PERCENT` |
| Commit/swap cooldown | 13 s / wallet on direct calls (router-routed and native trades not limited); per-pool tunable 0–24 h | `DEFAULT_SWAP_RATE_LIMIT_SECS` |
| Slippage tolerance (`max_spread`) | 0.5% default; 5% cap (10% with `allow_high_max_spread`, `SimpleSwap` only) | `DEFAULT_SLIPPAGE` |
| Native pool shape | 50/50 weights, exit fee 0, no pool governor | `create_balancer_pool_msg` |
| Commit withdrawal unlock | 548 days after pool creation; uncrossed pools only | `COMMIT_WITHDRAW_LOCK_SECONDS` |
| Max OSMO lock per pool | config; mainnet sets it to the full threshold (500,000 OSMO) so the whole net raise is seeded and no creator excess arises | `max_bluechip_lock_per_pool` |
| Creator excess lock | 7 days (config), then claim once | `CreatorExcessLiquidity.unlock_time` |
| Fee-TWAP window | 600 s trailing | `FEE_TWAP_WINDOW_SECONDS` |
| Fee-TWAP plausibility ceiling | 1,000 uosmo / fee base unit | `MAX_NATIVE_PER_FEE_UNIT` |
| Fee-swap margin | 20% over the TWAP budget, clamped to the retained reserve | `FEE_SWAP_MARGIN_BPS` |
| GAMM creation fee | live x/poolmanager param (osmosis-1: 20 alloyed USDC; swapped from the 1%-retention reserve at crossing and held until the pool opens, spend clamped to that reserve) | funded from the 1% reserve |
| Admin timelock | 48 h on config / pool-config / router / upgrade proposals; apply expires 7 d after the timelock (upgrade continuation batches and router config do not expire). Pause, unpause and recovery are immediate | `ADMIN_TIMELOCK_SECONDS` / `ADMIN_APPLY_WINDOW_SECONDS` |
| Emergency-withdraw delay | 6 h – 7 d (24 h default); the armed drain must execute within 7 d | factory config / `EMERGENCY_WITHDRAW_EXECUTION_WINDOW_SECONDS` |
| Distribution batch | 40 / tx; 5 s per-caller cooldown; refused after 24 h without progress until restarted (admin after 1 h or 5 empty batches / public after 7 d) | `MAX_DISTRIBUTIONS_PER_TX` / `DISTRIBUTION_STALL_TIMEOUT_SECONDS` |
| Creator token decimals | 6 (enforced) | `validate_creator_token_info` |

---

## How this is validated

Two layers, both runnable from this repo:

**323 workspace unit/property tests** (mock chain): every fee split, gate,
recovery path, and the crossing-conservation property test
(`creator-pool/src/testing/invariant_tests.rs`).

**An 11-test end-to-end suite on the real chain modules**
(`integration-tests/`, osmosis-test-tube): the contracts run against an
in-process Osmosis chain binary — real tokenfactory, gamm, poolmanager, and
twap modules, not mocks. It covers:

1. **Factory instantiate against a live TWAP route** — the fee-route probe
   accepts a working pricing pool and refuses a dead one.
2. **Full lifecycle** — create → commit → cross → distribute → pool opens →
   swap, with the real `MsgCreateBalancerPool`, reply protobuf decode, and
   TokenFactory mints.
3. **Mainnet-shape crossing** — the pool buys a 20-USDC creation fee by
   swapping its OSMO retention through a live pricing pool at crossing,
   holds it through the distribution, and pays it when the pool opens.
4. **TWAP orientation** — a 25:1-price pricing pool proves the fee budget is
   quoted native-per-fee-unit, not the inverse.
5. **Third-party LP join/exit** — outside LPs join and exit the native pool;
   the seed position stays in the pool contract.
6. **Mid-crossing atomicity** — an injected module failure mid-crossing
   reverts ledger, fees, and funds in full; the same pool then crosses,
   distributes and opens cleanly.
7. **Unroutable fee fail-closed** — an unroutable live fee denom bricks the
   crossing with an actionable error until the route is restored, then
   recovers.
8. **Router end-to-end** — registration timelock, belief-price gate, and the
   no-wedge path.
9. **Commit withdrawal** — refused before 18 months; after a real 548-day
   time jump each committer gets their net back by bank transfer and the
   committed total drops accordingly.
10. **Strict messages** — a commit with a misspelt field is refused by name
    before any funds move; the same commit spelled correctly goes through,
    with or without its optional fields.
11. **Factory admin forwards** — pause, unpause, recovery, a per-pool config
    update through the 48h timelock, and emergency withdraw + cancel, each
    sent by the real factory, are accepted by the pool.

---

## Development

```bash
cargo test --workspace                      # unit + property tests (mock chain)
cargo clippy --workspace --tests -- -D warnings
cargo fmt --all -- --check
make optimize-all                           # deterministic wasm → artifacts/*.wasm
```

Current suite: **creator-pool 182, factory 109, router 24, pool-core 8**
(includes the crossing-conservation property test). Ship the factory **`prod`**
optimizer build only (real 48h timelocks); the `integration_short_timing`
build is for shell tests and is CI-guarded against shipping.

### Osmosis integration tests (`integration-tests/`)

An **excluded** crate runs the contracts against a real in-process Osmosis
chain via `osmosis-test-tube`, exercising what mocks can't (real
`MsgCreateBalancerPool`, the reply protobuf decode, TokenFactory mints,
`MsgSwapExactAmountIn`, and live `x/twap` reads). It needs a chain-capable
toolchain + built wasm — see `integration-tests/README.md`. It is not built
by a normal `cargo test`.

### Layout

```
factory/  creator-pool/  router/
packages/{pool-core, pool-factory-interfaces, easy-addr}
integration-tests/   # osmosis-test-tube e2e (excluded from workspace)
keepers/             # off-chain bot: distribution keeper
frontend/            # reference UI
docs/                # OSMOSIS_DEPLOY.md, FRONTEND_MIGRATION.md
deploy_osmosis.sh    # store + instantiate + verify (testnet & mainnet)
```

### Deploy

```bash
./deploy_osmosis.sh osmo_testnet.env       # testnet
./deploy_osmosis.sh osmosis_mainnet.env    # mainnet (wasm uploads governance-gated)
```

The live mainnet deployment ([addresses](#the-live-deployment)) was made
with `osmosis_mainnet.env`: wasm uploads went through governance (factory
code 1904 via prop #1043, creator-pool code 1906 via prop #1070, router
code 1903). That env sets `GAMM_POOL_CREATION_FEE="0"`: the configured
creation fee is only a floor, and the contracts size the budget against
max(configured, live `x/poolmanager` fee) and resolve the live coin at
crossing and when the pool opens, so 0 means "track the chain's fee
exactly" (20 alloyed USDC at launch).

The script stores the wasms, instantiates factory + router, then verifies by
reading config back and probing the `CommitContext` query — you see the live
GAMM fee coin and fee-swap budget before calling it done. There is no
off-chain service to start before deploying; the distribution keeper is the
only standing job, and it only matters once a pool crosses. Set
`ADMIN_MULTISIG` to your multisig — it becomes both the wasmd migrate admin
and the in-contract admin, and mainnet deploys refuse to run without it.

---

## Links

- BlueChip explorer: https://bluechipsblockexplorer.com
- Website: https://www.bluechip.link/home
- Discord: https://discord.gg/gfdWgHFY
- Twitter: https://x.com/BlueChipCreate
