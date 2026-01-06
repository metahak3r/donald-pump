const anchor = require('@project-serum/anchor');
const { SystemProgram, Keypair, PublicKey } = require('@solana/web3.js');
const assert = require('assert');
const bs58 = require('bs58');

describe('donald_pump finalize flow', () => {
  // Increase mocha timeout for local validator ops
  it('initializes operator config, finalizes a round and claims payout', async () => {
    const provider = anchor.AnchorProvider.local();
    anchor.setProvider(provider);
    const program = anchor.workspace.donald_pump || anchor.workspace.DonaldPump;

    const operator = provider.wallet.payer;

    // derive operator_config PDA
    const [operatorConfigPDA] = await PublicKey.findProgramAddress([Buffer.from('operator_config')], program.programId);

    // initialize operator config with a 1-second dispute window for test
    const disputeWindowSecs = new anchor.BN(1);
    await program.rpc.initOperatorConfig(operator.publicKey, disputeWindowSecs, operator.publicKey, operator.publicKey, {
      accounts: {
        operatorConfig: operatorConfigPDA,
        operator: operator.publicKey,
        systemProgram: SystemProgram.programId,
      },
      signers: [operator],
    });

    // Prepare a round
    const round_id = Math.floor(Date.now() / 1000 / 600);
    const roundIdLE = Buffer.alloc(8);
    roundIdLE.writeBigUInt64LE(BigInt(round_id));

    const [roundStatePDA] = await PublicKey.findProgramAddress([Buffer.from('round'), roundIdLE], program.programId);
    const [roundPotPDA] = await PublicKey.findProgramAddress([Buffer.from('pot'), roundIdLE], program.programId);

    // Create a winner keypair and ensure it exists (airdrop some lamports)
    const winner = Keypair.generate();
    await provider.connection.requestAirdrop(winner.publicKey, 1_000_000_000);

    // Fund the round pot (simulate 3 plays of 9_500_000 lamports each)
    const total_pot = 3 * 9_500_000;
    const tx = await provider.sendAndConfirm(new anchor.web3.Transaction().add(
      SystemProgram.transfer({ fromPubkey: operator.publicKey, toPubkey: roundPotPDA, lamports: total_pot })
    ));

    // Build canonical payload bytes (we'll mimic the same canonical format as aggregator)
    const payloadBuf = Buffer.alloc(8 + 32 + 8 + 32 + 8 + 8);
    let offset = 0;
    payloadBuf.writeBigUInt64BE(BigInt(round_id), offset); offset += 8;
    Buffer.from(winner.publicKey.toBuffer()).copy(payloadBuf, offset); offset += 32;
    payloadBuf.writeBigUInt64BE(BigInt(total_pot), offset); offset += 8;
    // merkle root = zeros for test
    Buffer.alloc(32).copy(payloadBuf, offset); offset += 32;
    const finalize_ts = Math.floor(Date.now() / 1000);
    payloadBuf.writeBigUInt64BE(BigInt(finalize_ts), offset); offset += 8;
    payloadBuf.writeBigUInt64BE(BigInt(1), offset); offset += 8; // nonce

    // Sign payload with operator keypair
    const operatorSecret = operator.secretKey; // Uint8Array
    const nacl = require('tweetnacl');
    const sig = nacl.sign.detached(payloadBuf, operatorSecret);

    // Call finalize_round; operator is signer and payer for init_if_needed
    await program.rpc.finalizeRound(new anchor.BN(round_id), payloadBuf, [Buffer.from(sig)], {
      accounts: {
        roundState: roundStatePDA,
        roundPot: roundPotPDA,
        operatorConfig: operatorConfigPDA,
        operator: operator.publicKey,
        systemProgram: SystemProgram.programId,
      },
      signers: [operator],
    });

    // Fetch and assert round state
    const roundState = await program.account.roundState.fetch(roundStatePDA);
    assert.ok(roundState.finalized === true);
    assert.ok(roundState.winner.equals(winner.publicKey));
    assert.ok(roundState.totalPotLamports.toNumber() === total_pot);

    // Wait for dispute window to expire (1s + buffer)
    await new Promise(r => setTimeout(r, 1500));

    // Record winner balance and claim payout
    const beforeBal = await provider.connection.getBalance(winner.publicKey);

    await program.rpc.claimPayout({
      accounts: {
        roundState: roundStatePDA,
        roundPot: roundPotPDA,
        winner: winner.publicKey,
        systemProgram: SystemProgram.programId,
      }
    });

    const afterBal = await provider.connection.getBalance(winner.publicKey);
    assert.ok(afterBal - beforeBal >= total_pot);
  }).timeout(20000);
});
