use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GGUFMeta {
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub architecture: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub file_type_kind: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub model_name: String,
    #[serde(skip_serializing_if = "is_zero_u64", default)]
    pub tensor_count: u64,
    #[serde(skip_serializing_if = "is_zero_u64", default)]
    pub embedding_length: u64,
    #[serde(skip_serializing_if = "is_zero_u32", default)]
    pub max_context: u32,
    #[serde(skip_serializing_if = "is_zero_u32", default)]
    pub block_count: u32,
    #[serde(skip_serializing_if = "is_zero_u32", default)]
    pub expert_count: u32,
    #[serde(skip_serializing_if = "is_zero_u32", default)]
    pub expert_used_count: u32,
    #[serde(rename = "kvBytesPerTokenF16", skip_serializing_if = "is_zero_u64", default)]
    pub kv_bytes_per_token_f16: u64,
    #[serde(skip_serializing_if = "std::ops::Not::not", default)]
    pub is_clip: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not", default)]
    pub is_draft: bool,
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}
fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

#[derive(Clone)]
struct GgufCacheEntry {
    mod_nanos: i128,
    size: u64,
    meta: GGUFMeta,
}

fn gguf_cache() -> &'static Mutex<HashMap<String, GgufCacheEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<String, GgufCacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub const GGUF_TYPE_UINT8: u32 = 0;
pub const GGUF_TYPE_INT8: u32 = 1;
pub const GGUF_TYPE_UINT16: u32 = 2;
pub const GGUF_TYPE_INT16: u32 = 3;
pub const GGUF_TYPE_UINT32: u32 = 4;
pub const GGUF_TYPE_INT32: u32 = 5;
pub const GGUF_TYPE_FLOAT32: u32 = 6;
pub const GGUF_TYPE_BOOL: u32 = 7;
pub const GGUF_TYPE_STRING: u32 = 8;
pub const GGUF_TYPE_ARRAY: u32 = 9;
pub const GGUF_TYPE_UINT64: u32 = 10;
pub const GGUF_TYPE_INT64: u32 = 11;
pub const GGUF_TYPE_FLOAT64: u32 = 12;

fn gguf_scalar_size(vt: u32) -> Option<i64> {
    match vt {
        GGUF_TYPE_UINT8 | GGUF_TYPE_INT8 | GGUF_TYPE_BOOL => Some(1),
        GGUF_TYPE_UINT16 | GGUF_TYPE_INT16 => Some(2),
        GGUF_TYPE_UINT32 | GGUF_TYPE_INT32 | GGUF_TYPE_FLOAT32 => Some(4),
        GGUF_TYPE_UINT64 | GGUF_TYPE_INT64 | GGUF_TYPE_FLOAT64 => Some(8),
        _ => None,
    }
}

struct GgufReader {
    r: BufReader<File>,
}

impl GgufReader {
    fn new(f: File) -> Self {
        Self {
            r: BufReader::with_capacity(16384, f),
        }
    }

    fn read_full(&mut self, buf: &mut [u8]) -> io::Result<()> {
        self.r.read_exact(buf)
    }

    fn skip(&mut self, mut n: i64) -> io::Result<()> {
        if n <= 0 {
            return Ok(());
        }
        let buf_len = self.r.buffer().len() as i64;
        if buf_len >= n {
            self.r.consume(n as usize);
            return Ok(());
        }
        n -= buf_len;
        self.r.consume(buf_len as usize);
        self.r.seek_relative(n)
    }

    fn read_u32(&mut self) -> io::Result<u32> {
        let mut b = [0u8; 4];
        self.read_full(&mut b)?;
        Ok(u32::from_le_bytes(b))
    }

    fn read_u64(&mut self) -> io::Result<u64> {
        let mut b = [0u8; 8];
        self.read_full(&mut b)?;
        Ok(u64::from_le_bytes(b))
    }

    fn read_string(&mut self, max_len: u64) -> io::Result<String> {
        let ln = self.read_u64()?;
        if ln > max_len {
            self.skip(ln as i64)?;
            return Ok(String::new());
        }
        let mut buf = vec![0u8; ln as usize];
        self.read_full(&mut buf)?;
        Ok(String::from_utf8_lossy(&buf).into_owned())
    }

