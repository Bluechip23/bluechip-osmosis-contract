import React, { useState } from 'react';
import { Card, CardContent, Typography, TextField, Button, Box, Alert, Tabs, Tab, IconButton, Tooltip } from '@mui/material';
import ContentCopyIcon from '@mui/icons-material/ContentCopy';
import CommitTracker from './CommitTracker';
import { SigningCosmWasmClient } from '@cosmjs/cosmwasm-stargate';
import { DEFAULT_CHAIN_CONFIG, getBluechipDenom } from '../types/FrontendTypes';
import { explainContractError } from '../lib/contractErrors';
import { stdFee } from '../lib/fees';

interface CommitProps {
    client: SigningCosmWasmClient | null;
    address: string;
}

const Commit = ({ client, address }: CommitProps) => {
    const [tab, setTab] = useState(0);
    const [targetContractAddress, setTargetContractAddress] = useState('');
    const [amount, setAmount] = useState('');
    const [maxSpread, setMaxSpread] = useState('0.005'); // Default 0.5%
    const [deadline, setDeadline] = useState('20'); // Default 20 minutes
    const [status, setStatus] = useState('');
    const [txHash, setTxHash] = useState('');
    const [copySuccess, setCopySuccess] = useState(false);
    const [withdrawInfo, setWithdrawInfo] = useState<{
        unlock_time: string;
        withdrawals_open: boolean;
        committed: string;
        refundable: string;
    } | null>(null);
    const [withdrawStatus, setWithdrawStatus] = useState('');

    const handleSubscribe = async () => {
        if (!client || !address || !targetContractAddress) {
            setStatus('Please connect wallet and set contract address');
            return;
        }
        try {
            setStatus('Subscribing...');
            setTxHash('');
            setCopySuccess(false);

            const amountVal = parseFloat(amount);
            if (isNaN(amountVal) || amountVal <= 0) {
                setStatus('Error: Please enter a valid positive amount');
                return;
            }
            const amountInMicroUnits = Math.floor(amountVal * 1_000_000).toString();

            // Pool denom is configurable per-pool; read it from the pool's pair {} query
            // rather than assuming DEFAULT_CHAIN_CONFIG.nativeDenom.
            const pairInfo = await client.queryContractSmart(targetContractAddress, { pair: {} });
            const bluechipDenom = getBluechipDenom(pairInfo.asset_infos) ?? DEFAULT_CHAIN_CONFIG.nativeDenom;

            const thresholdStatus = await client.queryContractSmart(targetContractAddress, {
                is_fully_commited: {}
            });
            const isThresholdCrossed = thresholdStatus === 'fully_committed';
            const deadlineInNs = deadline && parseFloat(deadline) > 0
                ? ((Date.now() + (parseFloat(deadline) * 60 * 1000)) * 1000000).toString()
                : null;

            // Post-threshold the commit swaps its net bluechip through the
            // native pool, and the pool now REQUIRES an explicit belief_price
            // there (no minimum_receive backstop as on the router). Derive it
            // from a live simulation at submit time so the user's downside is
            // fixed to the quoted price and a front-run reverts the swap.
            // Pre-threshold commits do not swap and leave belief_price null.
            let beliefPrice: string | null = null;
            if (isThresholdCrossed) {
                // A crossed pool may still be distributing tokens to its
                // committers — post-threshold commits are refused until that
                // completes, so surface the precise reason before quoting.
                const dist = await client.queryContractSmart(targetContractAddress, { distribution_state: {} });
                if (dist) {
                    setStatus('Error: this pool is still distributing tokens to its committers — commits reopen once the distribution completes.');
                    return;
                }
                const sim = await client.queryContractSmart(targetContractAddress, {
                    simulation: {
                        offer_asset: {
                            info: { bluechip: { denom: bluechipDenom } },
                            amount: amountInMicroUnits
                        }
                    }
                });
                const expectedOut = Number(sim?.return_amount ?? 0);
                if (!Number.isFinite(expectedOut) || expectedOut <= 0) {
                    setStatus('Error: could not quote this commit (insufficient pool liquidity?)');
                    return;
                }
                // belief_price = offer / expected_out (offer-per-ask).
                beliefPrice = (Number(amountInMicroUnits) / expectedOut).toFixed(18);
            }

            const commitMsg = {
                asset: {
                    info: {
                        bluechip: { denom: bluechipDenom }
                    },
                    amount: amountInMicroUnits
                },
                transaction_deadline: deadlineInNs,
                belief_price: beliefPrice,
                max_spread: (isThresholdCrossed && maxSpread && parseFloat(maxSpread) > 0)
                    ? maxSpread : null as string | null
            };

            const msg = {
                commit: commitMsg
            };

            const funds = [{ denom: bluechipDenom, amount: amountInMicroUnits }];

            console.log('Sending commit message:', JSON.stringify(msg, null, 2));
            console.log('With funds:', funds);

            // A pre-threshold commit might be the one that crosses (mint 4
            // splits + create the native GAMM pool + set up distribution +
            // notify factory), so budget generously; a post-threshold commit
            // is just a swap leg.
            const gas = isThresholdCrossed ? "800000" : "3000000";

            const result = await client.execute(
                address,
                targetContractAddress,
                msg,
                stdFee(gas),
                "Commit",
                funds
            );
            console.log("Transaction Hash:", result.transactionHash);
            setTxHash(result.transactionHash);
            setStatus('Success! Transaction confirmed.');
        } catch (err) {
            console.error('Full error:', err);
            // Commits fail closed on any contract rejection (fee-route
            // outage, minimum size, rate limit). Nothing is transferred in
            // that case, so explain it rather than surfacing the raw
            // contract string.
            setStatus('Error: ' + explainContractError(err).message);
            setTxHash('');
        }
    };

    const handleCopyTxHash = () => {
        navigator.clipboard.writeText(txHash);
        setCopySuccess(true);
        setTimeout(() => setCopySuccess(false), 2000);
    };

    // `commit_withdraw_info { wallet }` — when withdrawals unlock for this
    // pool (creation + 18 months) and what this wallet would get back.
    const handleCheckWithdraw = async () => {
        if (!client || !targetContractAddress) {
            setWithdrawStatus('Please connect wallet and set contract address');
            return;
        }
        try {
            setWithdrawStatus('Checking...');
            const info = await client.queryContractSmart(targetContractAddress, {
                commit_withdraw_info: { wallet: address || null }
            });
            setWithdrawInfo(info);
            setWithdrawStatus('');
        } catch (err) {
            setWithdrawInfo(null);
            setWithdrawStatus('Error: ' + explainContractError(err).message);
        }
    };

    // `withdraw_commit {}` — take back the net (post-fee) contribution from a
    // pool that has NOT crossed its threshold, once the pool is 18 months
    // old. One-shot; takes no funds; closed for good once the pool crosses.
    const handleWithdrawCommit = async () => {
        if (!client || !address || !targetContractAddress) {
            setWithdrawStatus('Please connect wallet and set contract address');
            return;
        }
        try {
            setWithdrawStatus('Withdrawing...');
            const result = await client.execute(
                address,
                targetContractAddress,
                { withdraw_commit: {} },
                stdFee('400000'),
                'Withdraw Commit',
                []
            );
            setWithdrawStatus(`Success! Tx Hash: ${result.transactionHash}`);
            setWithdrawInfo(null);
        } catch (err) {
            console.error('Withdraw error:', err);
            setWithdrawStatus('Error: ' + explainContractError(err).message);
        }
    };

    return (
        <Card sx={{ mb: 2 }}>
            <CardContent>
                <Typography variant="h6" gutterBottom>Subscribe & Track</Typography>

                <Tabs value={tab} onChange={(e, v) => setTab(v)} sx={{ mb: 2 }}>
                    <Tab label="Subscribe" />
                    <Tab label="Progress" />
                    <Tab label="Withdraw" />
                </Tabs>

                {tab === 0 && (
                    <Box sx={{ display: 'flex', flexDirection: 'column', gap: 2 }}>
                        <TextField
                            label="Contract Address (Creator Pool Address)"
                            value={targetContractAddress}
                            onChange={(e) => setTargetContractAddress(e.target.value)}
                            placeholder="wasm1..."
                            helperText="Address of the pool contract"
                        />
                        <TextField
                            label="Amount (bluechip)"
                            value={amount}
                            onChange={(e) => setAmount(e.target.value)}
                            type="number"
                            helperText="Amount of bluechip tokens to commit"
                        />

                        <TextField
                            label="Max Spread (Decimal)"
                            value={maxSpread}
                            onChange={(e) => setMaxSpread(e.target.value)}
                            helperText="e.g. 0.005 for 0.5%"
                        />

                        <TextField
                            label="Deadline (minutes)"
                            value={deadline}
                            onChange={(e) => setDeadline(e.target.value)}
                            type="number"
                            helperText="Transaction deadline in minutes"
                        />

                        <Button variant="contained" color="primary" onClick={handleSubscribe}>
                            Subscribe
                        </Button>
                        {status && <Alert severity={status.includes('Success') ? 'success' : status.includes('Error') ? 'error' : 'info'}>{status}</Alert>}

                        {txHash && (
                            <Box sx={{
                                p: 2,
                                bgcolor: 'success.light',
                                borderRadius: 1,
                                border: '1px solid',
                                borderColor: 'success.main'
                            }}>
                                <Typography variant="subtitle2" sx={{ mb: 1, fontWeight: 'bold' }}>
                                    Transaction Hash:
                                </Typography>
                                <Box sx={{ display: 'flex', alignItems: 'center', gap: 1 }}>
                                    <Typography
                                        variant="body2"
                                        sx={{
                                            fontFamily: 'monospace',
                                            wordBreak: 'break-all',
                                            flex: 1,
                                            fontSize: '0.85rem'
                                        }}
                                    >
                                        {txHash}
                                    </Typography>
                                    <Tooltip title={copySuccess ? "Copied!" : "Copy to clipboard"}>
                                        <IconButton
                                            size="small"
                                            onClick={handleCopyTxHash}
                                            color={copySuccess ? "success" : "primary"}
                                        >
                                            <ContentCopyIcon fontSize="small" />
                                        </IconButton>
                                    </Tooltip>
                                </Box>
                            </Box>
                        )}
                    </Box>
                )}

                {tab === 1 && (
                    <CommitTracker client={client} address={address} contractAddress={targetContractAddress} />
                )}

                {tab === 2 && (
                    <Box sx={{ display: 'flex', flexDirection: 'column', gap: 2 }}>
                        <Typography variant="body2" color="text.secondary">
                            If a pool has not reached its funding goal 18 months after it
                            was created, you can take back your net contribution (the
                            commit fees already paid out are not refunded). Withdrawals
                            close for good once a pool crosses its threshold.
                        </Typography>
                        <TextField
                            label="Contract Address (Creator Pool Address)"
                            value={targetContractAddress}
                            onChange={(e) => setTargetContractAddress(e.target.value)}
                            placeholder="osmo1..."
                            helperText="Address of the pool contract"
                        />
                        <Button variant="outlined" onClick={handleCheckWithdraw}>
                            Check Withdrawal Status
                        </Button>
                        {withdrawInfo && (
                            <Box sx={{ p: 2, bgcolor: 'info.light', borderRadius: 1 }}>
                                <Typography variant="body2">
                                    Withdrawals open: {withdrawInfo.withdrawals_open ? 'Yes' : 'No'}
                                </Typography>
                                <Typography variant="body2">
                                    Unlocks at: {new Date(parseInt(withdrawInfo.unlock_time) / 1_000_000).toLocaleString()}
                                </Typography>
                                <Typography variant="body2">
                                    Your committed total: {(parseInt(withdrawInfo.committed) / 1_000_000).toLocaleString()} OSMO
                                </Typography>
                                <Typography variant="body2">
                                    Refundable (net of fees): {(parseInt(withdrawInfo.refundable) / 1_000_000).toLocaleString()} OSMO
                                </Typography>
                            </Box>
                        )}
                        <Button
                            variant="contained"
                            color="warning"
                            onClick={handleWithdrawCommit}
                            disabled={!client || !address || !targetContractAddress ||
                                (withdrawInfo !== null && !withdrawInfo.withdrawals_open)}
                        >
                            Withdraw Commit
                        </Button>
                        {withdrawStatus && (
                            <Alert severity={withdrawStatus.includes('Success') ? 'success' : withdrawStatus.includes('Error') ? 'error' : 'info'}>
                                {withdrawStatus}
                            </Alert>
                        )}
                    </Box>
                )}
            </CardContent>
        </Card>
    );
};

export default Commit;
