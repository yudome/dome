#![allow(non_camel_case_types)]

use std::os::raw::{c_char, c_int, c_void};

pub enum llama_model {}
pub enum llama_context {}
pub enum llama_vocab {}
pub enum llama_sampler {}
pub enum llama_adapter_lora {}
pub enum llama_batch_ext {}
pub enum mtmd_context {}
pub enum mtmd_bitmap {}
pub enum mtmd_input_chunks {}
pub enum mtmd_input_chunk {}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct lupa_omni_vram {
    pub required_bytes: u64,
    pub free_bytes: u64,
    pub model_bytes: u64,
    pub context_bytes: u64,
    pub compute_bytes: u64,
    pub mmproj_bytes: u64,
    pub devices: i32,
    pub rc: i32,
}

pub type ggml_log_callback = Option<unsafe extern "C" fn(c_int, *const c_char, *mut c_void)>;
pub type mtmd_helper_post_decode_callback =
    Option<unsafe extern "C" fn(*const c_void, *mut c_void) -> i32>;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct llama_model_params {
    pub devices: *mut *mut c_void,
    pub tensor_buft_overrides: *const c_void,
    pub n_gpu_layers: i32,
    pub split_mode: i32,
    pub load_mode: i32,
    pub lazy_mode: i32,
    pub main_gpu: i32,
    pub tensor_split: *const f32,
    pub progress_callback: *const c_void,
    pub progress_callback_user_data: *mut c_void,
    pub kv_overrides: *const c_void,
    pub vocab_only: bool,
    pub check_tensors: bool,
    pub use_extra_bufts: bool,
    pub no_host: bool,
    pub no_alloc: bool,
    pub load_mtp: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct llama_context_params {
    pub n_ctx: u32,
    pub n_batch: u32,
    pub n_ubatch: u32,
    pub n_seq_max: u32,
    pub n_rs_seq: u32,
    pub n_outputs_max: u32,
    pub n_outputs_max_per_seq: u32,
    pub n_threads: i32,
    pub n_threads_batch: i32,
    pub ctx_type: i32,
    pub rope_scaling_type: i32,
    pub pooling_type: i32,
    pub attention_type: i32,
    pub flash_attn_type: i32,
    pub rope_freq_base: f32,
    pub rope_freq_scale: f32,
    pub yarn_ext_factor: f32,
    pub yarn_attn_factor: f32,
    pub yarn_beta_fast: f32,
    pub yarn_beta_slow: f32,
    pub yarn_orig_ctx: u32,
    pub cb_eval: *const c_void,
    pub cb_eval_user_data: *mut c_void,
    pub type_k: i32,
    pub type_v: i32,
    pub moe_cache_size: usize,
    pub moe_cache_cpu_share: f32,
    pub abort_callback: *const c_void,
    pub abort_callback_data: *mut c_void,
    pub embeddings: bool,
    pub offload_kqv: bool,
    pub no_perf: bool,
    pub op_offload: bool,
    pub swa_full: bool,
    pub kv_unified: bool,
    pub samplers: *mut c_void,
    pub n_samplers: usize,
    pub ctx_other: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct llama_sampler_chain_params {
    pub no_perf: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct mtmd_context_params {
    pub use_gpu: bool,
    pub device: *mut c_void,
    pub print_timings: bool,
    pub n_threads: i32,
    pub image_marker: *const c_char,
    pub media_marker: *const c_char,
    pub flash_attn_type: i32,
    pub warmup: bool,
    pub image_min_tokens: i32,
    pub image_max_tokens: i32,
    pub cb_eval: *const c_void,
    pub cb_eval_user_data: *mut c_void,
    pub batch_max_tokens: i32,
    pub progress_callback: *const c_void,
    pub progress_callback_user_data: *mut c_void,
}

#[repr(C)]
pub struct mtmd_input_text {
    pub text: *const c_char,
    pub text_len: usize,
    pub add_special: bool,
    pub parse_special: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct mtmd_input_part {
    pub text: *const mtmd_input_text,
    pub bitmap: *mut mtmd_bitmap,
}

pub const GGML_TYPE_F16: i32 = 1;
pub const LLAMA_FLASH_ATTN_TYPE_AUTO: i32 = -1;
pub const LLAMA_PROCESS_TYPE_DECODE: i32 = 1;
pub const MTMD_INPUT_CHUNK_TYPE_TEXT: i32 = 0;
pub const MTMD_INPUT_CHUNK_TYPE_IMAGE: i32 = 1;

unsafe extern "C" {
    pub fn lupa_omni_estimate_vram(
        model_path: *const c_char,
        mmproj_path: *const c_char,
        n_ctx: u32,
        n_batch: u32,
        n_ubatch: u32,
        n_gpu_layers: i32,
        threads: i32,
        image_max_tokens: i32,
        out: *mut lupa_omni_vram,
    ) -> i32;
    pub fn ggml_backend_load_all();
    pub fn llama_backend_init();
    pub fn llama_log_set(cb: ggml_log_callback, ud: *mut c_void);
    pub fn llama_model_default_params() -> llama_model_params;
    pub fn llama_context_default_params() -> llama_context_params;
    pub fn llama_model_load_from_file(
        path: *const c_char,
        params: llama_model_params,
    ) -> *mut llama_model;
    pub fn llama_model_free(model: *mut llama_model);
    pub fn llama_init_from_model(
        model: *mut llama_model,
        params: llama_context_params,
    ) -> *mut llama_context;
    pub fn llama_free(ctx: *mut llama_context);
    pub fn llama_n_ctx(ctx: *const llama_context) -> u32;
    pub fn llama_n_ubatch(ctx: *const llama_context) -> u32;
    pub fn llama_get_causal_attn(ctx: *const llama_context) -> bool;
    pub fn llama_model_get_vocab(model: *const llama_model) -> *const llama_vocab;
    pub fn llama_model_is_recurrent(model: *const llama_model) -> bool;
    pub fn llama_model_is_hybrid(model: *const llama_model) -> bool;
    pub fn llama_get_memory(ctx: *const llama_context) -> *mut c_void;
    pub fn llama_memory_seq_rm(mem: *mut c_void, seq: i32, p0: i32, p1: i32) -> bool;
    pub fn llama_memory_seq_add(mem: *mut c_void, seq: i32, p0: i32, p1: i32, delta: i32);
    pub fn llama_memory_seq_pos_max(mem: *mut c_void, seq: i32) -> i32;
    pub fn llama_memory_can_shift(mem: *mut c_void) -> bool;
    pub fn llama_memory_clear(mem: *mut c_void, data: bool);
    pub fn llama_state_seq_get_size(ctx: *mut llama_context, seq: i32) -> usize;
    pub fn llama_state_seq_get_data(
        ctx: *mut llama_context,
        dst: *mut u8,
        size: usize,
        seq: i32,
    ) -> usize;
    pub fn llama_state_seq_set_data(
        ctx: *mut llama_context,
        src: *const u8,
        size: usize,
        seq: i32,
    ) -> usize;
    pub fn llama_batch_ext_init(ctx: *mut llama_context) -> *mut llama_batch_ext;
    pub fn llama_batch_ext_free(batch: *mut llama_batch_ext);
    pub fn llama_batch_ext_clear(batch: *mut llama_batch_ext);
    pub fn llama_batch_ext_add_token(batch: *mut llama_batch_ext, seq: i32, tok: i32) -> i32;
    pub fn llama_batch_ext_set_pos(batch: *mut llama_batch_ext, idx: i32, pos: *const i32) -> bool;
    pub fn llama_batch_ext_set_output_logits(
        batch: *mut llama_batch_ext,
        idx: i32,
        value: bool,
    ) -> bool;
    pub fn llama_process(ctx: *mut llama_context, kind: i32, batch: *mut llama_batch_ext) -> i32;
    pub fn llama_sampler_chain_default_params() -> llama_sampler_chain_params;
    pub fn llama_sampler_chain_init(params: llama_sampler_chain_params) -> *mut llama_sampler;
    pub fn llama_sampler_chain_add(chain: *mut llama_sampler, smpl: *mut llama_sampler);
    pub fn llama_sampler_init_greedy() -> *mut llama_sampler;
    pub fn llama_sampler_init_grammar(
        vocab: *const llama_vocab,
        grammar_str: *const c_char,
        grammar_root: *const c_char,
    ) -> *mut llama_sampler;
    pub fn llama_sampler_sample(smpl: *mut llama_sampler, ctx: *mut llama_context, idx: i32)
    -> i32;
    pub fn llama_sampler_free(smpl: *mut llama_sampler);
    pub fn llama_vocab_is_eog(vocab: *const llama_vocab, tok: i32) -> bool;
    pub fn llama_adapter_lora_init(
        model: *mut llama_model,
        path_lora: *const c_char,
    ) -> *mut llama_adapter_lora;
    pub fn llama_adapter_lora_free(adapter: *mut llama_adapter_lora);
    pub fn llama_set_adapters_lora(
        ctx: *mut llama_context,
        adapters: *mut *mut llama_adapter_lora,
        n_adapters: usize,
        scales: *mut f32,
    ) -> i32;
    #[cfg(test)]
    pub fn llama_tokenize(
        vocab: *const llama_vocab,
        text: *const c_char,
        text_len: i32,
        tokens: *mut i32,
        n_tokens_max: i32,
        add_special: bool,
        parse_special: bool,
    ) -> i32;
    pub fn llama_token_to_piece(
        vocab: *const llama_vocab,
        tok: i32,
        buf: *mut c_char,
        len: i32,
        lstrip: i32,
        special: bool,
    ) -> i32;
    pub fn mtmd_context_params_default() -> mtmd_context_params;
    pub fn mtmd_init_from_file(
        path: *const c_char,
        model: *const llama_model,
        params: mtmd_context_params,
    ) -> *mut mtmd_context;
    pub fn mtmd_free(ctx: *mut mtmd_context);
    pub fn mtmd_get_audio_sample_rate(ctx: *const mtmd_context) -> i32;
    pub fn mtmd_decode_use_non_causal(
        ctx: *const mtmd_context,
        chunk: *const mtmd_input_chunk,
    ) -> bool;
    pub fn mtmd_helper_log_set(cb: ggml_log_callback, ud: *mut c_void);
    pub fn mtmd_bitmap_init(nx: u32, ny: u32, data: *const u8) -> *mut mtmd_bitmap;
    pub fn mtmd_bitmap_init_from_audio(n: usize, data: *const f32) -> *mut mtmd_bitmap;
    pub fn mtmd_bitmap_free(bitmap: *mut mtmd_bitmap);
    pub fn mtmd_input_chunks_init() -> *mut mtmd_input_chunks;
    pub fn mtmd_input_chunks_free(chunks: *mut mtmd_input_chunks);
    pub fn mtmd_input_chunks_size(chunks: *const mtmd_input_chunks) -> usize;
    pub fn mtmd_input_chunks_get(
        chunks: *const mtmd_input_chunks,
        idx: usize,
    ) -> *const mtmd_input_chunk;
    pub fn mtmd_input_chunk_get_type(chunk: *const mtmd_input_chunk) -> i32;
    pub fn mtmd_input_chunk_get_n_tokens(chunk: *const mtmd_input_chunk) -> usize;
    pub fn mtmd_tokenize_from_parts(
        ctx: *const mtmd_context,
        out: *mut mtmd_input_chunks,
        parts: *const *const mtmd_input_part,
        n_parts: usize,
        add_special: bool,
    ) -> i32;
    pub fn mtmd_encode_chunk(ctx: *mut mtmd_context, chunk: *const mtmd_input_chunk) -> i32;
    pub fn mtmd_get_output_embd(ctx: *mut mtmd_context) -> *mut f32;
    pub fn mtmd_helper_eval_chunk_single(
        ctx: *mut mtmd_context,
        lctx: *mut llama_context,
        chunk: *const mtmd_input_chunk,
        n_past: i32,
        seq_id: i32,
        n_batch: i32,
        logits_last: bool,
        new_n_past: *mut i32,
    ) -> i32;
    pub fn mtmd_helper_decode_image_chunk(
        ctx: *mut mtmd_context,
        lctx: *mut llama_context,
        chunk: *const mtmd_input_chunk,
        encoded_embd: *mut f32,
        n_past: i32,
        seq_id: i32,
        n_batch: i32,
        new_n_past: *mut i32,
        callback: mtmd_helper_post_decode_callback,
        user_data: *mut c_void,
    ) -> i32;
}
