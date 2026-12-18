#[cfg(all(feature = "llama", lupa_has_llama))]
mod linked {
    use std::ffi::CString;
    use std::os::raw::{c_char, c_int, c_void};
    use std::ptr;
    use std::sync::{Arc, Once};

    use crate::backend::{Backend, Part, PosRange};
    use crate::ffi::*;
    use crate::{Config, OmniError, VramEstimate, VRAM_MARGIN_BYTES};

    unsafe extern "C" fn quiet_log(level: c_int, text: *const c_char, _ud: *mut c_void) {
        if level >= 3 && !text.is_null() {
            let len = unsafe { libc::strlen(text) };
            unsafe {
                libc::write(2, text as *const c_void, len);
            }
        }
    }

    fn ensure_init() {
        static INIT: Once = Once::new();
        INIT.call_once(|| unsafe {
            ggml_backend_load_all();
            llama_backend_init();
            llama_log_set(Some(quiet_log), ptr::null_mut());
            mtmd_helper_log_set(Some(quiet_log), ptr::null_mut());
        });
    }

    pub fn estimate_vram(config: &Config) -> Result<VramEstimate, OmniError> {
        ensure_init();
        if config.n_gpu_layers <= 0 {
            return Ok(VramEstimate {
                margin_bytes: VRAM_MARGIN_BYTES,
                n_gpu_layers: config.n_gpu_layers,
                n_ctx: config.n_ctx,
                n_ubatch: config.n_ubatch,
                image_max_tokens: config.image_max_tokens,
                ..VramEstimate::default()
            });
        }
        let model_path = CString::new(config.model_path.to_string_lossy().as_bytes())
            .map_err(|_| OmniError::EstimateFailed("model path contains nul".to_string()))?;
        let mmproj_path = CString::new(config.mmproj_path.to_string_lossy().as_bytes())
            .map_err(|_| OmniError::EstimateFailed("mmproj path contains nul".to_string()))?;
        let mut raw = lupa_omni_vram::default();
        let rc = unsafe {
            lupa_omni_estimate_vram(
                model_path.as_ptr(),
                mmproj_path.as_ptr(),
                config.n_ctx,
                config.n_batch,
                config.n_ubatch,
                config.n_gpu_layers,
                config.threads,
                config.image_max_tokens,
                &mut raw,
            )
        };
        if rc != 0 || raw.rc != 0 {
            let code = if raw.rc != 0 { raw.rc } else { rc };
            return Err(OmniError::EstimateFailed(format!(
                "vram estimate failed (rc={code})"
            )));
        }
        Ok(VramEstimate {
            required_bytes: raw.required_bytes,
            free_bytes: raw.free_bytes,
            margin_bytes: VRAM_MARGIN_BYTES,
            model_bytes: raw.model_bytes,
            context_bytes: raw.context_bytes,
            compute_bytes: raw.compute_bytes,
            mmproj_bytes: raw.mmproj_bytes,
            devices: raw.devices.max(0) as u32,
            n_gpu_layers: config.n_gpu_layers,
            n_ctx: config.n_ctx,
            n_ubatch: config.n_ubatch,
            image_max_tokens: config.image_max_tokens,
        })
    }

    struct Cleanup {
        chunks: *mut mtmd_input_chunks,
        bitmaps: Vec<*mut mtmd_bitmap>,
    }

    impl Drop for Cleanup {
        fn drop(&mut self) {
            unsafe {
                if !self.chunks.is_null() {
                    mtmd_input_chunks_free(self.chunks);
                }
                for b in self.bitmaps.drain(..) {
                    mtmd_bitmap_free(b);
                }
            }
        }
    }

    struct Shared {
        model: *mut llama_model,
        mctx: *mut mtmd_context,
        vocab: *const llama_vocab,
        adapter: *mut llama_adapter_lora,
        audio_rate: u32,
        recurrent: bool,
    }

    unsafe impl Send for Shared {}
    unsafe impl Sync for Shared {}

    impl Drop for Shared {
        fn drop(&mut self) {
            unsafe {
                mtmd_free(self.mctx);
                llama_adapter_lora_free(self.adapter);
                llama_model_free(self.model);
            }
        }
    }