    fn read_int_value(&mut self, vt: u32) -> io::Result<Option<i64>> {
        match vt {
            GGUF_TYPE_UINT8 => {
                let mut b = [0u8; 1];
                self.read_full(&mut b)?;
                Ok(Some(b[0] as i64))
            }
            GGUF_TYPE_INT8 => {
                let mut b = [0u8; 1];
                self.read_full(&mut b)?;
                Ok(Some((b[0] as i8) as i64))
            }
            GGUF_TYPE_UINT16 => {
                let mut b = [0u8; 2];
                self.read_full(&mut b)?;
                Ok(Some(u16::from_le_bytes(b) as i64))
            }
            GGUF_TYPE_INT16 => {
                let mut b = [0u8; 2];
                self.read_full(&mut b)?;
                Ok(Some(i16::from_le_bytes(b) as i64))
            }
            GGUF_TYPE_UINT32 => Ok(Some(self.read_u32()? as i64)),
            GGUF_TYPE_INT32 => Ok(Some((self.read_u32()? as i32) as i64)),
            GGUF_TYPE_UINT64 => Ok(Some(self.read_u64()? as i64)),
            GGUF_TYPE_INT64 => Ok(Some(self.read_u64()? as i64)),
            _ => {
                self.skip_value(vt, 0)?;
                Ok(None)
            }
        }
    }

    fn read_int_or_array_sum(&mut self, vt: u32) -> io::Result<(Option<i64>, i64, usize, bool)> {
        if vt != GGUF_TYPE_ARRAY {
            let v = self.read_int_value(vt)?;
            return Ok((v, 0, 0, false));
        }
        let elem_type = self.read_u32()?;
        let elem_count = self.read_u64()?;
        if elem_count > 2_000_000 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "array too large"));
        }
        let is_int = matches!(
            elem_type,
            GGUF_TYPE_UINT8
                | GGUF_TYPE_INT8
                | GGUF_TYPE_UINT16
                | GGUF_TYPE_INT16
                | GGUF_TYPE_UINT32
                | GGUF_TYPE_INT32
                | GGUF_TYPE_UINT64
                | GGUF_TYPE_INT64
        );
        if !is_int || elem_count > 2048 {
            if let Some(sz) = gguf_scalar_size(elem_type) {
                self.skip((elem_count as i64) * sz)?;
            } else {
                for _ in 0..elem_count {
                    self.skip_value(elem_type, 1)?;
                }
            }
            return Ok((None, 0, 0, true));
        }
        let mut sum: i64 = 0;
        for _ in 0..elem_count {
            if let Some(v) = self.read_int_value(elem_type)? {
                if v > 0 {
                    sum += v;
                }
            }
        }
        Ok((None, sum, elem_count as usize, true))
    }

    fn skip_value(&mut self, vt: u32, depth: usize) -> io::Result<()> {
        if depth > 4 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "max depth"));
        }
        if let Some(sz) = gguf_scalar_size(vt) {
            return self.skip(sz);
        }
        match vt {
            GGUF_TYPE_STRING => {
                let ln = self.read_u64()?;
                self.skip(ln as i64)
            }
            GGUF_TYPE_ARRAY => {
                let elem_type = self.read_u32()?;
                let elem_count = self.read_u64()?;
                if elem_count > 2_000_000 {
                    return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "array too large"));
                }
                if let Some(sz) = gguf_scalar_size(elem_type) {
                    return self.skip((elem_count as i64) * sz);
                }
                for _ in 0..elem_count {
                    self.skip_value(elem_type, depth + 1)?;
                }
                Ok(())
            }
            _ => Err(io::Error::new(io::ErrorKind::InvalidData, "unknown gguf type")),
        }
    }
}

pub fn inspect_gguf_header(path: &str) -> GGUFMeta {
    if path.trim().is_empty() {
        return GGUFMeta::default();
    }
    let Ok(meta_fs) = fs::metadata(path) else {
        return GGUFMeta::default();
    };
    if meta_fs.is_dir() || meta_fs.len() < 24 {
        return GGUFMeta::default();
    }
    let mod_nanos = meta_fs
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i128)
        .unwrap_or(0);
    let size = meta_fs.len();

    {
        let cache = gguf_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ent) = cache.get(path) {
            if ent.mod_nanos == mod_nanos && ent.size == size {
                return ent.meta.clone();
            }
        }
    }

    let parsed = parse_gguf_file(path);
    {
        let mut cache = gguf_cache().lock().unwrap_or_else(|e| e.into_inner());
        cache.insert(
            path.to_string(),
            GgufCacheEntry {
                mod_nanos,
                size,
                meta: parsed.clone(),
            },
        );
    }
    parsed
}

