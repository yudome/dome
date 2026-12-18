use std::collections::{HashMap, HashSet};

use redb::{Database, ReadableTable, TableDefinition};

use super::*;

const SNAPSHOT_VERSION: u32 = 2;
const CHUNK: usize = 1024 * 1024;

#[derive(SerializeDerive, Deserialize)]
struct SnapshotMeta {
    version: u32,
    generation: u64,
    dim: usize,
    bit_words: usize,
    next_id: u64,
    ids: Vec<u64>,
    user: Vec<Option<String>>,
    status: Vec<Status>,
    kind: Vec<Kind>,
    importance: Vec<f32>,
    recorded_at: Vec<i64>,
    updated_at: Vec<i64>,
    pinned: Vec<bool>,
    valid_to: Vec<Option<i64>>,
    doc_len: Vec<u32>,
    slot_of: Vec<u32>,
    active_hash: Vec<(u64, u64)>,
    sp_index: Vec<(SpKey, Vec<(u64, String)>)>,
    text_total_len: u64,
    text_docs: u64,
    tombstones: Vec<String>,
}

fn meta_str(db: &Database, key: &str) -> Result<Option<String>> {
    let rtx = db.begin_read()?;
    let meta = rtx.open_table(META)?;
    Ok(meta.get(key)?.map(|g| g.value().to_string()))
}

fn read_generation(db: &Database) -> Result<u64> {
    Ok(meta_str(db, "generation")?
        .and_then(|s| s.parse().ok())
        .unwrap_or(0))
}

fn encode_postings(postings: &HashMap<String, Vec<index::Posting>>) -> Vec<u8> {
    let est: usize = postings
        .values()
        .map(|v| v.len() * 12 + 16)
        .sum::<usize>()
        + 16;
    let mut out = Vec::with_capacity(est);
    out.extend_from_slice(&(postings.len() as u64).to_le_bytes());
    for (tok, list) in postings {
        let tb = tok.as_bytes();
        out.extend_from_slice(&(tb.len() as u32).to_le_bytes());
        out.extend_from_slice(tb);
        out.extend_from_slice(&(list.len() as u32).to_le_bytes());
        for p in list {
            out.extend_from_slice(&p.raw().to_le_bytes());
        }
    }
    out
}

fn take<'a>(bytes: &'a [u8], cur: &mut usize, n: usize) -> Result<&'a [u8]> {
    let end = cur
        .checked_add(n)
        .ok_or_else(|| Error::Codec("snapshot postings overflow".into()))?;
    if end > bytes.len() {
        return Err(Error::Codec("snapshot postings truncated".into()));
    }
    let out = &bytes[*cur..end];
    *cur = end;
    Ok(out)
}