    pub struct LlamaBackend {
        ctx: *mut llama_context,
        mem: *mut c_void,
        sampler: *mut llama_sampler,
        batch: *mut llama_batch_ext,
        n_past: i32,
        n_batch: i32,
        lora_scale: f32,
        can_shift: bool,
        last_image_tokens: u32,
        shared: Arc<Shared>,
    }

    unsafe impl Send for LlamaBackend {}

    fn make_sampler(
        vocab: *const llama_vocab,
        grammar: Option<&str>,
    ) -> Result<*mut llama_sampler, String> {
        unsafe {
            let sparams = llama_sampler_chain_default_params();
            let sampler = llama_sampler_chain_init(sparams);
            if sampler.is_null() {
                return Err("failed to create sampler".to_string());
            }
            if let Some(grammar) = grammar {
                let grammar_str = match CString::new(grammar) {
                    Ok(value) => value,
                    Err(_) => {
                        llama_sampler_free(sampler);
                        return Err("grammar contains nul".to_string());
                    }
                };
                let root = CString::new("root").unwrap();
                let grammar_sampler =
                    llama_sampler_init_grammar(vocab, grammar_str.as_ptr(), root.as_ptr());
                if grammar_sampler.is_null() {
                    llama_sampler_free(sampler);
                    return Err("failed to parse grammar".to_string());
                }
                llama_sampler_chain_add(sampler, grammar_sampler);
            }
            llama_sampler_chain_add(sampler, llama_sampler_init_greedy());
            Ok(sampler)
        }
    }

    impl LlamaBackend {
        #[cfg(test)]
        pub fn load(config: &Config) -> Result<Self, OmniError> {
            Self::load_maybe_pair(config, None).map(|(main, _)| main)
        }

        pub fn load_pair(config: &Config) -> Result<(Self, Self), OmniError> {
            let (main, ground) = Self::load_maybe_pair(config, Some(config.ground_n_ctx))?;
            Ok((main, ground.expect("grounding context")))
        }

        unsafe fn new_context(
            shared: &Arc<Shared>,
            config: &Config,
            n_ctx: u32,
            scale: f32,
        ) -> Result<Self, String> {
            let n_batch = config.n_batch.min(n_ctx);
            let n_ubatch = config.n_ubatch.min(n_batch);
            unsafe {
                let mut cparams = llama_context_default_params();
                cparams.n_ctx = n_ctx;
                cparams.n_batch = n_batch;
                cparams.n_ubatch = n_ubatch;
                cparams.n_outputs_max = 1;
                cparams.n_threads = config.threads;
                cparams.n_threads_batch = config.threads;
                cparams.flash_attn_type = LLAMA_FLASH_ATTN_TYPE_AUTO;
                cparams.offload_kqv = config.n_gpu_layers != 0;
                cparams.op_offload = config.n_gpu_layers != 0;
                cparams.no_perf = true;
                cparams.swa_full = false;
                cparams.type_k = GGML_TYPE_F16;
                cparams.type_v = GGML_TYPE_F16;
                let ctx = llama_init_from_model(shared.model, cparams);
                if ctx.is_null() {
                    return Err("failed to create llama context".to_string());
                }
                let mem = llama_get_memory(ctx);
                let can_shift = llama_memory_can_shift(mem);
                let sampler = match make_sampler(shared.vocab, None) {
                    Ok(sampler) => sampler,
                    Err(error) => {
                        llama_free(ctx);
                        return Err(error);
                    }
                };
                let batch = llama_batch_ext_init(ctx);
                if batch.is_null() {
                    llama_sampler_free(sampler);
                    llama_free(ctx);
                    return Err("failed to create batch".to_string());
                }
                let mut adapters = [shared.adapter];
                let mut scales = [scale];
                let rc =
                    llama_set_adapters_lora(ctx, adapters.as_mut_ptr(), 1, scales.as_mut_ptr());
                if rc != 0 {
                    llama_batch_ext_free(batch);
                    llama_sampler_free(sampler);
                    llama_free(ctx);
                    return Err(format!("failed to set lora scale: {rc}"));
                }
                Ok(Self {
                    ctx,
                    mem,
                    sampler,
                    batch,
                    n_past: 0,
                    n_batch: n_batch as i32,
                    lora_scale: scale,
                    can_shift,
                    last_image_tokens: 0,
                    shared: Arc::clone(shared),
                })
            }
        }

