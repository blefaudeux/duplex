// FastFlowLM owns the XRT contexts. Keep the manager and device alive until
// the model is destroyed. No FLM daemon, network client or audio files.
#pragma once
#include "npu_utils/npu_utils.hpp"
#include "models/parakeet_tdt/parakeet_tdt_npu.hpp"
#include <stdexcept>

class Parakeet {
    xrt::device device{0};
    npu_xclbin_manager manager{npu_device::device_npu2, &device, false};
    parakeet_tdt_npu model;

    void require_npu() const {
        std::string enc_error, dec_error;
        const auto enc = model.encoder(&enc_error);
        const auto dec = model.decoder(&dec_error);
        if (enc != "npu" || dec.rfind("npu", 0) != 0)
            throw std::runtime_error("Parakeet offload failed. Encoder " + enc +
                " " + enc_error + ", decoder " + dec + " " + dec_error);
    }
public:
    explicit Parakeet(const char *weights)
        : model(&manager, weights, "flm/opt/fastflowlm/share/flm/xclbins/Parakeet-TDT-0.6B-v3-NPU2") {
        require_npu();
        fprintf(stderr, "Parakeet encoder %s, decoder %s\n",
                model.encoder().c_str(), model.decoder().c_str());
    }

    void transcribe(const std::vector<float> &samples, FILE *out) {
        const auto chunks = model.transcribe(samples.data(), samples.size(), {});
        // The runtime can switch to host execution after a device error.
        // Fail before returning any text so Duplex can replay this window.
        require_npu();
        for (const auto &chunk : chunks) {
            for (const auto &word : chunk.words) {
                std::string text = word.text;
                for (auto &ch : text) if (ch == '\r' || ch == '\n') ch = ' ';
                fprintf(out, "TEXT %lld:%lld %s\n", std::llround(word.start * 100),
                        std::llround(word.end * 100), text.c_str());
            }
        }
    }
};