fn read_u32(bytes: &[u8], cur: &mut usize) -> Result<u32> {
    let s = take(bytes, cur, 4)?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_u64(bytes: &[u8], cur: &mut usize) -> Result<u64> {
    let s = take(bytes, cur, 8)?;
    Ok(u64::from_le_bytes([
        s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
    ]))
}

fn decode_postings(bytes: &[u8]) -> Result<HashMap<String, Vec<index::Posting>>> {
    let mut cur = 0usize;
    let count = read_u64(bytes, &mut cur)? as usize;
    let mut map = HashMap::with_capacity(count);
    for _ in 0..count {
        let tlen = read_u32(bytes, &mut cur)? as usize;
        let tb = take(bytes, &mut cur, tlen)?;
        let tok = std::str::from_utf8(tb)
            .map_err(|_| Error::Codec("snapshot token not utf8".into()))?
            .to_string();
        let plen = read_u32(bytes, &mut cur)? as usize;
        let mut list = Vec::with_capacity(plen);
        for _ in 0..plen {
            let raw = read_u64(bytes, &mut cur)?;
            list.push(index::Posting::from_raw(raw));
        }
        map.insert(tok, list);
    }
    if cur != bytes.len() {
        return Err(Error::Codec("snapshot postings trailing bytes".into()));
    }
    Ok(map)
}

fn write_chunks(
    db: &Database,
    def: TableDefinition<u64, &[u8]>,
    bytes: &[u8],
) -> Result<()> {
    let keys: Vec<u64> = {
        let rtx = db.begin_read()?;
        let table = rtx.open_table(def)?;
        let mut keys = Vec::new();
        for item in table.iter()? {
            let (k, _) = item?;
            keys.push(k.value());
        }
        keys
    };
    let mut idx = 0_u64;
    let mut batch = 0_u32;
    let mut wtx = db.begin_write()?;
    for chunk in bytes.chunks(CHUNK) {
        {
            let mut table = wtx.open_table(def)?;
            table.insert(idx, chunk)?;
        }
        idx += 1;
        batch += 1;
        if batch >= 32 {
            wtx.commit()?;
            wtx = db.begin_write()?;
            batch = 0;
        }
    }
    if batch == 0 {
        wtx.abort()?;
        let wtx = db.begin_write()?;
        wtx.commit()?;
    } else {
        wtx.commit()?;
    }
    let stale: Vec<u64> = keys.into_iter().filter(|k| *k >= idx).collect();
    if !stale.is_empty() {
        let wtx = db.begin_write()?;
        {
            let mut table = wtx.open_table(def)?;
            for k in stale {
                let _ = table.remove(k)?;
            }
        }
        wtx.commit()?;
    }
    Ok(())
}

pub(crate) fn save_if_stale(inner: &Inner) -> Result<bool> {
    let Some(db) = inner.db.as_ref() else {
        return Ok(false);
    };
    let generation = read_generation(db)?;
    let gs = generation.to_string();
    if meta_str(db, "snapshot_generation")?.as_deref() == Some(gs.as_str()) {
        return Ok(false);
    }
    let meta = SnapshotMeta {
        version: SNAPSHOT_VERSION,
        generation,
        dim: inner.dim,
        bit_words: inner.bit_words,
        next_id: inner.next_id,
        ids: inner.slots.ids.clone(),
        user: inner.slots.user.clone(),
        status: inner.slots.status.clone(),
        kind: inner.slots.kind.clone(),
        importance: inner.slots.importance.clone(),
        recorded_at: inner.slots.recorded_at.clone(),
        updated_at: inner.slots.updated_at.clone(),
        pinned: inner.slots.pinned.clone(),
        valid_to: inner.slots.valid_to.clone(),
        doc_len: inner.slots.doc_len.clone(),
        slot_of: inner.slot_of.slots.clone(),
        active_hash: inner.active_hash.iter().map(|(k, v)| (*k, *v)).collect(),
        sp_index: inner
            .sp_index
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        text_total_len: inner.text.total_len,
        text_docs: inner.text.docs,
        tombstones: inner.tombstones.iter().cloned().collect(),
    };
    let meta_bytes = encode(&meta)?;
    drop(meta);
    let postings_bytes = encode_postings(&inner.text.postings);
    {
        let wtx = db.begin_write()?;
        {
            let mut table = wtx.open_table(SNAPSHOT)?;
            table.insert("meta", meta_bytes.as_slice())?;
            table.insert("postings", postings_bytes.as_slice())?;
        }
        wtx.commit()?;
    }
    write_chunks(db, SNAPSHOT_VEC, &[])?;
    write_chunks(db, SNAPSHOT_BITS, &[])?;
    {
        let wtx = db.begin_write()?;
        {
            let mut meta_t = wtx.open_table(META)?;
            let gs = generation.to_string();
            meta_t.insert("snapshot_generation", gs.as_str())?;
        }
        wtx.commit()?;
    }
    Ok(true)
}

pub(crate) fn load_snapshot(db: &Database, dim: usize) -> Result<Option<Inner>> {
    let generation = read_generation(db)?;
    let gs = generation.to_string();
    if meta_str(db, "snapshot_generation")?.as_deref() != Some(gs.as_str()) {
        return Ok(None);
    }
    let rtx = db.begin_read()?;
    let meta: SnapshotMeta = {
        let table = rtx.open_table(SNAPSHOT)?;
        let Some(g) = table.get("meta")? else {
            return Ok(None);
        };
        decode(g.value())?
    };
    let bit_words = dim.div_ceil(64);
    if meta.version != SNAPSHOT_VERSION
        || meta.dim != dim
        || meta.bit_words != bit_words
        || meta.generation != generation
    {
        return Ok(None);
    }
    let count = meta.ids.len();
    if meta.status.len() != count
        || meta.user.len() != count
        || meta.kind.len() != count
        || meta.importance.len() != count
        || meta.recorded_at.len() != count
        || meta.updated_at.len() != count
        || meta.pinned.len() != count
        || meta.valid_to.len() != count
        || meta.doc_len.len() != count
    {
        return Ok(None);
    }
    let postings = {
        let table = rtx.open_table(SNAPSHOT)?;
        let Some(g) = table.get("postings")? else {
            return Ok(None);
        };
        decode_postings(g.value())?
    };

    let next_id = meta.next_id;
    let slot_of = SlotMap {
        slots: meta.slot_of,
    };
    let mut vectors = vec![0.0_f32; count.saturating_mul(dim)];
    {
        let table = rtx.open_table(EMBEDDINGS)?;
        let mut seen = 0usize;
        for item in table.iter()? {
            let (k, v) = item?;
            let id = k.value();
            let Some(slot) = slot_of.get(id) else {
                continue;
            };
            if slot >= count {
                return Err(Error::Codec("snapshot slot out of range".into()));
            }
            let raw = v.value();
            if raw.len() != dim * 4 {
                return Err(Error::Codec("embedding dimension mismatch".into()));
            }
            let row = &mut vectors[slot * dim..(slot + 1) * dim];
            bytemuck::cast_slice_mut::<f32, u8>(row).copy_from_slice(raw);
            seen += 1;
        }
        if seen != count {
            return Err(Error::Codec("snapshot embeddings mismatch".into()));
        }
    }
    let mut bits = vec![0_u64; count.saturating_mul(bit_words)];
    for (row_idx, row) in vectors.chunks_exact_mut(dim).enumerate() {
        index::normalize_in_place(row);
        let base = row_idx * bit_words;
        for (i, &v) in row.iter().enumerate() {
            if v > 0.0 {
                bits[base + i / 64] |= 1_u64 << (i % 64);
            }
        }
    }
    let active_hash: HashMap<u64, u64> = meta.active_hash.into_iter().collect();
    let sp_index: HashMap<SpKey, Vec<(u64, String)>> = meta.sp_index.into_iter().collect();
    let tombstones: HashSet<String> = meta.tombstones.into_iter().collect();
    let text = TextIndex {
        postings,
        total_len: meta.text_total_len,
        docs: meta.text_docs,
    };
    let slots = Slots {
        ids: meta.ids,
        user: meta.user,
        status: meta.status,
        kind: meta.kind,
        importance: meta.importance,
        recorded_at: meta.recorded_at,
        updated_at: meta.updated_at,
        pinned: meta.pinned,
        valid_to: meta.valid_to,
        doc_len: meta.doc_len,
        vectors,
        bits,
    };
    Ok(Some(Inner {
        db: None,
        next_id,
        dim,
        bit_words,
        slots,
        text,
        slot_of,
        active_hash,
        sp_index,
        tombstones,
        pending_access: Vec::new(),
        vec_mode: VecMode::for_count(count),
        embedding_model: None,
        learning_paused: false,
        save_snapshot: true,
    }))
}

fn clear_u64_table(
    wtx: &redb::WriteTransaction,
    def: TableDefinition<u64, &[u8]>,
) -> Result<()> {
    let mut table = wtx.open_table(def)?;
    let keys: Vec<u64> = {
        let mut keys = Vec::new();
        for item in table.iter()? {
            let (k, _) = item?;
            keys.push(k.value());
        }
        keys
    };
    for k in keys {
        let _ = table.remove(k)?;
    }
    Ok(())
}

pub(crate) fn clear_in_txn(wtx: &redb::WriteTransaction) -> Result<()> {
    {
        let mut table = wtx.open_table(SNAPSHOT)?;
        let keys: Vec<String> = {
            let mut keys = Vec::new();
            for item in table.iter()? {
                let (k, _) = item?;
                keys.push(k.value().to_string());
            }
            keys
        };
        for k in keys {
            let _ = table.remove(k.as_str())?;
        }
    }
    clear_u64_table(wtx, SNAPSHOT_VEC)?;
    clear_u64_table(wtx, SNAPSHOT_BITS)?;
    {
        let mut meta = wtx.open_table(META)?;
        let _ = meta.remove("snapshot_generation")?;
    }
    Ok(())
}