        fn load_maybe_pair(
            config: &Config,
            ground_n_ctx: Option<u32>,
        ) -> Result<(Self, Option<Self>), OmniError> {
            ensure_init();
            if config.n_gpu_layers > 0 {
                let estimate = estimate_vram(config)?;
                if estimate.devices > 0 && !estimate.fits() {
                    return Err(OmniError::InsufficientVram(estimate));
                }
            }
            let model_path = CString::new(config.model_path.to_string_lossy().as_bytes())
                .map_err(|_| OmniError::Load("model path contains nul".to_string()))?;
            let mmproj_path = CString::new(config.mmproj_path.to_string_lossy().as_bytes())
                .map_err(|_| OmniError::Load("mmproj path contains nul".to_string()))?;
            let lora_path = CString::new(config.lora_path.to_string_lossy().as_bytes())
                .map_err(|_| OmniError::Load("lora path contains nul".to_string()))?;
            unsafe {
                let mut mparams = llama_model_default_params();
                mparams.n_gpu_layers = config.n_gpu_layers;
                let model = llama_model_load_from_file(model_path.as_ptr(), mparams);
                if model.is_null() {
                    return Err(OmniError::Load(format!(
                        "failed to load model {}",
                        config.model_path.display()
                    )));
                }
                let mut cparams = llama_context_default_params();
                cparams.n_ctx = config.n_ctx;
                cparams.n_batch = config.n_batch;
                cparams.n_ubatch = config.n_ubatch;
                cparams.n_outputs_max = 1;
                cparams.n_threads = config.threads;
                cparams.n_threads_batch = config.threads;
                cparams.flash_attn_type = LLAMA_FLASH_ATTN_TYPE_AUTO;
                cparams.offload_kqv = config.n_gpu_layers != 0;
                cparams.op_offload = config.n_gpu_layers != 0;
                cparams.no_perf = true;
                cparams.swa_full = false;
                cparams.type_k = GGML_TYPE_F16;
                cparams.type_v = GGML_TYPE_F16;
                let ctx = llama_init_from_model(model, cparams);
                if ctx.is_null() {
                    llama_model_free(model);
                    return Err(OmniError::Load(
                        "failed to create llama context".to_string(),
                    ));
                }
                let mem = llama_get_memory(ctx);
                let mut mmparams = mtmd_context_params_default();
                mmparams.use_gpu = config.n_gpu_layers != 0;
                mmparams.print_timings = false;
                mmparams.n_threads = config.threads;
                mmparams.warmup = config.warmup;
                mmparams.image_max_tokens = config.image_max_tokens;
                let mut mctx = mtmd_init_from_file(mmproj_path.as_ptr(), model, mmparams);
                if mctx.is_null() {
                    llama_free(ctx);
                    llama_model_free(model);
                    return Err(OmniError::Load(format!(
                        "failed to load mmproj {}",
                        config.mmproj_path.display()
                    )));
                }
                let n_ubatch = llama_n_ubatch(ctx) as i32;
                let mixed = mem.is_null() || !llama_get_causal_attn(ctx);
                let non_causal = mtmd_decode_use_non_causal(mctx, ptr::null());
                if config.image_max_tokens > 0 && (mixed || non_causal) {
                    let cap = if mixed { n_ubatch / 2 } else { n_ubatch };
                    if config.image_max_tokens > cap {
                        eprintln!(
                            "lupa-omni: cap image_max_tokens (original={}) to {} (n_ubatch={}) because {}",
                            config.image_max_tokens,
                            cap,
                            n_ubatch,
                            if mixed {
                                "the model processes the prompt in one ubatch"
                            } else {
                                "model needs non-causal attention on image"
                            }
                        );
                        mmparams.image_max_tokens = cap;
                        mtmd_free(mctx);
                        mctx = mtmd_init_from_file(mmproj_path.as_ptr(), model, mmparams);
                        if mctx.is_null() {
                            llama_free(ctx);
                            llama_model_free(model);
                            return Err(OmniError::Load(format!(
                                "failed to load mmproj {}",
                                config.mmproj_path.display()
                            )));
                        }
                    }
                }
                let vocab = llama_model_get_vocab(model);
                let can_shift = llama_memory_can_shift(mem);
                let recurrent = llama_model_is_recurrent(model) || llama_model_is_hybrid(model);
                let audio_rate = {
                    let r = mtmd_get_audio_sample_rate(mctx);
                    if r > 0 { r as u32 } else { 16000 }
                };
                let sampler = match make_sampler(vocab, None) {
                    Ok(sampler) => sampler,
                    Err(error) => {
                        mtmd_free(mctx);
                        llama_free(ctx);
                        llama_model_free(model);
                        return Err(OmniError::Load(error));
                    }
                };
                let batch = llama_batch_ext_init(ctx);
                if batch.is_null() {
                    llama_sampler_free(sampler);
                    mtmd_free(mctx);
                    llama_free(ctx);
                    llama_model_free(model);
                    return Err(OmniError::Load("failed to create batch".to_string()));
                }
                let adapter = llama_adapter_lora_init(model, lora_path.as_ptr());
                if adapter.is_null() {
                    llama_batch_ext_free(batch);
                    llama_sampler_free(sampler);
                    mtmd_free(mctx);
                    llama_free(ctx);
                    llama_model_free(model);
                    return Err(OmniError::Load(format!(
                        "failed to load lora {}",
                        config.lora_path.display()
                    )));
                }
                let mut adapters = [adapter];
                let mut scales = [0.0f32];
                let rc =
                    llama_set_adapters_lora(ctx, adapters.as_mut_ptr(), 1, scales.as_mut_ptr());
                if rc != 0 {
                    llama_adapter_lora_free(adapter);
                    llama_batch_ext_free(batch);
                    llama_sampler_free(sampler);
                    mtmd_free(mctx);
                    llama_free(ctx);
                    llama_model_free(model);
                    return Err(OmniError::Load(format!("failed to set lora scale: {rc}")));
                }
                let shared = Arc::new(Shared {
                    model,
                    mctx,
                    vocab,
                    adapter,
                    audio_rate,
                    recurrent,
                });
                let main = Self {
                    ctx,
                    mem,
                    sampler,
                    batch,
                    n_past: 0,
                    n_batch: config.n_batch as i32,
                    lora_scale: 0.0,
                    can_shift,
                    last_image_tokens: 0,
                    shared: Arc::clone(&shared),
                };
                let ground = match ground_n_ctx {
                    Some(n_ctx) => Some(
                        Self::new_context(&shared, config, n_ctx, 1.0).map_err(OmniError::Load)?,
                    ),
                    None => None,
                };
                Ok((main, ground))
            }
        }

