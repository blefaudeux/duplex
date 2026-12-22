// Persistent, isolated speech worker. Pipes carry mono s16le at 16 kHz.
#include "whisper.h"
#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <string>
#include <utility>
#include <vector>

#ifdef DUPLEX_PARAKEET
#include "parakeet.hpp"
#endif

int main(int argc, char **argv) try {
    if (argc != 4) return 1;
#ifdef DUPLEX_PARAKEET
    // Keep driver diagnostics out of the pipe protocol.
    FILE *out = fdopen(dup(STDOUT_FILENO), "w");
    if (!out || dup2(STDERR_FILENO, STDOUT_FILENO) < 0) return 2;
    Parakeet model(argv[1]);
    const bool npu = true;
#else
    FILE *out = stdout;
    const bool npu = strstr(whisper_print_system_info(), "VITISAI = 1") != nullptr;
    auto opts = whisper_context_default_params();
    opts.use_gpu = false;
    auto *model = whisper_init_from_file_with_params(argv[1], opts);
    if (!model) return 2;
#endif
    auto vp = whisper_vad_default_context_params();
    vp.use_gpu = false;
    vp.n_threads = 1;
    auto *vad = whisper_vad_init_from_file_with_params(argv[2], vp);
    if (!vad) return 3;
#ifndef DUPLEX_PARAKEET
    // Keep five plausible continuations alive through ambiguous words.
    auto p = whisper_full_default_params(WHISPER_SAMPLING_BEAM_SEARCH);
    p.n_threads = 2;
    p.language = argv[3];
    if (strcmp(p.language, "auto") && whisper_lang_id(p.language) < 0) return 4;
    p.no_context = true;
    p.print_progress = p.print_realtime = p.print_timestamps = p.print_special = false;
    p.temperature_inc = 0;
    p.beam_search.beam_size = 5;
    p.suppress_nst = true;
#endif
    fprintf(out, "READY %s\n", npu ? "npu" : "cpu");
    fflush(out);

    uint32_t count;
    while (fread(&count, sizeof(count), 1, stdin) == 1) {
        if (count > WHISPER_SAMPLE_RATE * 30 || count == 0) return 5;
        std::vector<int16_t> pcm(count);
        if (fread(pcm.data(), sizeof(int16_t), count, stdin) != count) return 6;
        std::vector<float> samples(count);
        std::transform(pcm.begin(), pcm.end(), samples.begin(),
                       [](int16_t s) { return s / 32768.f; });

        // Gate whole windows so pauses and timestamps survive unchanged.
        auto params = whisper_vad_default_params();
        params.threshold = 0.40f;
        params.min_speech_duration_ms = 96;
        auto *segments = whisper_vad_segments_from_samples(vad, params, samples.data(), count);
        if (!segments) return 7;
        const int speech = whisper_vad_segments_n_segments(segments);
#ifndef DUPLEX_PARAKEET
        const int first = speech ? int(whisper_vad_segments_get_segment_t0(segments, 0)) : 0;
        std::vector<std::pair<int64_t, int64_t>> activity;
        for (int i = 0; i < speech; ++i) {
            activity.emplace_back(whisper_vad_segments_get_segment_t0(segments, i),
                                  whisper_vad_segments_get_segment_t1(segments, i));
        }
#endif
        whisper_vad_free_segments(segments);
        if (speech) {
            // Allow a turn to begin after a long pause. Give the last word a
            // little silence on the right, including when Ctrl+C ends the call.
            const size_t padded = std::clamp<size_t>(count + WHISPER_SAMPLE_RATE / 2,
                WHISPER_SAMPLE_RATE * 2, WHISPER_SAMPLE_RATE * 30);
            samples.resize(padded, 0);
#ifdef DUPLEX_PARAKEET
            model.transcribe(samples, out);
#else
            p.max_initial_ts = first * 0.01f + 1.0f;
            if (whisper_full(model, p, samples.data(), samples.size()) != 0) return 8;
            for (int i = 0; i < whisper_full_n_segments(model); ++i) {
                std::string text = whisper_full_get_segment_text(model, i);
                for (auto &ch : text) if (ch == '\r' || ch == '\n') ch = ' ';
                // Whisper may include a pause or the padded tail in a segment.
                // Bound it by the detected speech that overlaps this segment.
                const int64_t start = std::max<int64_t>(first, whisper_full_get_segment_t0(model, i));
                const int64_t end = std::max(start, whisper_full_get_segment_t1(model, i));
                int64_t from = start, to = end;
                bool matched = false;
                for (const auto &[a, b] : activity) {
                    if (a >= end || b <= start) continue;
                    if (!matched) from = std::max(start, a);
                    to = std::min(end, b);
                    matched = true;
                }
                fprintf(out, "TEXT %lld:%lld %s\n", (long long)from, (long long)to, text.c_str());
            }
#endif
        }
        fputs("DONE\n", out);
        fflush(out);
    }
    whisper_vad_free(vad);
#ifndef DUPLEX_PARAKEET
    whisper_free(model);
#endif
    return 0;
} catch (const std::exception &error) {
    fprintf(stderr, "%s\n", error.what());
    return 9;
}
