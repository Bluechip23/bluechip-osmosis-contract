// Explicit StdFee construction for CosmWasm execute calls. Osmosis
// enforces a non-zero base fee (EIP-1559-style fee market), so a
// `{ amount: [], gas }` fee is rejected by mainnet nodes — and the base
// fee MOVES (~0.03 uosmo/gas at launch). 0.04 leaves headroom above it
// (matches the GAMM signing client's default in osmosisGamm.ts); only
// gas actually used is paid. Live value:
//   https://lcd.osmosis.zone/osmosis/txfees/v1beta1/cur_eip_base_fee

export const GAS_PRICE_UOSMO_PER_GAS = 0.04;

export function stdFee(gasLimit: number | string, denom = 'uosmo') {
    const gas = Number(gasLimit);
    return {
        amount: [{ denom, amount: Math.ceil(gas * GAS_PRICE_UOSMO_PER_GAS).toString() }],
        gas: gas.toString(),
    };
}
