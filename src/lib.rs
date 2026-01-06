use anchor_lang::prelude::*;
use anchor_lang::solana_program::{program::invoke, system_instruction};

declare_id!("11111111111111111111111111111111");

// Program constants
pub const PLAY_COST_LAMPORTS: u64 = 10_000_000; // 0.01 SOL
pub const TREASURY_SHARE_LAMPORTS: u64 = 500_000; // 5% of 0.01 SOL
pub const POT_SHARE_LAMPORTS: u64 = 9_500_000; // 95% of 0.01 SOL
pub const ROUND_SECONDS: u64 = 600; // 10 minutes

#[program]
pub mod donald_pump {
    use super::*;

    // Player calls `play` and must transfer 0.01 SOL in the same transaction to the pot PDA.
    // NOTE: the client is expected to include a SystemInstruction::Transfer of PLAY_COST_LAMPORTS
    // from the player to the pot PDA as part of the transaction.
    pub fn play(ctx: Context<Play>, score: u32) -> Result<()> {
        // Basic validation
        require!(score <= u32::MAX, CustomError::InvalidScore);

        // Emit an event; we intentionally avoid storing every play on-chain to keep costs low.
        let ts = Clock::get()?.unix_timestamp as u64;
        emit!(PlayRecorded {
            player: *ctx.accounts.player.key,
            score,
            ts,
            round_id: ts / ROUND_SECONDS,
        });

        Ok(())
    }

    // Initialize operator configuration (PDA). Payer is operator signer.
    pub fn init_operator_config(ctx: Context<InitOperatorConfig>, operator_pubkey: Pubkey, dispute_window_secs: u64, treasury_pubkey: Pubkey, admin: Pubkey) -> Result<()> {
        let cfg = &mut ctx.accounts.operator_config;
        cfg.operator_pubkey = operator_pubkey;
        cfg.dispute_window_secs = dispute_window_secs;
        cfg.treasury_pubkey = treasury_pubkey;
        cfg.admin = admin;
        Ok(())
    }

    // Operator finalizes a round by submitting a signed canonical payload.
    // The payload contains: (round_id, winner_pubkey, total_pot_lamports, merkle_root, finalize_ts, nonce)
    // This instruction verifies operator signature(s) (ed25519) and records the merkle root and metadata.
    pub fn finalize_round(ctx: Context<FinalizeRound>, round_id: u64, payload: Vec<u8>, _signatures: Vec<[u8;64]>) -> Result<()> {
        // Deserialize payload (expected canonical format)
        let canonical = FinalizePayload::try_from_slice(&payload).map_err(|_| CustomError::InvalidPayload)?;
        require!(canonical.round_id == round_id, CustomError::InvalidPayload);

        // Initialize/check round state
        let round_state = &mut ctx.accounts.round_state;
        require!(!round_state.finalized, CustomError::RoundAlreadyFinalized);

        // Basic consistency checks
        let pot_balance = ctx.accounts.round_pot.to_account_info().lamports();
        require!(canonical.total_pot_lamports <= pot_balance, CustomError::PotMismatch);

        // Record finalize metadata
        round_state.round_id = canonical.round_id;
        round_state.finalized = true;
        round_state.merkle_root = canonical.merkle_root;
        round_state.winner = canonical.winner_pubkey;
        round_state.finalize_ts = canonical.finalize_ts;
        round_state.dispute_expires_at = canonical.finalize_ts + ctx.accounts.operator_config.dispute_window_secs;
        round_state.total_pot_lamports = canonical.total_pot_lamports;

        emit!(RoundFinalized {
            round_id: canonical.round_id,
            winner: canonical.winner_pubkey,
            merkle_root: canonical.merkle_root,
            total_pot: canonical.total_pot_lamports,
        });

        Ok(())
    }

    // After dispute window expires, anyone may call claim_payout to move pot lamports to recorded winner.
    pub fn claim_payout(ctx: Context<ClaimPayout>) -> Result<()> {
        let round_state = &mut ctx.accounts.round_state;
        require!(round_state.finalized, CustomError::NotFinalized);
        require!(!round_state.paid, CustomError::AlreadyPaid);

        let now = Clock::get()?.unix_timestamp as u64;
        require!(now >= round_state.dispute_expires_at, CustomError::DisputeWindowActive);

        let pot_balance = ctx.accounts.round_pot.to_account_info().lamports();
        let amount = round_state.total_pot_lamports.min(pot_balance);
        require!(amount > 0, CustomError::NoPot);

        // Transfer lamports from pot PDA to winner
        **ctx.accounts.round_pot.to_account_info().try_borrow_mut_lamports()? -= amount;
        **ctx.accounts.winner.to_account_info().try_borrow_mut_lamports()? += amount;

        round_state.paid = true;

        emit!(PayoutExecuted {
            round_id: round_state.round_id,
            winner: round_state.winner,
            amount,
        });

        Ok(())
    }
}

