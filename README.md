donald_pump Anchor program skeleton

This directory contains a minimal Anchor program skeleton implementing the core instructions and data structures for the Donald Pump MVP:

- `play` — client pays 0.01 SOL (transfer must be included in the tx) and emits a PlayRecorded event
- `finalize_round` — operator-signed payload is validated (skeleton) and merkle_root + metadata recorded
- `claim_payout` — after dispute window expires, transfer pot lamports to winner

Notes & next steps:
- Implement and verify ed25519 signature verification using the Solana ed25519 program (client should include verify instruction)
- Add off-chain aggregator sample (merkle generation, signing, IPFS upload)
- Add integration tests via Anchor's localnet
