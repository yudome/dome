#include "fit.h"
#include "ggml-backend.h"
#include "llama.h"
#include "mtmd.h"

#include <cstdint>
#include <cstring>
#include <exception>
#include <string>
#include <vector>

extern "C" {

struct lupa_omni_vram {
    uint64_t required_bytes;
    uint64_t free_bytes;
    uint64_t model_bytes;
    uint64_t context_bytes;
    uint64_t compute_bytes;
    uint64_t mmproj_bytes;
    int32_t devices;
    int32_t rc;
};

int lupa_omni_estimate_vram(const char * model_path, const char * mmproj_path,
                            uint32_t n_ctx, uint32_t n_batch, uint32_t n_ubatch,
                            int32_t n_gpu_layers, int32_t threads,
                            int32_t image_max_tokens,
                            struct lupa_omni_vram * out) {
    if (!out) {
        return -1;
    }
    std::memset(out, 0, sizeof(*out));
    if (n_gpu_layers <= 0) {
        return 0;
    }
    try {
        bool any_gpu = false;
        for (size_t i = 0; i < ggml_backend_dev_count(); i++) {
            ggml_backend_dev_t dev = ggml_backend_dev_get(i);
            const auto type = ggml_backend_dev_type(dev);
            if (type == GGML_BACKEND_DEVICE_TYPE_GPU || type == GGML_BACKEND_DEVICE_TYPE_IGPU) {
                any_gpu = true;
                break;
            }
        }
        if (!any_gpu) {
            out->rc = 0;
            return 0;
        }

        std::vector<std::string> paths = {model_path};
        llama_model_params mp = llama_model_default_params();
        mp.n_gpu_layers = n_gpu_layers;
        llama_context_params cp = llama_context_default_params();
        cp.n_ctx = n_ctx;
        cp.n_batch = n_batch;
        cp.n_ubatch = n_ubatch;
        cp.n_outputs_max = 1;
        cp.n_threads = threads;
        cp.n_threads_batch = threads;
        cp.flash_attn_type = LLAMA_FLASH_ATTN_TYPE_AUTO;
        cp.offload_kqv = true;
        cp.op_offload = true;
        cp.no_perf = true;
        cp.swa_full = false;
        cp.type_k = GGML_TYPE_F16;
        cp.type_v = GGML_TYPE_F16;

        std::vector<ggml_backend_dev_t> devs;
        uint32_t hp_ngl = 0;
        uint32_t hp_nsk = 0;
        uint32_t hp_nct = 0;
        uint32_t hp_nex = 0;
        auto dmds = common_get_device_memory_data(
            paths, &mp, &cp, devs, hp_ngl, hp_nsk, hp_nct, hp_nex, GGML_LOG_LEVEL_ERROR);
        if (dmds.size() != devs.size() + 1) {
            out->rc = -3;
            return out->rc;
        }

        mtmd_context_params mp_mtmd = mtmd_context_params_default();
        mp_mtmd.use_gpu = false;
        mp_mtmd.warmup = true;
        mp_mtmd.print_timings = false;
        mp_mtmd.n_threads = 1;
        mp_mtmd.image_max_tokens = image_max_tokens;
        mp_mtmd.progress_callback = nullptr;
        auto usage = mtmd_get_memory_usage(mmproj_path, mp_mtmd);
        if (usage.backend_mem_usage.empty()) {
            out->rc = -6;
            return out->rc;
        }
        uint64_t mmproj_bytes = 0;
        for (const auto & entry : usage.backend_mem_usage) {
            mmproj_bytes += static_cast<uint64_t>(entry.second);
        }

        uint64_t model_bytes = 0;
        uint64_t context_bytes = 0;
        uint64_t compute_bytes = 0;
        uint64_t required_bytes = 0;
        uint64_t free_min = UINT64_MAX;
        int32_t gpu_devices = 0;
        for (size_t i = 0; i < devs.size(); i++) {
            ggml_backend_dev_t dev = devs[i];
            const auto type = ggml_backend_dev_type(dev);
            if (type != GGML_BACKEND_DEVICE_TYPE_GPU && type != GGML_BACKEND_DEVICE_TYPE_IGPU) {
                continue;
            }
            const auto & d = dmds[i];
            model_bytes += static_cast<uint64_t>(d.model);
            context_bytes += static_cast<uint64_t>(d.context);
            compute_bytes += static_cast<uint64_t>(d.compute);
            uint64_t dev_required = static_cast<uint64_t>(d.model)
                                  + static_cast<uint64_t>(d.context)
                                  + static_cast<uint64_t>(d.compute);
            if (gpu_devices == 0) {
                dev_required += mmproj_bytes;
            }
            if (dev_required > required_bytes) {
                required_bytes = dev_required;
            }
            size_t free_bytes = 0;
            size_t total_bytes = 0;
            ggml_backend_dev_memory(dev, &free_bytes, &total_bytes);
            if (static_cast<uint64_t>(free_bytes) < free_min) {
                free_min = static_cast<uint64_t>(free_bytes);
            }
            gpu_devices++;
        }
        out->model_bytes = model_bytes;
        out->context_bytes = context_bytes;
        out->compute_bytes = compute_bytes;
        out->mmproj_bytes = mmproj_bytes;
        out->devices = gpu_devices;
        if (gpu_devices == 0) {
            out->rc = 0;
            return 0;
        }
        out->required_bytes = required_bytes;
        out->free_bytes = free_min == UINT64_MAX ? 0 : free_min;
        out->rc = 0;
        return 0;
    } catch (const std::exception &) {
        out->rc = -4;
        return out->rc;
    } catch (...) {
        out->rc = -5;
        return out->rc;
    }
}
}