        #[cfg(test)]
        pub(crate) fn count_tokens(&self, text: &str, add_special: bool) -> usize {
            let bytes = text.as_bytes();
            let Ok(len) = i32::try_from(bytes.len()) else {
                return 0;
            };
            unsafe {
                let n = llama_tokenize(
                    self.shared.vocab,
                    bytes.as_ptr() as *const c_char,
                    len,
                    ptr::null_mut(),
                    0,
                    add_special,
                    true,
                );
                if n < 0 { (-n) as usize } else { n as usize }
            }
        }
    }

    impl Drop for LlamaBackend {
        fn drop(&mut self) {
            unsafe {
                llama_batch_ext_free(self.batch);
                llama_sampler_free(self.sampler);
                llama_free(self.ctx);
            }
        }
    }

    impl Backend for LlamaBackend {
        fn audio_rate(&self) -> u32 {
            self.shared.audio_rate
        }

        fn n_ctx(&self) -> u32 {
            unsafe { llama_n_ctx(self.ctx) }
        }

        fn last_image_tokens(&self) -> u32 {
            self.last_image_tokens
        }

        fn can_shift(&self) -> bool {
            self.can_shift
        }

        fn is_recurrent(&self) -> bool {
            self.shared.recurrent
        }

        fn eval_parts(
            &mut self,
            parts: &[Part],
            add_special: bool,
            logits_last: bool,
        ) -> Result<PosRange, String> {
            let start = self.n_past;
            if parts.is_empty() {
                return Ok(PosRange { start, end: start });
            }
            unsafe {
                let n = parts.len();
                let mut cleanup = Cleanup {
                    chunks: ptr::null_mut(),
                    bitmaps: Vec::new(),
                };
                let mut text_structs: Vec<mtmd_input_text> = (0..n)
                    .map(|_| mtmd_input_text {
                        text: ptr::null(),
                        text_len: 0,
                        add_special: false,
                        parse_special: false,
                    })
                    .collect();
                let mut part_structs: Vec<mtmd_input_part> = vec![
                    mtmd_input_part {
                        text: ptr::null(),
                        bitmap: ptr::null_mut(),
                    };
                    n
                ];
                let mut strings: Vec<CString> = Vec::with_capacity(n);
                let mut rgb_bufs: Vec<Vec<u8>> = Vec::with_capacity(n);
                for (i, part) in parts.iter().enumerate() {
                    match part {
                        Part::Text(s) => {
                            let cs = CString::new(s.as_bytes())
                                .map_err(|_| "text contains nul".to_string())?;
                            strings.push(cs);
                            let cs_ref = strings.last().unwrap();
                            text_structs[i] = mtmd_input_text {
                                text: cs_ref.as_ptr(),
                                text_len: s.len(),
                                add_special: false,
                                parse_special: true,
                            };
                            part_structs[i] = mtmd_input_part {
                                text: &text_structs[i] as *const _,
                                bitmap: ptr::null_mut(),
                            };
                        }
                        Part::Audio(pcm) => {
                            if pcm.is_empty() {
                                return Err("empty audio".to_string());
                            }
                            let bm = mtmd_bitmap_init_from_audio(pcm.len(), pcm.as_ptr());
                            if bm.is_null() {
                                return Err("mtmd_bitmap_init_from_audio failed".to_string());
                            }
                            cleanup.bitmaps.push(bm);
                            part_structs[i] = mtmd_input_part {
                                text: ptr::null(),
                                bitmap: bm,
                            };
                        }
                        Part::Image { rgba, w, h } => {
                            let wu = *w as usize;
                            let hu = *h as usize;
                            let need = wu
                                .checked_mul(hu)
                                .and_then(|v| v.checked_mul(4))
                                .ok_or_else(|| "image dimensions overflow".to_string())?;
                            if *w == 0 || *h == 0 || rgba.len() < need {
                                return Err("invalid image data".to_string());
                            }
                            let mut rgb = Vec::with_capacity(wu * hu * 3);
                            for px in rgba[..need].as_chunks::<4>().0 {
                                rgb.extend_from_slice(&px[..3]);
                            }
                            let bm = mtmd_bitmap_init(*w, *h, rgb.as_ptr());
                            if bm.is_null() {
                                return Err("mtmd_bitmap_init failed".to_string());
                            }
                            rgb_bufs.push(rgb);
                            cleanup.bitmaps.push(bm);
                            part_structs[i] = mtmd_input_part {
                                text: ptr::null(),
                                bitmap: bm,
                            };
                        }
                    }
                }
                let ptrs: Vec<*const mtmd_input_part> = part_structs
                    .iter()
                    .map(|p| p as *const mtmd_input_part)
                    .collect();
                let chunks = mtmd_input_chunks_init();
                if chunks.is_null() {
                    return Err("mtmd_input_chunks_init failed".to_string());
                }
                cleanup.chunks = chunks;
                let rc = mtmd_tokenize_from_parts(
                    self.shared.mctx,
                    chunks,
                    ptrs.as_ptr(),
                    ptrs.len(),
                    add_special,
                );
                if rc != 0 {
                    return Err(format!("mtmd_tokenize_from_parts failed: {rc}"));
                }
                let count = mtmd_input_chunks_size(chunks);
                for i in 0..count {
                    let chunk = mtmd_input_chunks_get(chunks, i);
                    let ty = mtmd_input_chunk_get_type(chunk);
                    if ty == MTMD_INPUT_CHUNK_TYPE_IMAGE {
                        self.last_image_tokens = mtmd_input_chunk_get_n_tokens(chunk) as u32;
                    }
                    let mut new_n_past = self.n_past;
                    let rc = if ty == MTMD_INPUT_CHUNK_TYPE_TEXT {
                        mtmd_helper_eval_chunk_single(
                            self.shared.mctx,
                            self.ctx,
                            chunk,
                            self.n_past,
                            0,
                            self.n_batch,
                            logits_last && i + 1 == count,
                            &mut new_n_past,
                        )
                    } else {
                        let enc = mtmd_encode_chunk(self.shared.mctx, chunk);
                        if enc != 0 {
                            return Err(format!("mtmd_encode_chunk failed: {enc}"));
                        }
                        let embd = mtmd_get_output_embd(self.shared.mctx);
                        mtmd_helper_decode_image_chunk(
                            self.shared.mctx,
                            self.ctx,
                            chunk,
                            embd,
                            self.n_past,
                            0,
                            self.n_batch,
                            &mut new_n_past,
                            None,
                            ptr::null_mut(),
                        )
                    };
                    if rc != 0 {
                        return Err(format!("mtmd eval chunk failed: {rc}"));
                    }
                    self.n_past = new_n_past;
                }
                drop(rgb_bufs);
                Ok(PosRange {
                    start,
                    end: self.n_past,
                })
            }
        }

