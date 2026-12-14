# BlueChip Reference Frontend

A small React (Vite) app that exercises every user-facing entry point of
the BlueChip creator-pool contracts on Osmosis: connect a wallet, create
a pool, subscribe (commit), track funding progress, buy/sell the creator
token, withdraw a commit from a pool that never crossed, and add/remove
liquidity on the native GAMM pool a crossed pool seeds.

It is a **reference and testing tool** — the code in each component is
deliberately plain so it can be copied into other sites. For a
creator-facing, copy-paste walkthrough of the same flows (including a
no-code widget), see [`../docs/FRONTEND_MIGRATION.md`](../docs/FRONTEND_MIGRATION.md).

## Run it (connects to the live chain by default)

You need [Node.js](https://nodejs.org) 18+ and the
[Keplr](https://www.keplr.app/get) browser extension.

```bash
cd frontend
npm install
npm run dev        # http://localhost:5173
```

That's the whole setup: with no configuration the app targets the **live
osmosis-1 deployment** — public endpoints (`rpc.osmosis.zone` /
`lcd.osmosis.zone`) and the live factory
`osmo13e4026ryv93zasye5p2sp3rrmtq2n89vz5dq7mdyy28z3ushquqsyqg3y4`
(see `src/types/FrontendTypes.tsx`). Click **Connect Osmosis**, approve
the site in Keplr, and every button signs real transactions with your
wallet — amounts and fees (paid in OSMO) are shown in Keplr before you
approve anything.

To build for hosting:

```bash
npm run build      # static bundle in dist/ — host it anywhere
```

## Pointing it somewhere else

Copy `.env.local.example` to `.env.local` and set any of:

| Variable | Purpose |
| --- | --- |
| `VITE_CHAIN_ID` | Chain to sign against (`osmosis-1` default; `osmo-test-5` for the testnet deployment) |
| `VITE_RPC_ENDPOINT` / `VITE_REST_ENDPOINT` | Your own node or a testnet endpoint |
| `VITE_FACTORY_ADDRESS` | A different factory deployment |

The testnet values are pre-filled (commented out) in the example file —
uncomment all four to dry-run against osmo-test-5 with faucet OSMO
instead of real funds.

## What each screen does

| Screen | Contract call(s) |
| --- | --- |
| Wallet | Keplr `enable` + SigningCosmWasmClient (gas priced at 0.04 uosmo/gas — above the moving mainnet base fee) |
| Create Pool | factory `create` (flat OSMO creation fee read live from `factory {}` and attached automatically) |
| Subscribe | pool `commit` (post-threshold: derives the required `belief_price` from a live `simulation`; refuses to send while the supporter airdrop is distributing) |
| Progress | pool `is_fully_commited` + `pool_commits` (micro-OSMO, converted for display) |
| Withdraw | pool `commit_withdraw_info` + `withdraw_commit` (18-month exit from a pool that never crossed) |
| Buy / Sell | pool `simple_swap` (both directions; `belief_price` required — the app aborts if the pool can't be quoted) |
| Liquidity | native GAMM `MsgJoinPool` / `MsgExitPool` against the pool id from `native_pool_id` |

Pre-launch, dry-run the full lifecycle on testnet: create a pool, commit
past its (testnet-sized) threshold, watch the distribution finish, then
trade and LP.
