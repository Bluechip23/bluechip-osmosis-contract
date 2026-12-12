import React, { useState } from 'react';
import {
    Dialog,
    DialogTitle,
    DialogContent,
    DialogActions,
    Button,
    TextField,
    Box,
    Alert,
    Typography,
    IconButton,
    Tooltip
} from '@mui/material';
import ContentCopyIcon from '@mui/icons-material/ContentCopy';
import CloseIcon from '@mui/icons-material/Close';
import { TokenModalProps, toMicroUnits, DEFAULT_CHAIN_CONFIG, getBluechipDenom } from '../../types/FrontendTypes';
import { explainContractError } from '../../lib/contractErrors';
import { stdFee } from '../../lib/fees';

const CommitModal: React.FC<TokenModalProps> = ({
    open,
    onClose,
    token,
    client,
    address
}) => {
    const [amount, setAmount] = useState('');
    const [maxSpread, setMaxSpread] = useState('0.005');
    const [deadline, setDeadline] = useState('20');
    const [status, setStatus] = useState('');
    const [txHash, setTxHash] = useState('');
    const [copySuccess, setCopySuccess] = useState(false);
    const [loading, setLoading] = useState(false);

    const handleCommit = async () => {
        if (!client || !address) {
            setStatus('Please connect wallet');
            return;
        }

        try {
            setLoading(true);
            setStatus('Subscribing...');
            setTxHash('');

            const amountVal = parseFloat(amount);
            if (isNaN(amountVal) || amountVal <= 0) {
                setStatus('Error: Please enter a valid positive amount');
                setLoading(false);
                return;
            }

            const amountInMicroUnits = toMicroUnits(amount, DEFAULT_CHAIN_CONFIG.coinDecimals);

            // Pool denom is configurable per-pool; read it from the pool's pair
            // query rather than assuming DEFAULT_CHAIN_CONFIG.nativeDenom.
            const pairInfo = await client.queryContractSmart(token.poolAddress, { pair: {} });
            const bluechipDenom =
                getBluechipDenom(pairInfo.asset_infos) ?? DEFAULT_CHAIN_CONFIG.nativeDenom;

            const thresholdStatus = await client.queryContractSmart(token.poolAddress, {
                is_fully_commited: {}
            });
            const isThresholdCrossed = thresholdStatus === 'fully_committed';
            const deadlineInNs = deadline && parseFloat(deadline) > 0
                ? ((Date.now() + parseFloat(deadline) * 60 * 1000) * 1_000_000).toString()
                : null;

            // Post-threshold a commit swaps its net bluechip through the native
            // pool. The pool now REQUIRES an explicit belief_price on that path
            // (there is no end-to-end minimum_receive backstop as there is on
            // the multi-hop router), so derive one from a live simulation taken
            // at submit time. Fixing belief_price here — rather than relying on
            // the pool's execution-time estimate — is what actually bounds
            // sandwiching: if the price moves against the user before the tx
            // lands, the swap reverts instead of filling at the worse price.
            // Pre-threshold commits do not swap and leave belief_price null.
            let beliefPrice: string | null = null;
            if (isThresholdCrossed) {
                // A crossed pool may still be distributing tokens to its
                // committers — post-threshold commits are refused until that
                // completes, so surface the precise reason before quoting.
                const dist = await client.queryContractSmart(token.poolAddress, { distribution_state: {} });
                if (dist) {
                    setStatus('Error: this pool is still distributing tokens to its committers — commits reopen once the distribution completes.');
                    setLoading(false);
                    return;
                }
                const sim = await client.queryContractSmart(token.poolAddress, {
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
                    setLoading(false);
                    return;
                }
                // belief_price = offer / expected_out (offer-per-ask), the
                // convention the pool uses to build its slippage floor.
                beliefPrice = (Number(amountInMicroUnits) / expectedOut).toFixed(18);
            }

            const commitMsg = {
                asset: {
                    info: { bluechip: { denom: bluechipDenom } },
                    amount: amountInMicroUnits
                },
                transaction_deadline: deadlineInNs,
                belief_price: beliefPrice,
                max_spread: (isThresholdCrossed && maxSpread && parseFloat(maxSpread) > 0)
                    ? maxSpread : null as string | null
            };

            const msg = { commit: commitMsg };
            const funds = [{ denom: bluechipDenom, amount: amountInMicroUnits }];

            // Gas: a pre-threshold commit MIGHT be the one that crosses the
            // threshold, which in a single tx mints the 4 splits, creates the
            // native GAMM pool (~1M gas alone), sets up distribution, and
            // notifies the factory — far heavier than a plain commit. Budget
            // generously while pre-threshold; a post-threshold commit is just
            // a swap leg and needs much less.
            const gas = isThresholdCrossed ? '800000' : '3000000';

            const result = await client.execute(
                address,
                token.poolAddress,
                msg,
                stdFee(gas),
                'Commit',
                funds
            );

            setTxHash(result.transactionHash);
            setStatus('Success! Transaction confirmed.');
        } catch (err) {
            console.error('Commit error:', err);
            setStatus('Error: ' + explainContractError(err).message);
            setTxHash('');
        } finally {
            setLoading(false);
        }
    };

    const handleCopyTxHash = () => {
        navigator.clipboard.writeText(txHash);
        setCopySuccess(true);
        setTimeout(() => setCopySuccess(false), 2000);
    };

    const handleClose = () => {
        setAmount('');
        setStatus('');
        setTxHash('');
        onClose();
    };

    return (
        <Dialog open={open} onClose={handleClose} maxWidth="sm" fullWidth>
            <DialogTitle>
                <Box sx={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
                    <Typography variant="h6">
                        Subscribe to {token.symbol}
                    </Typography>
                    <IconButton onClick={handleClose} size="small">
                        <CloseIcon />
                    </IconButton>
                </Box>
            </DialogTitle>

            <DialogContent>
                <Box sx={{ display: 'flex', flexDirection: 'column', gap: 2, pt: 1 }}>
                    <Typography variant="body2" color="text.secondary">
                        Commit funds to {token.name} ({token.symbol})
                    </Typography>

                    <TextField
                        label="Amount (OSMO)"
                        value={amount}
                        onChange={(e) => setAmount(e.target.value)}
                        type="number"
                        fullWidth
                        helperText="Amount of OSMO to commit"
                    />

                    <TextField
                        label="Max Spread"
                        value={maxSpread}
                        onChange={(e) => setMaxSpread(e.target.value)}
                        fullWidth
                        helperText="e.g. 0.005 for 0.5%"
                    />

                    <TextField
                        label="Deadline (minutes)"
                        value={deadline}
                        onChange={(e) => setDeadline(e.target.value)}
                        type="number"
                        fullWidth
                        helperText="Transaction deadline"
                    />

                    {status && (
                        <Alert
                            severity={
                                status.includes('Success') ? 'success' :
                                    status.includes('Error') ? 'error' : 'info'
                            }
                        >
                            {status}
                        </Alert>
                    )}

                    {txHash && (
                        <Box
                            sx={{
                                p: 2,
                                bgcolor: 'success.light',
                                borderRadius: 1,
                                border: '1px solid',
                                borderColor: 'success.main'
                            }}
                        >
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
                                <Tooltip title={copySuccess ? 'Copied!' : 'Copy'}>
                                    <IconButton
                                        size="small"
                                        onClick={handleCopyTxHash}
                                        color={copySuccess ? 'success' : 'primary'}
                                    >
                                        <ContentCopyIcon fontSize="small" />
                                    </IconButton>
                                </Tooltip>
                            </Box>
                        </Box>
                    )}
                </Box>
            </DialogContent>

            <DialogActions sx={{ px: 3, pb: 2 }}>
                <Button onClick={handleClose}>Cancel</Button>
                <Button
                    variant="contained"
                    color="secondary"
                    onClick={handleCommit}
                    disabled={loading || !amount}
                >
                    {loading ? 'Processing...' : 'Subscribe'}
                </Button>
            </DialogActions>
        </Dialog>
    );
};

export default CommitModal;