fn parse_gguf_file(path: &str) -> GGUFMeta {
    let Ok(f) = File::open(path) else {
        return GGUFMeta::default();
    };
    let mut r = GgufReader::new(f);
    let mut magic = [0u8; 4];
    if r.read_full(&mut magic).is_err() || &magic != b"GGUF" {
        return GGUFMeta::default();
    }
    let Ok(ver) = r.read_u32() else {
        return GGUFMeta::default();
    };
    if ver != 2 && ver != 3 {
        return GGUFMeta::default();
    }
    let Ok(tensor_count) = r.read_u64() else {
        return GGUFMeta::default();
    };
    let Ok(mut kv_count) = r.read_u64() else {
        return GGUFMeta::default();
    };
    if kv_count > 4096 {
        kv_count = 4096;
    }

    let mut meta = GGUFMeta {
        tensor_count,
        ..Default::default()
    };
    let mut head_count: u64 = 0;
    let mut head_kv: u64 = 0;
    let mut head_kv_arr_sum: u64 = 0;
    let mut head_kv_arr_cnt: usize = 0;
    let mut embd_len: u64 = 0;
    let mut key_len: u64 = 0;
    let mut val_len: u64 = 0;
    let mut loop_start: u64 = 0;
    let mut loop_end: u64 = 0;
    let mut loop_count: u64 = 0;

    for _ in 0..kv_count {
        let Ok(k) = r.read_string(256) else { break };
        let Ok(vt) = r.read_u32() else { break };
        if k.starts_with("clip.") {
            meta.is_clip = true;
        }

        if k == "general.architecture" && vt == GGUF_TYPE_STRING {
            if let Ok(v) = r.read_string(128) {
                let trimmed = v.trim().to_string();
                let low = trimmed.to_lowercase();
                if low == "clip" {
                    meta.is_clip = true;
                }
                if low.contains("eagle")
                    || low.contains("dspark")
                    || low.contains("mtp")
                    || low.contains("dflash")
                    || low.contains("medusa")
                {
                    meta.is_draft = true;
                }
                meta.architecture = trimmed;
            }
        } else if k == "general.type" && vt == GGUF_TYPE_STRING {
            if let Ok(v) = r.read_string(64) {
                meta.file_type_kind = v.trim().to_lowercase();
            }
        } else if k == "general.name" && vt == GGUF_TYPE_STRING {
            if let Ok(v) = r.read_string(256) {
                meta.model_name = v.trim().to_string();
            }
        } else if k.ends_with(".context_length") {
            if let Ok(Some(v)) = r.read_int_value(vt) {
                if v > 0 && v <= 16_777_216 {
                    meta.max_context = v as u32;
                }
            }
        } else if k.ends_with(".block_count") {
            if let Ok(Some(v)) = r.read_int_value(vt) {
                if v > 0 && v <= 1024 {
                    meta.block_count = v as u32;
                }
            }
        } else if k.ends_with(".expert_count") {
            if let Ok(Some(v)) = r.read_int_value(vt) {
                if v > 0 && v <= 4096 {
                    meta.expert_count = v as u32;
                }
            }
        } else if k.ends_with(".expert_used_count") {
            if let Ok(Some(v)) = r.read_int_value(vt) {
                if v > 0 && v <= 512 {
                    meta.expert_used_count = v as u32;
                }
            }
        } else if k.ends_with(".attention.head_count") {
            if let Ok((v_opt, arr_sum, arr_cnt, is_arr)) = r.read_int_or_array_sum(vt) {
                if is_arr && arr_cnt > 0 && arr_sum > 0 {
                    head_count = (arr_sum / arr_cnt as i64) as u64;
                } else if !is_arr {
                    if let Some(v) = v_opt {
                        if v > 0 {
                            head_count = v as u64;
                        }
                    }
                }
            }
        } else if k.ends_with(".attention.head_count_kv") {
            if let Ok((v_opt, arr_sum, arr_cnt, is_arr)) = r.read_int_or_array_sum(vt) {
                if is_arr && arr_cnt > 0 {
                    head_kv_arr_sum = arr_sum.max(0) as u64;
                    head_kv_arr_cnt = arr_cnt;
                } else if !is_arr {
                    if let Some(v) = v_opt {
                        if v > 0 {
                            head_kv = v as u64;
                        }
                    }
                }
            }
        } else if k.ends_with(".loop.start") {
            if let Ok(Some(v)) = r.read_int_value(vt) {
                if v >= 0 {
                    loop_start = v as u64;
                }
            }
        } else if k.ends_with(".loop.end") {
            if let Ok(Some(v)) = r.read_int_value(vt) {
                if v > 0 {
                    loop_end = v as u64;
                }
            }
        } else if k.ends_with(".loop.count") {
            if let Ok(Some(v)) = r.read_int_value(vt) {
                if v > 1 && v <= 16 {
                    loop_count = v as u64;
                }
            }
        } else if k.ends_with(".embedding_length") {
            if let Ok(Some(v)) = r.read_int_value(vt) {
                if v > 0 {
                    embd_len = v as u64;
                    meta.embedding_length = embd_len;
                }
            }
        } else if k.ends_with(".attention.key_length") {
            if let Ok(Some(v)) = r.read_int_value(vt) {
                if v > 0 {
                    key_len = v as u64;
                }
            }
        } else if k.ends_with(".attention.value_length") {
            if let Ok(Some(v)) = r.read_int_value(vt) {
                if v > 0 {
                    val_len = v as u64;
                }
            }
        } else if r.skip_value(vt, 0).is_err() {
            break;
        }
    }

    if meta.block_count > 0 {
        let mut k_dim = key_len;
        if k_dim == 0 && embd_len > 0 && head_count > 0 {
            k_dim = embd_len / head_count;
        }
        if k_dim == 0 {
            k_dim = 128;
        }
        let v_dim = if val_len > 0 { val_len } else { k_dim };
        let mut eff_blocks = meta.block_count as u64;
        if loop_count > 1 && loop_end > loop_start {
            eff_blocks += (loop_end - loop_start) * (loop_count - 1);
        }
        if head_kv_arr_cnt > 0 && head_kv_arr_sum > 0 {
            let mut total_heads = head_kv_arr_sum;
            if loop_count > 1 && loop_end > loop_start && head_kv_arr_cnt == meta.block_count as usize
            {
                let avg = (head_kv_arr_sum as f64) / (head_kv_arr_cnt as f64);
                total_heads += (avg * ((loop_end - loop_start) * (loop_count - 1)) as f64) as u64;
            }
            meta.kv_bytes_per_token_f16 = total_heads * (k_dim + v_dim) * 2;
        } else {
            let mut kv_heads = head_kv;
            if kv_heads == 0 {
                kv_heads = head_count;
            }
            if kv_heads == 0 && embd_len > 0 && k_dim > 0 {
                kv_heads = embd_len / k_dim;
            }
            if kv_heads == 0 {
                kv_heads = 4;
            }
            meta.kv_bytes_per_token_f16 = eff_blocks * kv_heads * (k_dim + v_dim) * 2;
        }
    }

    meta
}

