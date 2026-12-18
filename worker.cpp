// Persistent, isolated whisper.cpp worker. Pipes carry mono s16le at 16 kHz.
#include "whisper.h"
#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <string>
#include <utility>
#include <vector>

int main(int argc, char **argv) {
    if (argc != 4) return 1;
    const bool npu = strstr(whisper_print_system_info(), "VITISAI = 1") != nullptr;
    auto opts = whisper_context_default_params();
    opts.use_gpu = false;
    auto *model = whisper_init_from_file_with_params(argv[1], opts);
    if (!model) return 2;
    auto vp = whisper_vad_default_context_params();
    vp.use_gpu = false;
    vp.n_threads = 1;
    auto *vad = whisper_vad_init_from_file_with_params(argv[2], vp);
    if (!vad) return 3;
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
    printf("READY %s\n", npu ? "npu" : "cpu");
    fflush(stdout);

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
        const int first = speech ? int(whisper_vad_segments_get_segment_t0(segments, 0)) : 0;
        std::vector<std::pair<int64_t, int64_t>> activity;
        for (int i = 0; i < speech; ++i) {
            activity.emplace_back(whisper_vad_segments_get_segment_t0(segments, i),
                                  whisper_vad_segments_get_segment_t1(segments, i));
        }
        whisper_vad_free_segments(segments);
        if (speech) {
            // Allow a turn to begin after a long pause. Give the last word a
            // little silence on the right, including when Ctrl+C ends the call.
            p.max_initial_ts = first * 0.01f + 1.0f;
            const size_t padded = std::clamp<size_t>(count + WHISPER_SAMPLE_RATE / 2,
                WHISPER_SAMPLE_RATE * 2, WHISPER_SAMPLE_RATE * 30);
            samples.resize(padded, 0);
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
                printf("TEXT %lld:%lld %s\n", (long long)from, (long long)to, text.c_str());
            }
        }
        puts("DONE");
        fflush(stdout);
    }
    whisper_vad_free(vad);
    whisper_free(model);
    return 0;
}
