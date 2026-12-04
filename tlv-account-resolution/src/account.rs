//! Struct for managing extra required account configurations
//!
//! For example, defining accounts required for your interface program, which
//! can be `AccountMeta`s - which have fixed addresses - or PDAs - which have
//! addresses derived from a collection of seeds

use {
    crate::{error::AccountResolutionError, pubkey_data::PubkeyData, seeds::Seed},
    bytemuck::{Pod, Zeroable},
    solana_account_info::AccountInfo,
    solana_address::{Address, MAX_SEEDS, MAX_SEED_LEN},
    solana_instruction::AccountMeta,
    solana_program_error::ProgramError,
    solana_pubkey::{Pubkey, PUBKEY_BYTES},
    solana_zero_copy::unaligned::Bool,
};

/// Resolve a program-derived address (PDA) from the instruction data
/// and the accounts that have already been resolved
fn resolve_pda<'a, F>(
    seeds: &[Seed],
    instruction_data: &[u8],
    program_id: &Pubkey,
    get_account_key_data_fn: F,
) -> Result<Pubkey, ProgramError>
where
    F: Fn(usize) -> Option<(&'a Pubkey, Option<&'a [u8]>)>,
{
    // Empty seeds add no bytes to the hash input. Leave one slot for the bump.
    let mut padded: [&[u8]; MAX_SEEDS - 1] = [&[]; MAX_SEEDS - 1];
    let mut slots = padded.iter_mut();
    for config in seeds {
        let seed: &[u8] = match config {
            Seed::Uninitialized => continue,
            Seed::Literal { bytes } => bytes,
            Seed::InstructionData { index, length } => {
                let arg_start = *index as usize;
                let arg_end = arg_start + *length as usize;
                if arg_end > instruction_data.len() {
                    return Err(AccountResolutionError::InstructionDataTooSmall.into());
                }
                &instruction_data[arg_start..arg_end]
            }
            Seed::AccountKey { index } => {
                let account_index = *index as usize;
                let address = get_account_key_data_fn(account_index)
                    .ok_or::<ProgramError>(AccountResolutionError::AccountNotFound.into())?
                    .0;
                address.as_ref()
            }
            Seed::AccountData {
                account_index,
                data_index,
                length,
            } => {
                let account_index = *account_index as usize;
                let account_data = get_account_key_data_fn(account_index)
                    .ok_or::<ProgramError>(AccountResolutionError::AccountNotFound.into())?
                    .1
                    .ok_or::<ProgramError>(AccountResolutionError::AccountDataNotFound.into())?;
                let arg_start = *data_index as usize;
                let arg_end = arg_start + *length as usize;
                if account_data.len() < arg_end {
                    return Err(AccountResolutionError::AccountDataTooSmall.into());
                }
                &account_data[arg_start..arg_end]
            }
        };
        if seed.len() > MAX_SEED_LEN {
            return Err(ProgramError::MaxSeedLengthExceeded);
        }
        *slots.next().ok_or(ProgramError::MaxSeedLengthExceeded)? = seed;
    }
    Address::derive_program_address(&padded, program_id)
        .map(|(address, _)| address)
        .ok_or(ProgramError::InvalidSeeds)
}

/// Resolve a pubkey from a pubkey data configuration.
fn resolve_key_data<'a, F>(
    key_data: &PubkeyData,
    instruction_data: &[u8],
    get_account_key_data_fn: F,
) -> Result<Pubkey, ProgramError>
where
    F: Fn(usize) -> Option<(&'a Pubkey, Option<&'a [u8]>)>,
{
    match key_data {
        PubkeyData::Uninitialized => Err(ProgramError::InvalidAccountData),
        PubkeyData::InstructionData { index } => {
            let key_start = *index as usize;
            let key_end = key_start + PUBKEY_BYTES;
            if key_end > instruction_data.len() {
                return Err(AccountResolutionError::InstructionDataTooSmall.into());
            }
            Ok(Pubkey::new_from_array(
                instruction_data[key_start..key_end].try_into().unwrap(),
            ))
        }
        PubkeyData::AccountData {
            account_index,
            data_index,
        } => {
            let account_index = *account_index as usize;
            let account_data = get_account_key_data_fn(account_index)
                .ok_or::<ProgramError>(AccountResolutionError::AccountNotFound.into())?
                .1
                .ok_or::<ProgramError>(AccountResolutionError::AccountDataNotFound.into())?;
            let arg_start = *data_index as usize;
            let arg_end = arg_start + PUBKEY_BYTES;
            if account_data.len() < arg_end {
                return Err(AccountResolutionError::AccountDataTooSmall.into());
            }
            Ok(Pubkey::new_from_array(
                account_data[arg_start..arg_end].try_into().unwrap(),
            ))
        }
    }
}