pub fn format_context_short(tokens: u32) -> String {
    if tokens == 0 {
        return String::new();
    }
    if tokens >= 1_000_000 {
        let m = tokens as f64 / 1_048_576.0;
        if (0.95..=1.05).contains(&m) {
            return "1M".to_string();
        }
        if (1.9..=2.1).contains(&m) {
            return "2M".to_string();
        }
        return format!("{:.1}M", tokens as f64 / 1_000_000.0);
    }
    let mut k = tokens / 1024;
    if tokens % 1000 == 0 && tokens % 1024 != 0 {
        k = tokens / 1000;
    }
    format!("{k}K")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;

    fn append_gguf_string(buf: &mut Vec<u8>, s: &str) {
        buf.extend_from_slice(&(s.len() as u64).to_le_bytes());
        buf.extend_from_slice(s.as_bytes());
    }

    fn append_gguf_kv_string(buf: &mut Vec<u8>, k: &str, v: &str) {
        append_gguf_string(buf, k);
        buf.extend_from_slice(&GGUF_TYPE_STRING.to_le_bytes());
        append_gguf_string(buf, v);
    }

    fn append_gguf_kv_u32(buf: &mut Vec<u8>, k: &str, v: u32) {
        append_gguf_string(buf, k);
        buf.extend_from_slice(&GGUF_TYPE_UINT32.to_le_bytes());
        buf.extend_from_slice(&v.to_le_bytes());
    }

    #[test]
    fn test_inspect_gguf_header_parses_1m_context_past_large_arrays() {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"GGUF");
        buf.extend_from_slice(&3u32.to_le_bytes());
        buf.extend_from_slice(&0u64.to_le_bytes());
        buf.extend_from_slice(&8u64.to_le_bytes());

        append_gguf_kv_string(&mut buf, "general.architecture", "qwen4exp");
        append_gguf_kv_string(&mut buf, "general.name", "Qwen4-35B-A3B");

        append_gguf_string(&mut buf, "tokenizer.ggml.tokens");
        buf.extend_from_slice(&GGUF_TYPE_ARRAY.to_le_bytes());
        buf.extend_from_slice(&GGUF_TYPE_STRING.to_le_bytes());
        buf.extend_from_slice(&256u64.to_le_bytes());
        for _ in 0..256 {
            append_gguf_string(&mut buf, "tok");
        }

        append_gguf_kv_u32(&mut buf, "qwen4exp.context_length", 1_048_576);
        append_gguf_kv_u32(&mut buf, "qwen4exp.block_count", 41);
        append_gguf_kv_u32(&mut buf, "qwen4exp.attention.head_count", 16);
        append_gguf_kv_u32(&mut buf, "qwen4exp.attention.head_count_kv", 2);
        append_gguf_kv_u32(&mut buf, "qwen4exp.expert_count", 256);

        let dir = tempdir().unwrap();
        let p = dir.path().join("qwen4-test.gguf");
        fs::File::create(&p).unwrap().write_all(&buf).unwrap();

        let meta = inspect_gguf_header(p.to_str().unwrap());
        assert_eq!(meta.architecture, "qwen4exp");
        assert_eq!(meta.model_name, "Qwen4-35B-A3B");
        assert_eq!(meta.max_context, 1_048_576);
        assert_eq!(meta.block_count, 41);
        assert_eq!(meta.expert_count, 256);
        assert!(meta.kv_bytes_per_token_f16 > 0);
        assert_eq!(format_context_short(meta.max_context), "1M");
    }

    #[test]
    fn test_inspect_gguf_per_layer_head_count_kv_array() {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"GGUF");
        buf.extend_from_slice(&3u32.to_le_bytes());
        buf.extend_from_slice(&0u64.to_le_bytes());
        buf.extend_from_slice(&6u64.to_le_bytes());

        append_gguf_kv_string(&mut buf, "general.architecture", "hybrid_moe");
        append_gguf_kv_u32(&mut buf, "hybrid_moe.context_length", 1_048_576);
        append_gguf_kv_u32(&mut buf, "hybrid_moe.block_count", 8);
        append_gguf_kv_u32(&mut buf, "hybrid_moe.attention.key_length", 128);
        append_gguf_kv_u32(&mut buf, "hybrid_moe.attention.value_length", 128);

        append_gguf_string(&mut buf, "hybrid_moe.attention.head_count_kv");
        buf.extend_from_slice(&GGUF_TYPE_ARRAY.to_le_bytes());
        buf.extend_from_slice(&GGUF_TYPE_UINT32.to_le_bytes());
        buf.extend_from_slice(&8u64.to_le_bytes());
        for h in [0u32, 0, 0, 2, 0, 0, 0, 2] {
            buf.extend_from_slice(&h.to_le_bytes());
        }

        let dir = tempdir().unwrap();
        let p = dir.path().join("hybrid-test.gguf");
        fs::File::create(&p).unwrap().write_all(&buf).unwrap();

        let meta = inspect_gguf_header(p.to_str().unwrap());
        assert_eq!(meta.kv_bytes_per_token_f16, 2048);
    }

    #[test]
    fn test_inspect_gguf_type_clip_and_tensor_count() {
        let dir = tempdir().unwrap();

        let mut im_buf = Vec::new();
        im_buf.extend_from_slice(b"GGUF");
        im_buf.extend_from_slice(&3u32.to_le_bytes());
        im_buf.extend_from_slice(&12u64.to_le_bytes());
        im_buf.extend_from_slice(&1u64.to_le_bytes());
        append_gguf_kv_string(&mut im_buf, "general.type", "imatrix");
        let im_p = dir.path().join("imatrix.gguf");
        fs::File::create(&im_p).unwrap().write_all(&im_buf).unwrap();
        let im_meta = inspect_gguf_header(im_p.to_str().unwrap());
        assert_eq!(im_meta.file_type_kind, "imatrix");
        assert_eq!(im_meta.tensor_count, 12);
        assert!(!im_meta.is_clip);

        let mut clip_buf = Vec::new();
        clip_buf.extend_from_slice(b"GGUF");
        clip_buf.extend_from_slice(&3u32.to_le_bytes());
        clip_buf.extend_from_slice(&288u64.to_le_bytes());
        clip_buf.extend_from_slice(&2u64.to_le_bytes());
        append_gguf_kv_string(&mut clip_buf, "general.architecture", "clip");
        append_gguf_kv_string(&mut clip_buf, "clip.projector_type", "mlp");
        let clip_p = dir.path().join("mmproj-clip.gguf");
        fs::File::create(&clip_p).unwrap().write_all(&clip_buf).unwrap();
        let clip_meta = inspect_gguf_header(clip_p.to_str().unwrap());
        assert_eq!(clip_meta.architecture, "clip");
        assert!(clip_meta.is_clip);
        assert_eq!(clip_meta.tensor_count, 288);
    }
}