        fn sample(&mut self) -> Result<u32, String> {
            unsafe {
                let tok = llama_sampler_sample(self.sampler, self.ctx, -1);
                if tok < 0 {
                    return Err("llama_sampler_sample failed".to_string());
                }
                Ok(tok as u32)
            }
        }

        fn set_grammar(&mut self, grammar: Option<&str>) -> Result<(), String> {
            let sampler = make_sampler(self.shared.vocab, grammar)?;
            let old = self.sampler;
            self.sampler = sampler;
            unsafe { llama_sampler_free(old) };
            Ok(())
        }

        fn set_lora_scale(&mut self, scale: f32) -> Result<(), String> {
            if scale == self.lora_scale {
                return Ok(());
            }
            unsafe {
                let mut adapters = [self.shared.adapter];
                let mut scales = [scale];
                let rc =
                    llama_set_adapters_lora(self.ctx, adapters.as_mut_ptr(), 1, scales.as_mut_ptr());
                if rc != 0 {
                    return Err(format!("failed to set lora scale: {rc}"));
                }
            }
            self.lora_scale = scale;
            Ok(())
        }

        fn token_piece(&self, tok: u32) -> Vec<u8> {
            unsafe {
                let mut len: usize = 256;
                loop {
                    let mut buf = vec![0u8; len];
                    let n = llama_token_to_piece(
                        self.shared.vocab,
                        tok as i32,
                        buf.as_mut_ptr() as *mut c_char,
                        len as i32,
                        0,
                        false,
                    );
                    if n < 0 {
                        len = (-n) as usize + 1;
                        continue;
                    }
                    buf.truncate(n as usize);
                    return buf;
                }
            }
        }