/// `Pod` type for defining a required account in a validation account.
///
/// This can be any of the following:
///
/// * A standard `AccountMeta`
/// * A PDA (with seed configurations)
/// * A pubkey stored in some data (account or instruction data)
///
/// Can be used in TLV-encoded data.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct ExtraAccountMeta {
    /// Discriminator to tell whether this represents a standard
    /// `AccountMeta`, PDA, or pubkey data.
    pub discriminator: u8,
    /// This `address_config` field can either be the pubkey of the account,
    /// the seeds used to derive the pubkey from provided inputs (PDA), or the
    /// data used to derive the pubkey (account or instruction data).
    pub address_config: [u8; 32],
    /// Whether the account should sign
    pub is_signer: Bool,
    /// Whether the account should be writable
    pub is_writable: Bool,
}
/// Helper used to know when the top bit is set, to interpret the
/// discriminator as an index rather than as a type
const U8_TOP_BIT: u8 = 1 << 7;
impl ExtraAccountMeta {
    /// Create a `ExtraAccountMeta` from a public key,
    /// thus representing a standard `AccountMeta`
    pub fn new_with_pubkey(
        pubkey: &Pubkey,
        is_signer: bool,
        is_writable: bool,
    ) -> Result<Self, ProgramError> {
        Ok(Self {
            discriminator: 0,
            address_config: pubkey.to_bytes(),
            is_signer: is_signer.into(),
            is_writable: is_writable.into(),
        })
    }

    /// Create a `ExtraAccountMeta` from a list of seed configurations,
    /// thus representing a PDA
    pub fn new_with_seeds(
        seeds: &[Seed],
        is_signer: bool,
        is_writable: bool,
    ) -> Result<Self, ProgramError> {
        Ok(Self {
            discriminator: 1,
            address_config: Seed::pack_into_address_config(seeds)?,
            is_signer: is_signer.into(),
            is_writable: is_writable.into(),
        })
    }

    /// Create a `ExtraAccountMeta` from a pubkey data configuration.
    pub fn new_with_pubkey_data(
        key_data: &PubkeyData,
        is_signer: bool,
        is_writable: bool,
    ) -> Result<Self, ProgramError> {
        Ok(Self {
            discriminator: 2,
            address_config: PubkeyData::pack_into_address_config(key_data)?,
            is_signer: is_signer.into(),
            is_writable: is_writable.into(),
        })
    }

    /// Create a `ExtraAccountMeta` from a list of seed configurations,
    /// representing a PDA for an external program
    ///
    /// This PDA belongs to a program elsewhere in the account list, rather
    /// than the executing program. For a PDA on the executing program, use
    /// `ExtraAccountMeta::new_with_seeds`.
    pub fn new_external_pda_with_seeds(
        program_index: u8,
        seeds: &[Seed],
        is_signer: bool,
        is_writable: bool,
    ) -> Result<Self, ProgramError> {
        Ok(Self {
            discriminator: program_index
                .checked_add(U8_TOP_BIT)
                .ok_or(AccountResolutionError::InvalidSeedConfig)?,
            address_config: Seed::pack_into_address_config(seeds)?,
            is_signer: is_signer.into(),
            is_writable: is_writable.into(),
        })
    }