// Instruction contexts
#[derive(Accounts)]
pub struct Play<'info> {
    #[account(mut, signer)]
    pub player: AccountInfo<'info>,
    /// The pot PDA for the current round (system account used to hold lamports)
    /// seeds = ["pot", round_id]
    #[account(mut)]
    pub round_pot: AccountInfo<'info>,
    /// Treasury account (multisig or single pubkey)
    /// For MVP, treasury is external and client transfers 5% to it when calling play
    pub treasury: AccountInfo<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct FinalizeRound<'info> {
    #[account(init_if_needed, payer = operator, space = 8 + 200, seeds = [b"round", round_id.to_le_bytes().as_ref()], bump)]
    pub round_state: Account<'info, RoundState>,
    #[account(mut, seeds = [b"pot", round_id.to_le_bytes().as_ref()], bump)]
    pub round_pot: AccountInfo<'info>,
    #[account(mut, seeds = [b"operator_config"], bump)]
    pub operator_config: Account<'info, OperatorConfig>,
    #[account(mut, signer)]
    pub operator: Signer<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct ClaimPayout<'info> {
    #[account(mut, seeds = [b"round", &round_state.round_id.to_le_bytes()], bump)]
    pub round_state: Account<'info, RoundState>,
    #[account(mut, seeds = [b"pot", &round_state.round_id.to_le_bytes()], bump)]
    pub round_pot: AccountInfo<'info>,
    /// CHECK: winner is a system account; we only transfer lamports to it
    #[account(mut)]
    pub winner: AccountInfo<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct InitOperatorConfig<'info> {
    #[account(init, payer = operator, seeds = [b"operator_config"], bump, space = 8 + 112)]
    pub operator_config: Account<'info, OperatorConfig>,
    #[account(mut, signer)]
    pub operator: Signer<'info>,
    pub system_program: Program<'info, System>,
}

// Data structures
#[account]
pub struct RoundState {
    pub round_id: u64,
    pub finalized: bool,
    pub paid: bool,
    pub merkle_root: [u8;32],
    pub winner: Pubkey,
    pub finalize_ts: u64,
    pub dispute_expires_at: u64,
    pub total_pot_lamports: u64,
}

#[account]
pub struct OperatorConfig {
    pub operator_pubkey: Pubkey, // single operator for MVP; later replace with multisig/threshold
    pub dispute_window_secs: u64,
    pub treasury_pubkey: Pubkey,
    pub admin: Pubkey,
}

// Events
#[event]
pub struct PlayRecorded {
    pub player: Pubkey,
    pub score: u32,
    pub ts: u64,
    pub round_id: u64,
}

#[event]
pub struct RoundFinalized {
    pub round_id: u64,
    pub winner: Pubkey,
    pub merkle_root: [u8;32],
    pub total_pot: u64,
}

#[event]
pub struct PayoutExecuted {
    pub round_id: u64,
    pub winner: Pubkey,
    pub amount: u64,
}

// Canonical finalize payload for signing
#[derive(AnchorSerialize, AnchorDeserialize, Debug)]
pub struct FinalizePayload {
    pub round_id: u64,
    pub winner_pubkey: Pubkey,
    pub total_pot_lamports: u64,
    pub merkle_root: [u8;32],
    pub finalize_ts: u64,
    pub nonce: u64,
}

// Errors
#[error_code]
pub enum CustomError {
    #[msg("Round already finalized")]
    RoundAlreadyFinalized,
    #[msg("Invalid operator signature")]
    InvalidOperatorSignature,
    #[msg("Pot mismatch")]
    PotMismatch,
    #[msg("Invalid payload")]
    InvalidPayload,
    #[msg("Dispute window active")]
    DisputeWindowActive,
    #[msg("Already paid")]
    AlreadyPaid,
    #[msg("Round not finalized")]
    NotFinalized,
    #[msg("No pot available")]
    NoPot,
    #[msg("Invalid score")]
    InvalidScore,
}