        fn is_eog(&self, tok: u32) -> bool {
            unsafe { llama_vocab_is_eog(self.shared.vocab, tok as i32) }
        }

        fn decode_token(&mut self, tok: u32) -> Result<(), String> {
            unsafe {
                llama_batch_ext_clear(self.batch);
                let idx = llama_batch_ext_add_token(self.batch, 0, tok as i32);
                if idx < 0 {
                    return Err(format!("llama_batch_ext_add_token failed: {idx}"));
                }
                let pos = self.n_past;
                if !llama_batch_ext_set_pos(self.batch, idx, &pos) {
                    return Err("llama_batch_ext_set_pos failed".to_string());
                }
                if !llama_batch_ext_set_output_logits(self.batch, idx, true) {
                    return Err("llama_batch_ext_set_output_logits failed".to_string());
                }
                let rc = llama_process(self.ctx, LLAMA_PROCESS_TYPE_DECODE, self.batch);
                if rc != 0 {
                    return Err(format!("llama_process decode failed: {rc}"));
                }
                self.n_past += 1;
                Ok(())
            }
        }

        fn seq_rm(&mut self, start: i32, end: i32) -> bool {
            unsafe { llama_memory_seq_rm(self.mem, 0, start, end) }
        }

        fn seq_add(&mut self, start: i32, end: i32, delta: i32) {
            unsafe { llama_memory_seq_add(self.mem, 0, start, end, delta) }
        }

        fn n_past(&self) -> i32 {
            self.n_past
        }

        fn set_n_past(&mut self, pos: i32) {
            self.n_past = pos;
        }

        fn seq_pos_max(&self) -> i32 {
            unsafe { llama_memory_seq_pos_max(self.mem, 0) }
        }

        fn state_save(&mut self) -> Vec<u8> {
            unsafe {
                let size = llama_state_seq_get_size(self.ctx, 0);
                if size == 0 {
                    return Vec::new();
                }
                let mut buf = vec![0u8; size];
                let written = llama_state_seq_get_data(self.ctx, buf.as_mut_ptr(), size, 0);
                buf.truncate(written.min(size));
                buf
            }
        }