    /// Resolve an `ExtraAccountMeta` into an `AccountMeta`, potentially
    /// resolving a program-derived address (PDA) if necessary
    pub fn resolve<'a, F>(
        &self,
        instruction_data: &[u8],
        program_id: &Pubkey,
        get_account_key_data_fn: F,
    ) -> Result<AccountMeta, ProgramError>
    where
        F: Fn(usize) -> Option<(&'a Pubkey, Option<&'a [u8]>)>,
    {
        match self.discriminator {
            0 => AccountMeta::try_from(self),
            x if x == 1 || x >= U8_TOP_BIT => {
                let program_id = if x == 1 {
                    program_id
                } else {
                    get_account_key_data_fn(x.saturating_sub(U8_TOP_BIT) as usize)
                        .ok_or::<ProgramError>(AccountResolutionError::AccountNotFound.into())?
                        .0
                };
                let seeds = Seed::unpack_address_config(&self.address_config)?;
                Ok(AccountMeta {
                    pubkey: resolve_pda(
                        &seeds,
                        instruction_data,
                        program_id,
                        get_account_key_data_fn,
                    )?,
                    is_signer: self.is_signer.into(),
                    is_writable: self.is_writable.into(),
                })
            }
            2 => {
                let key_data = PubkeyData::unpack(&self.address_config)?;
                Ok(AccountMeta {
                    pubkey: resolve_key_data(&key_data, instruction_data, get_account_key_data_fn)?,
                    is_signer: self.is_signer.into(),
                    is_writable: self.is_writable.into(),
                })
            }
            _ => Err(ProgramError::InvalidAccountData),
        }
    }
}

impl From<&AccountMeta> for ExtraAccountMeta {
    fn from(meta: &AccountMeta) -> Self {
        Self {
            discriminator: 0,
            address_config: meta.pubkey.to_bytes(),
            is_signer: meta.is_signer.into(),
            is_writable: meta.is_writable.into(),
        }
    }
}
impl From<AccountMeta> for ExtraAccountMeta {
    fn from(meta: AccountMeta) -> Self {
        ExtraAccountMeta::from(&meta)
    }
}
impl From<&AccountInfo<'_>> for ExtraAccountMeta {
    fn from(account_info: &AccountInfo) -> Self {
        Self {
            discriminator: 0,
            address_config: account_info.key.to_bytes(),
            is_signer: account_info.is_signer.into(),
            is_writable: account_info.is_writable.into(),
        }
    }
}
impl From<AccountInfo<'_>> for ExtraAccountMeta {
    fn from(account_info: AccountInfo) -> Self {
        ExtraAccountMeta::from(&account_info)
    }
}

impl TryFrom<&ExtraAccountMeta> for AccountMeta {
    type Error = ProgramError;

