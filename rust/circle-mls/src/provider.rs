//! Per-Circle OpenMLS provider whose whole storage is one deterministic
//! snapshot. The snapshot is written in the same SQLite transaction as the
//! cursor, outbox and app-visible events, which gives the atomic transition
//! CDA-MLS-001 §5/§6 requires without a second store.

use std::collections::HashMap;
use std::sync::RwLock;

use openmls_memory_storage::MemoryStorage;
use openmls_rust_crypto::RustCrypto;
use openmls_traits::OpenMlsProvider;

use crate::error::{CircleMlsError, Result};

const SNAPSHOT_VERSION: u8 = 1;

pub(crate) struct CircleProvider {
    crypto: RustCrypto,
    storage: MemoryStorage,
}

impl OpenMlsProvider for CircleProvider {
    type CryptoProvider = RustCrypto;
    type RandProvider = RustCrypto;
    type StorageProvider = MemoryStorage;

    fn storage(&self) -> &Self::StorageProvider {
        &self.storage
    }
    fn crypto(&self) -> &Self::CryptoProvider {
        &self.crypto
    }
    fn rand(&self) -> &Self::RandProvider {
        &self.crypto
    }
}

impl CircleProvider {
    pub(crate) fn new() -> Self {
        CircleProvider { crypto: RustCrypto::default(), storage: MemoryStorage::default() }
    }

    /// Restores engine state. An empty snapshot is refused: erased state is
    /// never silently recreated.
    pub(crate) fn from_snapshot(bytes: &[u8]) -> Result<Self> {
        let corrupt = || CircleMlsError::Storage("corrupt engine snapshot".into());
        if bytes.first() != Some(&SNAPSHOT_VERSION) {
            return Err(corrupt());
        }
        let mut pos = 1usize;
        let mut take = |n: usize| -> Result<&[u8]> {
            let end = pos.checked_add(n).filter(|&e| e <= bytes.len()).ok_or_else(corrupt)?;
            let s = &bytes[pos..end];
            pos = end;
            Ok(s)
        };
        let count = u32::from_be_bytes(take(4)?.try_into().unwrap()) as usize;
        let mut values = HashMap::with_capacity(count);
        for _ in 0..count {
            let kl = u32::from_be_bytes(take(4)?.try_into().unwrap()) as usize;
            let key = take(kl)?.to_vec();
            let vl = u32::from_be_bytes(take(4)?.try_into().unwrap()) as usize;
            let value = take(vl)?.to_vec();
            if values.insert(key, value).is_some() {
                return Err(corrupt());
            }
        }
        if pos != bytes.len() {
            return Err(corrupt());
        }
        let storage = MemoryStorage { values: RwLock::new(values) };
        Ok(CircleProvider { crypto: RustCrypto::default(), storage })
    }

    /// Deterministic snapshot: entries sorted by key.
    pub(crate) fn snapshot(&self) -> Vec<u8> {
        let values = self.storage.values.read().expect("storage lock");
        let mut entries: Vec<(&Vec<u8>, &Vec<u8>)> = values.iter().collect();
        entries.sort();
        let mut out = vec![SNAPSHOT_VERSION];
        out.extend_from_slice(&(entries.len() as u32).to_be_bytes());
        for (k, v) in entries {
            out.extend_from_slice(&(k.len() as u32).to_be_bytes());
            out.extend_from_slice(k);
            out.extend_from_slice(&(v.len() as u32).to_be_bytes());
            out.extend_from_slice(v);
        }
        out
    }
}