        fn state_load(&mut self, data: &[u8]) -> bool {
            if data.is_empty() {
                return false;
            }
            unsafe { llama_state_seq_set_data(self.ctx, data.as_ptr(), data.len(), 0) > 0 }
        }

        fn clear(&mut self) {
            unsafe {
                llama_memory_clear(self.mem, true);
            }
            self.n_past = 0;
        }
    }
}

#[cfg(all(feature = "llama", lupa_has_llama))]
pub use linked::{LlamaBackend, estimate_vram};

#[cfg(not(all(feature = "llama", lupa_has_llama)))]
mod stub {
    use crate::backend::{Backend, Part, PosRange};
    use crate::{Config, OmniError, VramEstimate, VRAM_MARGIN_BYTES};

    pub struct LlamaBackend;

    pub fn estimate_vram(config: &Config) -> Result<VramEstimate, OmniError> {
        if config.n_gpu_layers <= 0 {
            return Ok(VramEstimate {
                margin_bytes: VRAM_MARGIN_BYTES,
                n_gpu_layers: config.n_gpu_layers,
                n_ctx: config.n_ctx,
                n_ubatch: config.n_ubatch,
                image_max_tokens: config.image_max_tokens,
                ..VramEstimate::default()
            });
        }
        Err(OmniError::EstimateFailed(
            "lupa-omni built without libllama/libmtmd; set LUPA_LLAMA_MTMD_DIR to the llama-mtmd runtime and enable feature `llama`".to_string(),
        ))
    }

    impl LlamaBackend {
        #[cfg(test)]
        pub fn load(_config: &Config) -> Result<Self, OmniError> {
            Err(OmniError::Load("lupa-omni built without libllama/libmtmd; set LUPA_LLAMA_MTMD_DIR to the llama-mtmd runtime and enable feature `llama`".to_string()))
        }

        pub fn load_pair(_config: &Config) -> Result<(Self, Self), OmniError> {
            Err(OmniError::Load("lupa-omni built without libllama/libmtmd; set LUPA_LLAMA_MTMD_DIR to the llama-mtmd runtime and enable feature `llama`".to_string()))
        }

        #[cfg(test)]
        pub(crate) fn count_tokens(&self, _text: &str, _add_special: bool) -> usize {
            0
        }
    }

    impl Backend for LlamaBackend {
        fn audio_rate(&self) -> u32 {
            16000
        }
        fn n_ctx(&self) -> u32 {
            0
        }
        fn last_image_tokens(&self) -> u32 {
            0
        }
        fn can_shift(&self) -> bool {
            false
        }
        fn is_recurrent(&self) -> bool {
            false
        }
        fn eval_parts(
            &mut self,
            _parts: &[Part],
            _add_special: bool,
            _logits_last: bool,
        ) -> Result<PosRange, String> {
            Err("llama backend unavailable".to_string())
        }
        fn sample(&mut self) -> Result<u32, String> {
            Err("llama backend unavailable".to_string())
        }
        fn set_grammar(&mut self, grammar: Option<&str>) -> Result<(), String> {
            if grammar.is_some() {
                Err("llama backend unavailable".to_string())
            } else {
                Ok(())
            }
        }
        fn token_piece(&self, _tok: u32) -> Vec<u8> {
            Vec::new()
        }
        fn is_eog(&self, _tok: u32) -> bool {
            true
        }
        fn decode_token(&mut self, _tok: u32) -> Result<(), String> {
            Err("llama backend unavailable".to_string())
        }
        fn seq_rm(&mut self, _start: i32, _end: i32) -> bool {
            false
        }
        fn seq_add(&mut self, _start: i32, _end: i32, _delta: i32) {}
        fn n_past(&self) -> i32 {
            0
        }
        fn set_n_past(&mut self, _pos: i32) {}
        fn seq_pos_max(&self) -> i32 {
            -1
        }
        fn state_save(&mut self) -> Vec<u8> {
            Vec::new()
        }
        fn state_load(&mut self, _data: &[u8]) -> bool {
            false
        }
        fn clear(&mut self) {}
    }
}

#[cfg(not(all(feature = "llama", lupa_has_llama)))]
pub use stub::{LlamaBackend, estimate_vram};