    fn try_from(pod: &ExtraAccountMeta) -> Result<Self, Self::Error> {
        if pod.discriminator == 0 {
            Ok(AccountMeta {
                pubkey: Pubkey::from(pod.address_config),
                is_signer: pod.is_signer.into(),
                is_writable: pod.is_writable.into(),
            })
        } else {
            Err(AccountResolutionError::AccountTypeNotAccountMeta.into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_pda_matches_sdk() {
        let program_id = Pubkey::new_unique();
        let bytes = [42; MAX_SEED_LEN];
        let lengths = [0, MAX_SEED_LEN, 1, MAX_SEED_LEN / 2];
        for offset in 0..lengths.len() {
            let raw_seeds: Vec<&[u8]> = lengths
                .iter()
                .cycle()
                .skip(offset)
                .take(MAX_SEEDS - 1)
                .map(|&len| &bytes[..len])
                .collect();
            let seeds: Vec<Seed> = raw_seeds
                .iter()
                .map(|seed| Seed::Literal {
                    bytes: seed.to_vec(),
                })
                .collect();
            for count in 0..MAX_SEEDS {
                assert_eq!(
                    resolve_pda(&seeds[..count], &[], &program_id, |_| None).unwrap(),
                    Pubkey::find_program_address(&raw_seeds[..count], &program_id).0,
                    "seed count {count}, length offset {offset}",
                );
            }
        }
    }

    #[test]
    fn mixed_pda_seeds_match_sdk() {
        let program_id = Pubkey::new_from_array([1; 32]);
        let account_key = Pubkey::new_from_array([2; 32]);
        let instruction_data = [10, 11, 12, 13];
        let account_data = [20, 21, 22, 23];
        let seeds = [
            Seed::Literal { bytes: vec![9] },
            Seed::Uninitialized,
            Seed::InstructionData {
                index: 1,
                length: 2,
            },
            Seed::AccountKey { index: 0 },
            Seed::AccountData {
                account_index: 0,
                data_index: 2,
                length: 1,
            },
        ];
        let raw_seeds: [&[u8]; 4] = [
            &[9],
            &instruction_data[1..3],
            account_key.as_ref(),
            &account_data[2..3],
        ];
        let expected = Pubkey::find_program_address(&raw_seeds, &program_id).0;
        let actual = resolve_pda(&seeds, &instruction_data, &program_id, |index| {
            assert_eq!(index, 0);
            Some((&account_key, Some(&account_data)))
        });
        assert_eq!(actual, Ok(expected));
    }

    #[test]
    fn out_of_range_seeds_return_an_error() {
        let program_id = Pubkey::new_unique();
        let key = Pubkey::new_unique();
        let data = [0; MAX_SEED_LEN + 1];
        let oversized: &[&[Seed]] = &[
            &[const { Seed::AccountKey { index: 0 } }; MAX_SEEDS],
            &[Seed::InstructionData {
                index: 0,
                length: data.len() as u8,
            }],
            &[Seed::AccountData {
                account_index: 0,
                data_index: 0,
                length: data.len() as u8,
            }],
        ];
        for seeds in oversized {
            let meta = ExtraAccountMeta::new_with_seeds(seeds, false, false).unwrap();
            assert_eq!(
                meta.resolve(&data, &program_id, |_| Some((&key, Some(&data)))),
                Err(ProgramError::MaxSeedLengthExceeded),
                "seeds: {seeds:?}",
            );
        }
    }

    #[test]
    fn pda_seed_errors_are_preserved() {
        let program_id = Pubkey::new_unique();
        let key = Pubkey::new_unique();
        let data = [42];
        let resolve = |index| match index {
            0 => Some((&key, Some(data.as_slice()))),
            1 => Some((&key, None)),
            _ => None,
        };
        let cases = [
            (
                Seed::InstructionData {
                    index: 1,
                    length: 1,
                },
                AccountResolutionError::InstructionDataTooSmall,
            ),
            (
                Seed::AccountKey { index: 2 },
                AccountResolutionError::AccountNotFound,
            ),
            (
                Seed::AccountData {
                    account_index: 2,
                    data_index: 0,
                    length: 1,
                },
                AccountResolutionError::AccountNotFound,
            ),
            (
                Seed::AccountData {
                    account_index: 1,
                    data_index: 0,
                    length: 1,
                },
                AccountResolutionError::AccountDataNotFound,
            ),
            (
                Seed::AccountData {
                    account_index: 0,
                    data_index: 1,
                    length: 1,
                },
                AccountResolutionError::AccountDataTooSmall,
            ),
        ];
        for (seed, error) in cases {
            let meta = ExtraAccountMeta::new_with_seeds(&[seed], false, false).unwrap();
            assert_eq!(meta.resolve(&data, &program_id, resolve), Err(error.into()));
        }

        let mut meta = ExtraAccountMeta::new_external_pda_with_seeds(2, &[], false, false).unwrap();
        assert_eq!(
            meta.resolve(&data, &program_id, resolve),
            Err(AccountResolutionError::AccountNotFound.into())
        );
        meta.discriminator = 1;
        meta.address_config[0] = u8::MAX;
        assert_eq!(
            meta.resolve(&data, &program_id, resolve),
            Err(ProgramError::InvalidAccountData)
        );
        meta.address_config = [1; 32];
        assert_eq!(
            meta.resolve(&data, &program_id, resolve),
            Err(AccountResolutionError::InvalidBytesForSeed.into())
        );
    }
}
